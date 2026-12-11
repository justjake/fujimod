//! The SD card medium leaves a board and enters the next one. Definition admission only:
//! these tests execute no guest instructions.
use crate::support;
use fujimod_emulator_xp4_board::Definition;
use serde_json::{Value, json};

fn definition(sectors: u32) -> Value {
    json!({"ram_size":65536,"cores":1,"discovery":false,"cbar":0x20000000u32,
        "sd_hosts":[{
            "options":{"base":0xfffc4000u64,"transfer_ticks":8,"clock_ticks":8,"rca":0x1234,
                "ram_bytes":65536,"capabilities":0,"capabilities_2":0,"slot_and_version":0},
            "card":{"sectors":sectors,"max_dirty_sectors":65536,"partition_start":8192,
                "sectors_per_cluster":64,"label":"CAMERA"}}]})
}
fn open(
    v: Value,
    files: Vec<(String, Vec<u8>)>,
    media: Vec<(usize, fujimod_emulator_devices::parts::sd_card::Card)>,
) -> Result<support::Board, String> {
    support::open_with(
        serde_json::from_value::<Definition>(v).unwrap(),
        None,
        files,
        media,
    )
}

#[test]
fn medium_leaves_one_board_and_replaces_the_formatted_card_of_the_next() {
    let first = open(
        definition(0x800000),
        vec![("A.TXT".into(), b"hello".to_vec())],
        vec![],
    )
    .unwrap();
    let medium = first.card_medium(0).unwrap();
    assert!(medium.dirty_sectors() > 0);
    let second = open(definition(0x800000), vec![], vec![(0, medium.clone())]).unwrap();
    assert_eq!(second.card_medium(0).unwrap(), medium);
}

#[test]
fn undeclared_host_capacity_mismatch_and_double_source_refuse() {
    let medium = open(definition(0x800000), vec![], vec![])
        .unwrap()
        .card_medium(0)
        .unwrap();
    assert!(open(definition(0x800000), vec![], vec![(1, medium.clone())]).is_err());
    assert!(open(definition(0x1000000), vec![], vec![(0, medium.clone())]).is_err());
    let error = open(
        definition(0x800000),
        vec![("A".into(), vec![1])],
        vec![(0, medium.clone())],
    )
    .err()
    .unwrap();
    assert!(error.contains("not both"), "{error}");
    assert!(
        open(
            definition(0x800000),
            vec![],
            vec![(0, medium.clone()), (0, medium)]
        )
        .is_err()
    );
    assert!(
        open(definition(0x800000), vec![], vec![])
            .unwrap()
            .card_medium(1)
            .is_err()
    );
}

#[test]
fn a_host_declared_card_absent_reports_open_contacts_and_refuses_preloads() {
    let absent = |card_absent: Option<bool>| {
        let mut v = definition(0x800000);
        if let Some(card_absent) = card_absent {
            v["sd_hosts"][0]["card_absent"] = json!(card_absent);
        }
        v
    };
    let present = |v: Value| {
        open(v, vec![], vec![]).unwrap().state("xp4-sd")["host"]["card"]["present"].clone()
    };
    // An omitted `card_absent` keeps the card in its slot, as before.
    assert_eq!(present(absent(None)), json!(true));
    assert_eq!(present(absent(Some(false))), json!(true));
    assert_eq!(present(absent(Some(true))), json!(false));
    let medium = open(absent(None), vec![], vec![])
        .unwrap()
        .card_medium(0)
        .unwrap();
    assert!(open(absent(Some(true)), vec![], vec![(0, medium)]).is_err());
    assert!(open(absent(Some(true)), vec![("A".into(), vec![1])], vec![]).is_err());
}

#[test]
fn session_contacts_update_the_controller() {
    let board = support::board(definition(0x800000)).unwrap();
    let state = board.0.borrow().card_state("xp4-sd").unwrap();
    assert!(state.present && !state.protected);
    assert!(board.0.borrow().card_state("xp4-sd#0").is_err());

    board
        .0
        .borrow_mut()
        .card_contacts("xp4-sd", false, true)
        .unwrap();
    let state = board.0.borrow().card_state("xp4-sd").unwrap();
    assert!(!state.present && state.protected);
    let host = board.state("xp4-sd");
    assert_eq!(host["host"]["card"]["present"], false);
    assert_eq!(host["host"]["card"]["protected"], true);
}

#[test]
fn two_hosts_keep_independent_contacts() {
    let mut definition = definition(0x800000);
    let hosts = definition["sd_hosts"].as_array_mut().unwrap();
    let mut second = hosts[0].clone();
    second["options"]["base"] = json!(0xfffc6000u64);
    second["card_absent"] = json!(true);
    hosts.push(second);
    let board = support::board(definition).unwrap();
    assert!(board.0.borrow().card_state("xp4-sd").is_err());
    assert!(!board.0.borrow().card_state("xp4-sd#1").unwrap().present);
    board
        .0
        .borrow_mut()
        .card_contacts("xp4-sd#1", true, true)
        .unwrap();
    let first = board.0.borrow().card_state("xp4-sd#0").unwrap();
    let second = board.0.borrow().card_state("xp4-sd#1").unwrap();
    assert!(first.present && !first.protected);
    assert!(second.present && second.protected);
    let states = board.states("xp4-sd");
    assert_eq!(states.len(), 2);
    assert_eq!(states[0]["host"]["card"]["protected"], false);
    assert_eq!(states[1]["host"]["card"]["protected"], true);
}

#[test]
fn named_session_reads_the_selected_card_revision() {
    let path = "NOTES.TXT";
    let payload = b"contents of the selected card";
    let board = open(
        definition(0x800000),
        vec![(path.into(), payload.to_vec())],
        vec![],
    )
    .unwrap();
    let session = board.0.borrow();
    let revision = session.card_state("xp4-sd").unwrap().revision.unwrap();
    assert_eq!(
        session
            .card_read("xp4-sd", path, Some(revision), 1024)
            .unwrap(),
        payload
    );
    assert!(
        session
            .card_read("xp4-sd", path, Some(revision + 1), 1024)
            .is_err()
    );
    assert!(session.card_tree("xp4-sd", Some(revision)).is_ok());
    assert!(session.card_tree("wrong", None).is_err());
}

#[test]
fn restored_session_and_controller_keep_sharing_contacts() {
    let source = support::board(definition(0x800000)).unwrap();
    source
        .0
        .borrow_mut()
        .card_contacts("xp4-sd", false, true)
        .unwrap();
    let saved = source.checkpoint().unwrap();

    let restored = support::board(definition(0x800000)).unwrap();
    assert!(restored.0.borrow().card_state("xp4-sd").unwrap().present);
    restored.restore(&saved).unwrap();
    let state = restored.0.borrow().card_state("xp4-sd").unwrap();
    assert!(!state.present && state.protected);
    assert_eq!(restored.state("xp4-sd")["host"]["card"]["present"], false);

    restored
        .0
        .borrow_mut()
        .card_contacts("xp4-sd", true, false)
        .unwrap();
    let state = restored.0.borrow().card_state("xp4-sd").unwrap();
    assert!(state.present && !state.protected);
    let host = restored.state("xp4-sd");
    assert_eq!(host["host"]["card"]["present"], true);
    assert_eq!(host["host"]["card"]["protected"], false);
}
