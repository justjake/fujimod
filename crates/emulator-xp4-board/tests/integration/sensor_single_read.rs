use crate::support;
use fujimod_emulator_cpu::arm;
use serde_json::{Value, json};

fn input() -> Value {
    json!({
        "ram_size":65536,"cores":1,"discovery":false,"cbar":0x20000000u32,
        "imaging":[[0xfff6c000u32,0xfff69000u32,[300,301],[302,303],[304,305],null],
                   [1_000_000,500_000,20_000,100], [[0x51,8],[0,1]], null]
    })
}
#[test]
fn single_read_is_opt_in_and_requires_an_imaging_device() {
    let mut missing = input();
    missing["imaging"] = Value::Null;
    missing["sensor_single_read_descriptor"] = json!(true);
    assert!(
        support::board(missing)
            .err()
            .unwrap()
            .contains("requires the imaging wiring")
    );
    let standard = support::board(input()).unwrap();
    let standard_state = standard.device_state_json();
    assert!(
        standard_state["imaging-sensor"]
            .get("single_read_descriptor")
            .is_none()
    );
    let mut selected = input();
    selected["sensor_single_read_descriptor"] = json!(true);
    let enabled = support::board(selected).unwrap();
    let enabled_state = enabled.device_state_json();
    assert_eq!(
        enabled_state["imaging-sensor"]["single_read_descriptor"],
        true
    );
    let checkpoint = enabled.checkpoint().unwrap();
    assert!(standard.restore(&checkpoint).is_err());
    enabled.restore(&checkpoint).unwrap();
}

#[test]
fn single_read_and_still_scene_are_independently_selectable() {
    let mut selected = input();
    selected["sensor_single_read_descriptor"] = json!(true);
    selected["imaging_still_scene"] = json!({"optical_black":[4,2],"min_lines":8});
    let board = support::board(selected).unwrap();
    assert_eq!(
        board.device_state_json()["imaging-sensor"]["single_read_descriptor"],
        true
    );
    let state = board.checkpoint().unwrap();
    board.restore(&state).unwrap();
    let mut bad = input();
    bad["sensor_single_read_descriptor"] = json!("yes");
    assert!(support::board(bad).is_err());
}

// Synthetic instructions and RAM packets exercise the board's normal MMIO map;
// values are chosen for this test, not claimed as a physical sensor trace.
#[test]
fn single_read_descriptor_runs_through_board_mmio() {
    const CODE: usize = 0x1000;
    const WRITE_PACKET: usize = 0x1800;
    const READ_PACKET: usize = 0x1810;
    const RESULT: usize = 0x2000;
    const COMMAND: u32 = 0xfff6_c000;
    let program: [u32; 18] = [
        0xe580_1208, // STR r1, [r0, #0x208] standard write descriptor
        0xe580_2210, // STR r2, [r0, #0x210] write-packet address
        0xe580_3218, // STR r3, [r0, #0x218] packet size
        0xe580_4204, // STR r4, [r0, #0x204] submit write
        0xe590_8204, // LDR r8, [r0, #0x204]
        0xe318_0001, // TST r8, #1
        0x1aff_fffc, // BNE poll write completion
        0xe580_6208, // STR r6, [r0, #0x208] single-read descriptor
        0xe580_7210, // STR r7, [r0, #0x210] read-packet address
        0xe580_4204, // STR r4, [r0, #0x204] submit read
        0xe590_8204, // LDR r8, [r0, #0x204] immediate busy
        0xe585_8000, // STR r8, [r5]
        0xe590_8204, // LDR r8, [r0, #0x204]
        0xe318_0001, // TST r8, #1
        0x1aff_fffc, // BNE poll read completion
        0xe590_8240, // LDR r8, [r0, #0x240] response word
        0xe585_8004, // STR r8, [r5, #4]
        0xeaff_fffe, // B .
    ];
    for (enabled, gate_value, invalid) in [
        (true, 8u8, false),
        (true, 9u8, false),  // changed sensor byte is reflected in response
        (false, 8u8, false), // strict default refuses this descriptor
        (true, 8u8, true),   // nonzero trailing read packet byte refuses
    ] {
        let mut definition = input();
        definition["initial_registers"] = json!([[["Pc", CODE]]]);
        definition["sensor_single_read_descriptor"] = json!(enabled);
        let board = support::board(definition).unwrap();
        let code: Vec<u8> = program.iter().flat_map(|word| word.to_le_bytes()).collect();
        board.write(CODE, &code).unwrap();
        board
            .write(WRITE_PACKET, &[0x81, 0, 0x51, gate_value, 0, 0, 0, 0])
            .unwrap();
        board
            .write(READ_PACKET, &[0x82, 0, 0x51, u8::from(invalid), 0, 0, 0, 0])
            .unwrap();
        board.write(RESULT, &[0xff; 8]).unwrap();
        for (reg, value) in [
            (0, COMMAND),
            (1, 0x10401),
            (2, WRITE_PACKET as u32),
            (3, 8),
            (4, 1),
            (5, RESULT as u32),
            (6, 0x30401),
            (7, READ_PACKET as u32),
        ] {
            board
                .write_register(0, arm::CORE[reg], value.into())
                .unwrap();
        }
        let run = board.run_board(2_000_000, 100);
        if !enabled || invalid {
            let error = run
                .err()
                .or_else(|| board.failure())
                .expect("unsupported command accepted");
            let expected = if invalid {
                "unsupported single-read packet"
            } else {
                "unsupported sensor command DMA descriptor"
            };
            assert!(error.contains(expected), "unexpected refusal: {error}");
            continue;
        }
        run.unwrap();
        assert!(board.failure().is_none(), "{:?}", board.failure());
        let mut output = [0u8; 8];
        board.read(RESULT, &mut output).unwrap();
        assert_eq!(
            u32::from_le_bytes(output[..4].try_into().unwrap()),
            1,
            "read begins busy"
        );
        assert_eq!(
            u32::from_le_bytes(output[4..].try_into().unwrap()),
            u32::from(gate_value) << 16
        );
    }
}
