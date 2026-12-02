//! DRAM the bus masters address above the processors' DRAM space
//! (`bus_dram_limit`): the JPEG encoder reads its source and writes its
//! stream there, device windows inside the range stay devices, and no
//! processor maps it.
use crate::support;
use fujimod_emulator_cpu::arm;
use fujimod_emulator_image_codecs::jpeg::decode;
use fujimod_emulator_xp4_board::Definition;
use serde_json::{Value, json};

const CBAR: u32 = 0x2000_0000;
const ENCODER: u32 = 0x3000_0000;
const MEMORY_TYPE: u32 = 0x3000_1000;
const BUS_LIMIT: u64 = 0x4000_0000;
const CODE: usize = 0x1000;
const RESULT: usize = 0x2000;
/// Above the 64 KiB the processors map, below the bus limit.
const SOURCE: u32 = 0x1000_0000;
const STREAM: u32 = 0x3800_0000;

fn input(bus_limit: Option<u64>) -> Value {
    let mut value = json!({"ram_size": 0x10000, "cores": 1, "discovery": false, "cbar": CBAR,
        "initial_registers": [[["Pc", CODE]]],
        "jpeg_encoder": {"base": ENCODER, "irq": 135, "run_ticks": 8,
            "memory_type": MEMORY_TYPE}});
    if let Some(limit) = bus_limit {
        value["bus_dram_limit"] = limit.into();
    }
    value
}

fn session(value: Value) -> Result<support::Board, String> {
    let definition: Definition = serde_json::from_value(value).map_err(|e| e.to_string())?;
    support::open(definition)
}

fn load(board: &support::Board, program: &[u32], registers: &[(usize, u32)]) {
    let bytes: Vec<u8> = program.iter().flat_map(|w| w.to_le_bytes()).collect();
    board.write(CODE, &bytes).unwrap();
    for &(register, value) in registers {
        board
            .write_register(0, arm::CORE[register], value.into())
            .unwrap();
    }
}

/// The driver's run, as the XP4 still job programs it: load 32 table words
/// through the +0x84 gate, program the size, source, destination and limit,
/// start, poll the status for bit 4 and store the stream size at `RESULT`.
fn encode(board: &support::Board) -> Result<(), String> {
    let program: [u32; 16] = [
        0xe580_1084, // STR r1, [r0, #0x84]   open table loading
        0xe580_808c, // STR r8, [r0, #0x8c]   a table word
        0xe259_9001, // SUBS r9, r9, #1
        0x1aff_fffc, // BNE the table store
        0xe580_b084, // STR r11, [r0, #0x84]  latch the 32 words
        0xe580_4044, // STR r4, [r0, #0x44]   size
        0xe580_5100, // STR r5, [r0, #0x100]  source
        0xe580_610c, // STR r6, [r0, #0x10c]  destination
        0xe580_7110, // STR r7, [r0, #0x110]  limit
        0xe580_a000, // STR r10, [r0]         start
        0xe590_2024, // LDR r2, [r0, #0x24]
        0xe312_0010, // TST r2, #0x10
        0x0aff_fffc, // BEQ the load above
        0xe590_2094, // LDR r2, [r0, #0x94]   stream size
        0xe583_2000, // STR r2, [r3]
        0xeaff_fffe, // B .
    ];
    load(
        board,
        &program,
        &[
            (0, ENCODER),
            (1, 0x100),
            (3, RESULT as u32),
            (4, 16 << 16 | 32),
            (5, SOURCE),
            (6, STREAM),
            (7, 0x2000),
            (8, 0x0101_0101),
            (9, 32),
            (10, 1),
            (11, 0),
        ],
    );
    board.run_board(4000, 100)
}

/// A 32x16 packed 4:2:2 picture whose luma rises by 8 per pixel.
fn picture() -> Vec<u8> {
    (0..32 * 16 / 2)
        .flat_map(|i| {
            let x = (i % 16 * 2) as u8;
            [x * 8, (x + 1) * 8, 100, 160]
        })
        .collect()
}

/// Each backend this build has: the default, and Unicorn named explicitly.
fn backends(value: Value) -> Vec<Value> {
    let mut unicorn = value.clone();
    unicorn["cpu_backend"] = "unicorn".into();
    vec![value, unicorn]
}

#[test]
fn the_encoder_reads_and_writes_dram_above_the_processors_dram_space() {
    for definition in backends(input(Some(BUS_LIMIT))) {
        encoder_run(definition);
    }
}

fn encoder_run(definition: Value) {
    let board = session(definition).unwrap();
    board.write(SOURCE as usize, &picture()).unwrap();
    encode(&board).unwrap();
    assert_eq!(board.failure(), None);
    let size = board.word(RESULT) as usize;
    assert!(size > 2 && size <= 0x2000, "{size}");
    let mut stream = vec![0; size];
    board.read(STREAM as usize, &mut stream).unwrap();
    let (_, width, height) = decode(&stream, 64, 64).unwrap();
    assert_eq!((width, height), (32, 16));
    // The encoder's own windows inside the range stay its registers.
    let mut word = [0; 4];
    for address in [ENCODER, ENCODER + 0xffc, MEMORY_TYPE] {
        let error = board.read(address as usize, &mut word).unwrap_err();
        assert!(error.contains("no physical bus memory"), "{error}");
    }
}

#[test]
fn without_a_bus_limit_the_encoder_source_has_no_memory() {
    let board = session(input(None)).unwrap();
    assert!(board.write(SOURCE as usize, &picture()).is_err());
    let failure = encode(&board).unwrap_err();
    assert_eq!(
        failure,
        format!("JPEG encoder run failed: no physical bus memory at {SOURCE:#x}")
    );
}

#[test]
fn no_processor_maps_the_bus_dram() {
    for definition in backends(input(Some(BUS_LIMIT))) {
        processor_load(definition);
    }
}

fn processor_load(definition: Value) {
    let board = session(definition).unwrap();
    board.write(SOURCE as usize, &[0x5a; 4]).unwrap();
    load(
        &board,
        &[
            0xe590_2000, // LDR r2, [r0]
            0xe583_2000, // STR r2, [r3]
            0xeaff_fffe, // B .
        ],
        &[(0, SOURCE), (3, RESULT as u32)],
    );
    board.run_board(16, 1).ok();
    assert!(board.failure().is_some());
    assert_eq!(board.word(RESULT), 0);
}

#[test]
fn a_bus_limit_must_be_page_aligned_and_above_the_dram_size() {
    for limit in [0x10000, 0x8000, BUS_LIMIT + 4] {
        let error = session(input(Some(limit))).err().unwrap();
        assert!(error.contains("XP4 bus DRAM limit"), "{limit:#x}: {error}");
    }
}
