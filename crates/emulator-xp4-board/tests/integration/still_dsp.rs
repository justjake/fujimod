//! The XP4 still DSP host interface on the board: a synthetic ARM program
//! drives the driver's load, constant-table copy, submit, completion wait,
//! halt and the reads after the end, on the stand-in core and on the
//! reference core with a test-supplied job effect.
use crate::support;
use fujimod_emulator_xp4_board::dsp::JOB_REQUEST;
use serde_json::{Value, json};

const CBAR: u32 = 0x2000_0000;
/// The GIC distributor's set-pending word holding line 145 (bit 17).
const PENDING_145: u32 = CBAR + 0x1000 + 0x200 + 4 * (145 / 32);
const LINE_145: u32 = 1 << (145 % 32);
const IRQ: u32 = 145;
const RUN_TICKS: u64 = 400;

const CONTROL: u32 = 0xfa00_0000;
const STATUS: u32 = 0xfa40_0518;
const CLOCK: [u32; 2] = [0xff48_2000, 0xff48_2004];
const SYSTEM: u32 = 0xfff4_aa10;
const PROGRAM: u32 = 0xfff4_aa1c;
const GATES: u32 = 0xfff4_aa20;
const MEMORY_TYPE: u32 = 0xfff4_a760;
const BANKS: [u32; 2] = [0xfff4_a768, 0xfff4_a76c];

const CODE: usize = 0x1000;
const RESULT: usize = 0x3000;
const OUTPUT: usize = 0x3800;
const TABLE: usize = 0x4000;
/// The DSP program address the load writes; the device never reads it.
const DSP_PROGRAM: u32 = 0x8000;
const TABLE_BYTES: u32 = 0xa00;

/// A small ARM assembler with backward branches.
#[derive(Default)]
struct Asm(Vec<u32>);

impl Asm {
    fn here(&self) -> usize {
        self.0.len()
    }
    fn emit(&mut self, word: u32) {
        self.0.push(word);
    }
    fn mov32(&mut self, rd: u32, value: u32) {
        let (lo, hi) = (value & 0xffff, value >> 16);
        self.emit(0xe300_0000 | (lo >> 12) << 16 | rd << 12 | (lo & 0xfff)); // movw
        self.emit(0xe340_0000 | (hi >> 12) << 16 | rd << 12 | (hi & 0xfff)); // movt
    }
    fn str(&mut self, rt: u32, rn: u32, offset: u32) {
        self.emit(0xe580_0000 | rn << 16 | rt << 12 | offset);
    }
    fn ldr(&mut self, rt: u32, rn: u32, offset: u32) {
        self.emit(0xe590_0000 | rn << 16 | rt << 12 | offset);
    }
    /// `*address = value` through r3 and r2.
    fn store(&mut self, address: u32, value: u32) {
        self.mov32(3, address);
        self.mov32(2, value);
        self.str(2, 3, 0);
    }
    /// Branch with condition `cond` back to instruction `target`.
    fn branch(&mut self, cond: u32, target: usize) {
        let offset = (target as i64 - (self.here() as i64 + 2)) as u32 & 0x00ff_ffff;
        self.emit(cond << 28 | 0x0a00_0000 | offset);
    }
    /// Spin while `[rn] & mask` is nonzero (`NE`) or zero (`EQ`), with the
    /// value left in r2. `mask_imm` is an encoded ARM immediate.
    fn poll(&mut self, rn: u32, mask_imm: u32, cond: u32) {
        let top = self.here();
        self.ldr(2, rn, 0);
        self.emit(0xe310_0000 | 2 << 16 | mask_imm); // tst r2, #mask
        self.branch(cond, top);
    }
    fn bytes(&self) -> Vec<u8> {
        self.0.iter().flat_map(|w| w.to_le_bytes()).collect()
    }
}

const NE: u32 = 0x1;
const EQ: u32 = 0x0;

