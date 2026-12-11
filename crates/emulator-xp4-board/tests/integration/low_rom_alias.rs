//! A cold-boot ROM alias covers the low address space until the boot controller remaps it to RAM.
use crate::support;
use fujimod_emulator_cpu::{Register, arm};
use serde_json::json;

#[test]
fn xpp_low_rom_alias_switches_to_ram_after_remap() {
    let board = support::board(json!({
        "ram_size": 0x10000,
        "cores": 1,
        "discovery": false,
        "dram_alias": 0x10000000u64,
        "cbar": 0x20000000,
        "cpu_backend": "unicorn",
        "memory_regions": [{"base": 0x30000000u64, "size": 0x8000, "permissions": 5}],
        "initial_registers": [[
            ["Pc", 0x30000000u64],
            [{"Arm32": {"R": 0}}, 0x60000000u64],
            [{"Arm32": {"R": 1}}, 1]
        ]],
        "xpp_reset_gates": 0x60001000u64,
        "xpp_power": 0x60002000u64,
        "xpp_dram": [0x60003000u64, 1],
        "xpp_boot": {
            "card_strap": true,
            "low_alias": 0x30000000u64,
            "options": {
                "selector_base": 0x60001000u64,
                "clock_base": 0x60002000u64,
                "ddr_base": 0x60003000u64,
                "remap_base": 0x60000000u64,
                "bus_bases": [],
                "memory_port_bases": [],
                "decoder": 0,
                "normal_selector": 0x18,
                "card_selector": 0,
                "settle_ticks": 2,
                "refresh_level": 1
            }
        }
    }))
    .unwrap();
    board
        .write(0x30000000, &0xe5801000u32.to_le_bytes())
        .unwrap(); // str r1, [r0]
    board
        .write(0x30004000, &0x12345678u32.to_le_bytes())
        .unwrap();
    assert_eq!(board.word(0x4000), 0x12345678);
    board
        .write(0x10004000, &0x87654321u32.to_le_bytes())
        .unwrap();
    assert_eq!(board.word(0x10004000), 0x87654321);
    assert_eq!(board.word(0x4000), 0x12345678);
    board.run_board(1, 1).unwrap();
    assert_eq!(board.word(0x4000), 0x87654321);
    assert_eq!(board.word(0x30004000), 0x12345678);
    board
        .write(0x30000004, &0xe5902000u32.to_le_bytes())
        .unwrap(); // ldr r2, [r0]
    board
        .write_register(0, Register::Arm32(arm::Register::R(0)), 0x10004000)
        .unwrap();
    board.write_register(0, Register::Pc, 0x30000004).unwrap();
    board.run_board(1, 1).unwrap();
    assert_eq!(
        board
            .read_register(0, Register::Arm32(arm::Register::R(2)))
            .unwrap(),
        0x87654321
    );
}

#[test]
fn discovery_leaves_the_xpp_dram_alias_to_memory() {
    let board = support::board(json!({
        "ram_size": 0x10000,
        "cores": 1,
        "discovery": true,
        "dram_alias": 0x10000000u64,
        "cbar": 0x20000000,
        "cpu_backend": "unicorn",
        "initial_registers": [[["Pc", 0]]]
    }))
    .unwrap();
    board
        .write(0x10004000, &0x87654321u32.to_le_bytes())
        .unwrap();
    assert_eq!(board.word(0x4000), 0x87654321);
}
