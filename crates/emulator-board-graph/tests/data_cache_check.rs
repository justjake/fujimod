//! The data-cache check on the catalog's EXR II (X70) board graph.
//!
//! The graph builds its caches with an empty checked list, which checks
//! nothing, so a cached store read back through the uncached alias passed
//! silently. These tests run guest code on the real X70 graph: with the
//! range checked the stale-line exposure is refused (positive control), and it
//! is not refused when the range is not checked, when the line was cleaned
//! first, or when the check is off (negative controls).
use fujimod_catalog::ReferenceCatalog;
use fujimod_catalog_configuration::{RunCpuBackend, RunInstructionRate};
use fujimod_emulator::board::{
    Board,
    bus::{Bus, Mode},
    factory,
};
use fujimod_emulator_board_graph::{assemble, check_data_cache, time_data_cache, value};
use fujimod_emulator_cpu::Register;

const CODE: u64 = 0x10_0000;
/// The first mod region of the X70 firmware target.
const MOD_REGION: (u64, u64) = (0x39_0000, 0x39_0000 + 0x27_0000);
/// Cached DRAM inside / outside that region.
const INSIDE: u32 = 0x40_0000;
const OUTSIDE: u32 = 0x7f_0000;
const RATE: RunInstructionRate = RunInstructionRate {
    numerator: 24,
    denominator: 1,
};

fn mcr(crn: u32, crm: u32, op2: u32, rt: u32) -> u32 {
    0xee00_0f10 | crn << 16 | rt << 12 | op2 << 5 | crm
}
fn mrc(crn: u32, crm: u32, op2: u32, rt: u32) -> u32 {
    mcr(crn, crm, op2, rt) | 1 << 20
}
fn mov(rd: u32, imm8: u32, rotate: u32) -> u32 {
    0xe3a0_0000 | rd << 12 | rotate << 8 | imm8
}
fn orr(rd: u32, rn: u32, imm8: u32, rotate: u32) -> u32 {
    0xe380_0000 | rn << 16 | rd << 12 | rotate << 8 | imm8
}
const STRB_R2_R1: u32 = 0xe5c1_2000;
const LDRB_R0_R3: u32 = 0xe5d3_0000;
const DCCMVAC_R1: u32 = 0xee07_1f3a; // mcr p15, 0, r1, c7, c10, 1
const HALT: u32 = 0xeaff_fffe; // b .