/// The driver's sequence, in its order; results go to `RESULT`:
/// +0 the pending word of line 145 after completion, +4 the same after the
/// halt, +8 local memory 0x80, +12 local memory 0x500 (the table's first
/// word), +16 the first DRAM output word.
fn program() -> Vec<u8> {
    let mut a = Asm::default();
    a.mov32(0, CONTROL);
    a.mov32(1, SYSTEM);
    a.mov32(9, RESULT as u32);
    a.mov32(10, PENDING_145);
    // Load: power-up, clocks, the row registers, the reset pulse.
    a.store(GATES, 0xffff_0000);
    a.store(SYSTEM, 1);
    a.store(SYSTEM, 1 | 4);
    a.store(SYSTEM, 1 | 4 | 2);
    a.store(CLOCK[1], 0x20);
    a.store(CLOCK[0], 0x20);
    a.store(PROGRAM, DSP_PROGRAM);
    a.store(CONTROL + 0x10, DSP_PROGRAM);
    a.store(MEMORY_TYPE, 0);
    a.store(CONTROL, 0);
    a.store(CONTROL + 0x14, DSP_PROGRAM + 0x100);
    a.store(CONTROL + 0x18, 0);
    a.store(CONTROL + 0x08, 0x030c_000c);
    a.store(SYSTEM, 1 | 2);
    a.mov32(4, STATUS);
    a.poll(4, 2, NE);
    a.store(SYSTEM, 1);
    a.store(SYSTEM, 0);
    // Submit: banks, the constant table, command words, job pointer.
    a.store(BANKS[0], 1);
    a.store(BANKS[1], 2);
    a.mov32(4, TABLE as u32);
    a.mov32(5, CONTROL + 0x500);
    a.mov32(6, TABLE_BYTES / 4);
    let copy = a.here();
    a.emit(0xe494_2004); // ldr r2, [r4], #4
    a.emit(0xe485_2004); // str r2, [r5], #4
    a.emit(0xe256_6001); // subs r6, r6, #1
    a.branch(NE, copy);
    a.store(CONTROL + 0x40, 0x1111_2222);
    a.store(CONTROL + 0x44, 0x3333_4444);
    a.store(CONTROL + 0x1c, 0x40);
    // Wait for ready (bit 16), then go.
    a.poll(0, 0x801, EQ);
    a.emit(0xe382_2001); // orr r2, r2, #1
    a.str(2, 0, 0);
    // Wait for the job to end (bit 0 clear), as the handler's entry would.
    a.poll(0, 1, NE);
    a.ldr(2, 10, 0);
    a.str(2, 9, 0);
    // Stop: set the halt, wait for bit 0 clear, clear the halt.
    a.ldr(7, 1, 0);
    a.emit(0xe387_7008); // orr r7, r7, #8
    a.str(7, 1, 0);
    a.poll(0, 1, NE);
    a.emit(0xe3c7_7008); // bic r7, r7, #8
    a.str(7, 1, 0);
    a.ldr(2, 10, 0);
    a.str(2, 9, 4);
    // Reads after the end.
    a.ldr(2, 0, 0x80);
    a.str(2, 9, 8);
    a.ldr(2, 0, 0x500);
    a.str(2, 9, 12);
    a.mov32(4, OUTPUT as u32);
    a.ldr(2, 4, 0);
    a.str(2, 9, 16);
    a.emit(0xeaff_fffe); // b .
    a.bytes()
}

fn definition(core: Option<&str>) -> Value {
    let mut definition = json!({
        "ram_size": 65536, "cores": 1, "discovery": false, "cbar": CBAR,
        "initial_registers": [[["Pc", CODE]]],
        "dsp": {"irq": IRQ, "run_ticks": RUN_TICKS}
    });
    if let Some(core) = core {
        definition["dsp_core"] = json!(core);
    }
    definition
}

fn table() -> Vec<u8> {
    (0..TABLE_BYTES).map(|i| (i * 7 + 3) as u8).collect()
}

fn start(core: Option<&str>) -> support::Board {
    let board = support::board(definition(core)).unwrap();
    board.write(CODE, &program()).unwrap();
    board.write(TABLE, &table()).unwrap();
    board
}

fn word(board: &support::Board, address: usize) -> u32 {
    board.word(address)
}

fn state(board: &support::Board) -> Value {
    board.0.borrow().board.state()
}

fn record_names(board: &support::Board) -> Vec<String> {
    board
        .device_records()
        .into_iter()
        .filter_map(|r| r["name"].as_str().map(str::to_owned))
        .filter(|name| name.starts_with("XP4 DSP"))
        .collect()
}

#[test]
fn the_stand_in_core_serves_the_driver_sequence_with_no_effect() {
    let board = start(None);
    board.run_board(20_000, 1).unwrap();
    assert_eq!(board.failure(), None);
    assert_eq!(
        word(&board, RESULT) & LINE_145,
        LINE_145,
        "raised at completion"
    );
    assert_eq!(
        word(&board, RESULT + 4) & LINE_145,
        0,
        "dropped by the halt"
    );
    assert_eq!(word(&board, RESULT + 8), 0, "the stand-in writes nothing");
    let table = table();
    assert_eq!(
        word(&board, RESULT + 12),
        u32::from_le_bytes(table[..4].try_into().unwrap())
    );
    assert_eq!(word(&board, RESULT + 16), 0);
    let dsp = board.state("xp4-dsp");
    assert_eq!(dsp["core"], "stand-in");
    assert_eq!(dsp["commands"], 1);
    assert_eq!(dsp["words"][BANKS[1].to_string()], 2);
    assert_eq!(
        record_names(&board),
        ["XP4 DSP job started", "XP4 DSP job completed"]
    );
    let board_state = state(&board);
    assert_eq!(board_state["counts_as_boot"], true);
    assert_eq!(board_state["test_interventions"], json!([]));
    // The local memory holds the table the program copied.
    let local = board
        .0
        .borrow()
        .board
        .device_buffer("xp4-dsp", "local-memory")
        .unwrap();
    assert_eq!(&local[0x500 - 0x40..0x500 - 0x40 + table.len()], &table[..]);
}

