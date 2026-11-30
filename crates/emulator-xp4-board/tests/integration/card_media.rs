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
fn a_host_declared_empty_reports_no_card_until_its_slot_is_filled() {
    let slot = |fields: Value| {
        let mut v = definition(0x800000);
        for (key, value) in fields.as_object().unwrap() {
            v["sd_hosts"][0][key] = value.clone();
        }
        let card = &open(v, vec![], vec![]).unwrap().state("xp4-sd")["host"]["card"];
        (card["present"].clone(), card["protected"].clone())
    };
    // An omitted `present` keeps the card in its slot, as before.
    assert_eq!(slot(json!({})), (json!(true), json!(false)));
    assert_eq!(
        slot(json!({"present": false})),
        (json!(false), json!(false))
    );
    assert_eq!(
        slot(json!({"present": true, "write_protected": true})),
        (json!(true), json!(true))
    );
}
