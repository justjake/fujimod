//! Sensor command trigger channels on the XP4 board. After the command words, X-T3 5.11 drives
//! trigger channels at +0x280, +0x2c0, +0x300 and +0x340 of the sensor command window: FUN_01dcd514
//! configures one (0x40100 to +0x288 first), FUN_01dcd818 starts it with +0x284 bit 0 and
//! FUN_01dcd9d4 reads it back. The window therefore runs to 0x400 and the channels reach the
//! sensor command model, whose start bit reads set until the command latency has passed.
use crate::support;
use fujimod_emulator_cpu::arm;
use fujimod_emulator_xp4_board::Definition;
use serde_json::{Value, json};

const CBAR: u32 = 0x2000_0000;
const CODE: usize = 0x1000;
const RESULT: usize = 0x2000;
const COMMAND: u32 = 0xfff6_c000;

fn input() -> Value {
    json!({"ram_size": 65536, "cores": 1, "discovery": false, "cbar": CBAR,
    "initial_registers": [[["Pc", CODE]]],
    "imaging": [
        [COMMAND, 0xfff6_9000u32, [300, 301], [302, 303], [304, 305], null],
        [1_000_000, 500_000, 20_000, 100],
        [[0x51, 8], [0, 1]],
        null
    ]})
}

fn word(board: &support::Board, address: usize) -> u32 {
    let mut bytes = [0; 4];
    board.read(address, &mut bytes).unwrap();
    u32::from_le_bytes(bytes)
}

#[test]
fn an_x_t3_trigger_channel_is_configured_started_and_completes() {
    let definition: Definition = serde_json::from_value(input()).unwrap();
    let board = support::open(definition).unwrap();
    board.write(RESULT, &[0xff; 12]).unwrap();
    let program: [u32; 12] = [
        0xe580_1288, // STR r1, [r0, #0x288]    the X-T3's channel configuration word
        0xe590_2288, // LDR r2, [r0, #0x288]
        0xe583_2000, // STR r2, [r3]
        0xe3a0_1001, // MOV r1, #1
        0xe580_1284, // STR r1, [r0, #0x284]    start
        0xe590_2284, // LDR r2, [r0, #0x284]
        0xe583_2004, // STR r2, [r3, #4]        busy right after the start
        0xe590_2284, // LDR r2, [r0, #0x284]
        0xe312_0001, // TST r2, #1
        0x1aff_fffc, // BNE the load above
        0xe583_2008, // STR r2, [r3, #8]        clear once the command latency has passed
        0xeaff_fffe, // B .
    ];
    let bytes: Vec<u8> = program.iter().flat_map(|w| w.to_le_bytes()).collect();
    board.write(CODE, &bytes).unwrap();
    for (register, value) in [(0, COMMAND), (1, 0x0004_0100), (3, RESULT as u32)] {
        board
            .write_register(0, arm::CORE[register], value.into())
            .unwrap();
    }
    board.run_board(2_000_000, 100).unwrap();
    assert!(board.failure().is_none(), "{:?}", board.failure());
    assert_eq!(word(&board, RESULT), 0x0004_0100, "configuration word");
    assert_eq!(word(&board, RESULT + 4), 1, "busy after the start");
    assert_eq!(word(&board, RESULT + 8), 0, "busy clears");
}