/// Both MPU regions and the caches on, then: r1 = `address`; a cached byte
/// store to it; `maintenance`; r3 = the uncached alias of r1; a load through r3.
fn program(address: u32, maintenance: &[u32]) -> Vec<u8> {
    let mpu = |region, base: (u32, u32), access: [u32; 2]| {
        vec![
            mov(0, region, 0),
            mcr(6, 2, 0, 0), // RGNR
            mov(0, base.0, base.1),
            mcr(6, 1, 0, 0), // DRBAR
            mov(0, 59, 0),   // 1 GiB, enabled
            mcr(6, 1, 2, 0), // DRSR
            mov(0, access[0], 12),
            orr(0, 0, access[1], 0),
            mcr(6, 1, 4, 0), // DRACR
        ]
    };
    let mut code = vec![mov(0, 0, 0)];
    // Region 0: 1 GiB at 0, Normal write-back write-allocate, full access.
    code.extend(mpu(0, (0, 0), [3, 0x0b]));
    // Region 1: 1 GiB at 0x40000000, Normal non-cacheable.
    code.extend(mpu(1, (1, 1), [3, 0x08]));
    code.extend([
        mrc(1, 0, 0, 0), // SCTLR
        orr(0, 0, 5, 0), // M | C
        mcr(1, 0, 0, 0),
        mov(1, address >> 16, 8),
        mov(2, 0x55, 0),
        STRB_R2_R1,
    ]);
    code.extend(maintenance);
    code.extend([
        orr(3, 1, 1, 1), // r3 = r1 | 0x40000000
        LDRB_R0_R3,
        HALT,
    ]);
    code.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn graph() -> factory::Graph {
    let selection = ReferenceCatalog::bundled()
        .unwrap()
        .resolve("x70", "x70-110")
        .unwrap();
    let mut graph = assemble(
        &selection,
        selection.body.dram_bytes.unwrap(),
        RATE,
        None,
        RunCpuBackend::Unicorn,
    )
    .unwrap();
    // Only RAM is needed; no device model is attached.
    graph.peripherals.clear();
    // Run core 0 from RAM, past the boot ROM alias.
    for (register, value) in &mut graph.processors[0].registers {
        if *register == Register::Pc {
            *value = CODE;
        }
    }
    graph
}

fn board(graph: factory::Graph) -> Board {
    let engine = serde_json::from_value(serde_json::json!("unicorn")).unwrap();
    graph
        .build(
            factory::Options::new(engine).with_translation_cache_size_bytes(1 << 24),
            Bus::new(Mode::Strict),
            None,
        )
        .unwrap()
}

/// Run `program(address, maintenance)` on core 0 of the X70 graph.
fn run(checked: &[(u64, u64)], address: u32, maintenance: &[u32]) -> Result<(), String> {
    let mut graph = graph();
    check_data_cache(&mut graph, checked).unwrap();
    let mut board = board(graph);
    board
        .write_memory(0, CODE, &program(address, maintenance))
        .unwrap();
    board.run_for_instructions(80, 80)
}

#[test]
fn a_cached_store_read_through_the_uncached_alias_of_a_checked_range_is_refused() {
    let error = run(&[MOD_REGION], INSIDE, &[]).unwrap_err();
    assert!(error.contains("data-cache coherence hazard"), "{error}");
    assert!(error.contains(&format!("{INSIDE:#x}")), "{error}");
}

#[test]
fn the_same_exposure_is_not_seen_when_nothing_is_checked() {
    // The behaviour the native graph had: the check was a no-op.
    run(&[], INSIDE, &[]).unwrap();
}

#[test]
fn an_unchecked_range_is_not_followed() {
    run(&[MOD_REGION], OUTSIDE, &[]).unwrap();
}

#[test]
fn a_cleaned_line_is_not_refused() {
    run(&[MOD_REGION], INSIDE, &[DCCMVAC_R1]).unwrap();
}

#[test]
fn checked_ranges_survive_the_graph_value_a_board_is_rebuilt_from() {
    let selection = ReferenceCatalog::bundled()
        .unwrap()
        .resolve("x70", "x70-110")
        .unwrap();
    let unchecked = graph();
    assert!(
        value(&selection, &unchecked, RATE)["processors"][0]["rprofile"]
            .get("data_cache")
            .is_none(),
        "an unchecked run's definition is unchanged"
    );
    let mut checked = graph();
    check_data_cache(&mut checked, &[MOD_REGION]).unwrap();
    let json = value(&selection, &checked, RATE);
    for core in 0..2 {
        assert_eq!(
            json["processors"][core]["rprofile"]["data_cache"]["checked"],
            serde_json::json!([[MOD_REGION.0, MOD_REGION.1]])
        );
    }
    let rebuilt: factory::Graph = serde_json::from_value(json).unwrap();
    let cache = rebuilt.processors[0]
        .rprofile
        .as_ref()
        .and_then(|rprofile| rprofile.data_cache.as_ref())
        .unwrap();
    assert_eq!(cache.checked, vec![MOD_REGION]);
    assert_eq!((cache.line_bytes, cache.sets, cache.ways), (32, 128, 4));
}

const LDR_R0_R1_POST_32: u32 = 0xe491_0020; // ldr r0, [r1], #32
const ADD_R5_1: u32 = 0xe285_5001; // add r5, r5, #1
const BACK_ONE: u32 = 0xeaff_fffd; // b to the add

/// The caches on, then 64 loads of consecutive lines from `address`, then
/// a loop that counts in r5 until the run's entries are spent.
fn lines(address: u32, uncached: bool) -> Vec<u8> {
    let mut code = program(address, &[]);
    // Replace the store, the alias load and the halt with the loads.
    code.truncate(code.len() - 4 * 4);
    let mut words = Vec::new();
    if uncached {
        words.push(orr(1, 1, 1, 1)); // r1 |= 0x40000000
    }
    words.extend([LDR_R0_R1_POST_32; 64]);
    words.extend([ADD_R5_1, BACK_ONE]);
    code.extend(words.iter().flat_map(|word| word.to_le_bytes()));
    code
}

const ENTRIES: u64 = 20_000;

/// Run `lines(INSIDE, uncached)` for [`ENTRIES`] entries with the data caches timed
/// or not: the count the loop reached, the board's ticks, and the processors'
/// profiles.
fn timed_run(
    timed: bool,
    uncached: bool,
) -> (
    u64,
    u64,
    Vec<Option<fujimod_emulator_cpu::DataCacheProfile>>,
) {
    let selection = ReferenceCatalog::bundled()
        .unwrap()
        .resolve("x70", "x70-110")
        .unwrap();
    let mut graph = graph();
    if timed {
        time_data_cache(&mut graph, &selection).unwrap();
    }
    let mut board = board(graph);
    board
        .write_memory(0, CODE, &lines(INSIDE, uncached))
        .unwrap();
    board
        .run_for_instructions(ENTRIES, ENTRIES as usize)
        .unwrap();
    (
        board
            .read_register(0, fujimod_emulator_cpu::arm::CORE[5])
            .unwrap(),
        board.now(),
        board.data_cache_profiles().unwrap(),
    )
}

#[test]
fn timing_charges_the_catalogs_fill_cycles_on_the_x70_graph() {
    let selection = ReferenceCatalog::bundled()
        .unwrap()
        .resolve("x70", "x70-110")
        .unwrap();
    let fill = selection.soc.processors[0]
        .rprofile
        .and_then(|profile| profile.data_cache)
        .and_then(|cache| cache.timing)
        .expect("the EXR II catalog record declares data-cache timing")
        .fill_cycles as u64;
    let (plain_count, plain_ticks, untimed) = timed_run(false, false);
    assert_eq!(untimed, vec![None, None]);
    let (count, ticks, profiles) = timed_run(true, false);
    let profile = profiles[0].clone().unwrap();
    assert_eq!((profile.fills, profile.write_backs), (64, 0));
    assert_eq!(profile.stall_entries, 64 * fill);
    // The same virtual time holds fewer instructions: the loop's two per
    // count gave way to the stall.
    assert_eq!(ticks, plain_ticks);
    assert_eq!(plain_count - count, 64 * fill / 2);
    // Through the uncached alias the same loads cost nothing.
    let (count, _, profiles) = timed_run(true, true);
    assert_eq!(profiles[0].clone().unwrap().fills, 0);
    // One more instruction (the alias) than the plain run.
    assert!(plain_count - count <= 1, "{count} vs {plain_count}");
}

#[test]
fn timing_survives_the_graph_value_a_board_is_rebuilt_from() {
    let selection = ReferenceCatalog::bundled()
        .unwrap()
        .resolve("x70", "x70-110")
        .unwrap();
    let mut timed = graph();
    time_data_cache(&mut timed, &selection).unwrap();
    let rebuilt: factory::Graph = serde_json::from_value(value(&selection, &timed, RATE)).unwrap();
    for processor in &rebuilt.processors {
        let cache = processor
            .rprofile
            .as_ref()
            .and_then(|rprofile| rprofile.data_cache.as_ref())
            .unwrap();
        assert!(cache.timing.is_some());
        assert!(cache.checked.is_empty());
    }
}
