//! The same guest publishes a word on both CPU backends. No camera files needed.
use super::*;
use fujimod_emulator::board::{
    bus::{Bus, Mode},
    factory,
};
use fujimod_emulator_session::contact_driver::Spec;
use serde_json::json;

fn remote(backend: &str) -> BoardRemote<Session> {
    let graph: factory::Graph = serde_json::from_value(json!({
        "processors": [{
            "model": "cortex-r5f", "cpu_backend": backend, "released": true,
            "registers": [["Pc", 0], ["Pstate", 211]], "mprofile": null,
            "rprofile": {"cp14_identity": 0, "tcm": {
                "btcm": {"bytes": 0, "reset": 0}, "atcm": {"bytes": 0, "reset": 0}
            }}
        }],
        "ram": [{"base": 0, "size": 4096}],
        "dma_mappings": [{"address": 0, "physical": 0, "size": 4096, "permissions": 3}],
        "mappings": [{"core": 0, "address": 0, "physical": 0, "size": 4096, "permissions": 7}],
        "peripherals": [], "decoders": [], "instructions_per_tick": [1, 1]
    }))
    .unwrap();
    let board = graph
        .build(
            factory::Options::new("unicorn".parse().unwrap())
                .with_translation_cache_size_bytes(1 << 20),
            Bus::new(Mode::Strict),
            None,
        )
        .unwrap();
    let code = [
        0xe3a00001u32, // mov r0, #1
        0xe58f00f4,    // str r0, [pc, #244] (address 256)
        0xeafffffe,    // b .
    ];
    board
        .write_physical(
            0,
            &code
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap();
    board.write_physical(256, &[0; 4]).unwrap();
    let mut session = Session {
        board,
        definition: json!({}),
        controls: None,
        contact_driver: None,
        initial_positions: Default::default(),
        resources: Default::default(),
        nodes: Default::default(),
        contacts: Default::default(),
        power_cycle: None,
        window_action: None,
        recording_frames: Default::default(),
    };
    session
        .configure_controls(
            serde_json::from_value(json!({"controls": [], "circuits": []})).unwrap(),
        )
        .unwrap();
    session
        .configure_contact_driver(Spec {
            poll_ticks: 10,
            max_phase_ticks: 100,
            catalog: vec![],
            actuators: vec![],
            interfaces: vec![],
        })
        .unwrap();
    BoardRemote::new(
        session,
        testing::facts(),
        Options {
            quantum: 8,
            window_instructions: 64,
            output: "lcd".into(),
            scanout_node: String::new(),
            frame_counter_kind: String::new(),
            frame_counter_pointer: String::new(),
        },
    )
    .unwrap()
}

#[test]
fn remote_observes_the_guest_store_and_honors_the_deadline() {
    for (backend, first_stop) in [("unicorn", 2), ("dynarmic", 10)] {
        if backend == "dynarmic" && !factory::dynarmic_available() {
            continue;
        }
        let mut camera = remote(backend);
        futures_lite::future::block_on(async {
            let before = camera.read_memory(256, 4).await.unwrap();
            assert_eq!(before.bytes, [0; 4]);
            assert_eq!(before.reads.stores, [(256, 260)]);
            camera.wait(&before.reads, 100).await.unwrap();
            assert_eq!(camera.now(), first_stop, "{backend}");
            assert_eq!(
                camera.read_memory(256, 4).await.unwrap().bytes,
                1u32.to_le_bytes()
            );
            let deadline = first_stop + 3;
            camera.wait(&before.reads, deadline).await.unwrap();
            assert_eq!(camera.now(), deadline);
            camera.wait(&before.reads, deadline).await.unwrap();
            assert_eq!(camera.now(), deadline);
            let invalid = ReadSet {
                stores: vec![(4096, 4100)],
                ..Default::default()
            };
            assert!(camera.wait(&invalid, 100).await.is_err());
            assert_eq!(camera.now(), deadline);
        });
    }
}