#[test]
fn the_reference_core_takes_its_effect_from_the_test_host_and_reports_the_intervention() {
    let board = start(Some("reference"));
    board.run_board(20_000, 1).unwrap();
    assert_eq!(board.failure(), None);
    let requests = board.0.borrow_mut().board.take_host_requests().unwrap();
    assert_eq!(requests.len(), 1);
    let (device, request) = &requests[0];
    assert_eq!(request.kind, JOB_REQUEST);
    let paused_at = board.now();
    let payload = &request.payload;
    assert_eq!(
        u64::from_le_bytes(payload[..8].try_into().unwrap()),
        paused_at
    );
    let words: Vec<u32> = payload[8..44]
        .chunks(4)
        .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
        .collect();
    assert_eq!(
        words,
        [
            0x030c_000c,
            DSP_PROGRAM,
            DSP_PROGRAM + 0x100,
            0,
            0x40,
            DSP_PROGRAM,
            0,
            1,
            2
        ]
    );
    let local = &payload[44..];
    assert_eq!(
        &local[..8],
        &[0x22, 0x22, 0x11, 0x11, 0x44, 0x44, 0x33, 0x33]
    );
    assert_eq!(
        &local[0x500 - 0x40..0x500 - 0x40 + TABLE_BYTES as usize],
        &table()[..]
    );
    // The guest does not run while the request is open.
    let instructions = board.instructions();
    board.run_board(1_000, 1).unwrap();
    assert_eq!(board.instructions(), instructions);

    // The effect: one local word and one DRAM word, 1000 ticks after go.
    let mut result = vec![0u8];
    result.extend(1_000u64.to_le_bytes());
    result.extend(1u32.to_le_bytes());
    result.extend(0x80u32.to_le_bytes());
    result.extend(4u32.to_le_bytes());
    result.extend(0xc0ff_ee00u32.to_le_bytes());
    result.extend(1u32.to_le_bytes());
    result.extend((OUTPUT as u64).to_le_bytes());
    result.extend(4u32.to_le_bytes());
    result.extend(0x5eed_1234u32.to_le_bytes());
    board
        .0
        .borrow_mut()
        .board
        .complete_host_request(*device, request.id, &result)
        .unwrap();
    assert_eq!(board.next_device_tick(), Some(paused_at + 1_000));
    board.run_board(20_000, 1).unwrap();
    assert_eq!(board.failure(), None);
    assert!(board.now() >= paused_at + 1_000);
    assert_eq!(word(&board, RESULT) & LINE_145, LINE_145);
    assert_eq!(word(&board, RESULT + 4) & LINE_145, 0);
    assert_eq!(word(&board, RESULT + 8), 0xc0ff_ee00);
    assert_eq!(word(&board, RESULT + 16), 0x5eed_1234);

    let board_state = state(&board);
    assert_eq!(board_state["counts_as_boot"], false);
    assert_eq!(
        board_state["test_interventions"],
        json!([{"device": "xp4-dsp",
            "intervention": "xp4-dsp reference core: the test host supplies each DSP job's effect"}])
    );
    let dsp = board.state("xp4-dsp");
    assert_eq!(dsp["core"], "reference");
    assert_eq!(dsp["commands"], 1);
    assert_eq!(
        record_names(&board),
        [
            "XP4 DSP job started",
            "XP4 DSP reference job result",
            "XP4 DSP job completed"
        ]
    );
}

#[test]
fn the_core_is_a_declared_option_of_a_declared_dsp() {
    let mut unknown = definition(Some("xm4"));
    assert!(support::board(unknown.clone()).is_err());
    unknown["dsp_core"] = json!("stand-in");
    support::board(unknown).unwrap();
    let mut absent = definition(Some("reference"));
    absent.as_object_mut().unwrap().remove("dsp");
    let error = support::board(absent).err().unwrap();
    assert!(error.contains("requires a declared DSP"), "{error}");
}
