//! Cortex-A7 coprocessor instructions on Dynarmic against Unicorn: the
//! generic timer's registers, and instructions neither core answers, which
//! both refuse as invalid with the PC on them instead of stopping the process.
#![cfg(all(
    feature = "jit",
    any(target_arch = "aarch64", target_arch = "x86_64"),
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]

use fujimod_emulator_cpu::{Cpu, ExecutionError, Model, Register, Run, arm};
use fujimod_emulator_cpu_dynarmic::Core;
use fujimod_emulator_cpu_unicorn::Library;

const CODE: u32 = 0x1000;
const NOP: u32 = 0xe320_f000;

fn get(cpu: &dyn Cpu, register: Register) -> u32 {
    let mut bytes = [0; 4];
    assert_eq!(cpu.read_register(register, &mut bytes).unwrap(), 4);
    u32::from_le_bytes(bytes)
}

fn put(cpu: &dyn Cpu, register: Register, value: u32) {
    cpu.write_register(register, &value.to_le_bytes()).unwrap();
}

/// Unicorn, then Dynarmic, with `program` at CODE in Supervisor mode.
fn backends(program: &[u32]) -> [Box<dyn Cpu>; 2] {
    let cpus: [Box<dyn Cpu>; 2] = [
        Box::new(
            Library::linked()
                .unwrap()
                .open(Model::CortexA7, 1 << 20)
                .unwrap(),
        ),
        Box::new(Core::new(Model::CortexA7).unwrap()),
    ];
    let code: Vec<u8> = program.iter().flat_map(|word| word.to_le_bytes()).collect();
    for cpu in &cpus {
        cpu.map_zeroed(0, 0x10000, 7).unwrap();
        cpu.write_memory(CODE.into(), &code).unwrap();
        put(&**cpu, arm::CPSR, 0x1d3);
        for r in 0..13 {
            put(&**cpu, arm::CORE[r], 0x100 + r as u32);
        }
    }
    cpus
}

fn run(cpu: &dyn Cpu, entries: usize) -> Result<(), ExecutionError> {
    cpu.run(Run {
        begin: CODE.into(),
        until: None,
        watchdog_us: 0,
        instructions: Some(entries),
    })
    .map(|_| ())
}

fn registers(cpu: &dyn Cpu) -> [u32; 16] {
    std::array::from_fn(|r| get(cpu, if r == 15 { Register::Pc } else { arm::CORE[r] }))
}

/// The counter as (low, high) registers.
fn count(r: &[u32; 16], low: usize) -> u64 {
    u64::from(r[low]) | u64::from(r[low + 1]) << 32
}

#[test]
fn generic_timer_matches_unicorn() {
    let program = [
        0xee1e_0f10, // mrc p15, 0, r0, c14, c0, 0 (CNTFRQ)
        0xec54_3f0e, // mrrc p15, 0, r3, r4, c14 (CNTPCT)
        0xec41_2f4e, // mcrr p15, 4, r2, r1, c14 (CNTVOFF)
        0xec56_5f1e, // mrrc p15, 1, r5, r6, c14 (CNTVCT)
        0xec58_7f0e, // mrrc p15, 0, r7, r8, c14 (CNTPCT)
        NOP,
    ];
    let cpus = backends(&program);
    let mut first = Vec::new();
    for cpu in &cpus {
        run(&**cpu, 5).unwrap();
        let r = registers(&**cpu);
        assert_eq!(r[15], CODE + 20);
        // CNTFRQ resets to 62.5 MHz.
        assert_eq!(r[0], 62_500_000);
        let (physical, virtual_count, later) = (count(&r, 3), count(&r, 5), count(&r, 7));
        // CNTVOFF applies in Secure state too. The count is 64 bits modulo:
        // on a host up for less than the offset (a fresh CI runner) the
        // virtual count wraps below zero.
        let offset: u64 = 0x101_0000_0102;
        let restored = virtual_count.wrapping_add(offset);
        assert!(physical != 0 && physical <= restored && restored <= later);
        first.push(physical);
    }
    // Both count the host's monotonic clock in 16 ns steps.
    assert!(first[0].abs_diff(first[1]) < 60 * 62_500_000);
}

/// Every 64-bit CP15 transfer: MCRR then MRRC of one (opc1, CRm), and an
/// MRRC alone, refused or answered alike with the same values.
#[test]
fn every_64_bit_cp15_transfer_matches_unicorn() {
    let mut answered = Vec::new();
    for opc1 in 0..16 {
        for crm in 0..16 {
            let send = 0xec45_1f00 | opc1 << 4 | crm; // mcrr p15, opc1, r1, r5, crm
            let get = 0xec58_7f00 | opc1 << 4 | crm; // mrrc p15, opc1, r7, r8, crm
            for program in [[send, get, NOP], [get, NOP, NOP]] {
                let cpus = backends(&program);
                let entries = if program[1] == NOP { 1 } else { 2 };
                let results = cpus.each_ref().map(|cpu| run(&**cpu, entries).is_ok());
                assert_eq!(results[0], results[1], "{program:08x?}");
                let mut r = cpus.each_ref().map(|cpu| registers(&**cpu));
                if results[0] && crm == 14 && opc1 <= 1 && entries == 1 {
                    // A counter: compared above.
                    r.iter_mut().for_each(|r| (r[7], r[8]) = (0, 0));
                }
                assert_eq!(r[0], r[1], "{program:08x?}");
                if results[0] {
                    answered.push((opc1, crm, entries));
                }
            }
        }
    }
    assert_eq!(answered.len(), 18);
}

/// TTBR0, TTBR1 and PAR: the 32-bit views are the low halves.
#[test]
fn wide_translation_registers_alias_their_32_bit_views_like_unicorn() {
    let program = [
        0xec45_1f02, // mcrr p15, 0, r1, r5, c2 (TTBR0)
        0xee12_9f10, // mrc p15, 0, r9, c2, c0, 0
        0xee02_3f10, // mcr p15, 0, r3, c2, c0, 0
        0xec58_7f02, // mrrc p15, 0, r7, r8, c2
        0xec46_2f07, // mcrr p15, 0, r2, r6, c7 (PAR)
        0xee17_af14, // mrc p15, 0, r10, c7, c4, 0
        0xec45_4f12, // mcrr p15, 1, r4, r5, c2 (TTBR1)
        0xee12_bf30, // mrc p15, 0, r11, c2, c0, 1
        0xec5c_0f12, // mrrc p15, 1, r0, r12, c2
        NOP,
    ];
    let cpus = backends(&program);
    for cpu in &cpus {
        run(&**cpu, 9).unwrap();
    }
    let [unicorn, dynarmic] = &cpus;
    let r = registers(&**unicorn);
    assert_eq!(
        [r[9], r[7], r[8], r[10], r[11], r[0], r[12]],
        [0x101, 0x103, 0x105, 0x102, 0x104, 0x104, 0x105]
    );
    assert_eq!(registers(&**dynarmic), r);
}

/// ATS1CPR, ATS1CPW, ATS1CUR and ATS1CUW through a short-descriptor table:
/// the PAR each leaves for a mapped section, an NS section, a small page, a
/// supersection, a permission fault and two translation faults.
#[test]
fn stage1_address_translations_match_unicorn() {
    const TABLE: u32 = 0x8000;
    const COARSE: u32 = 0xc000;
    let program = [
        0xe3a0_0902, // mov r0, #0x8000
        0xee02_0f10, // mcr p15, 0, r0, c2, c0, 0 (TTBR0)
        0xe3a0_0000, // mov r0, #0
        0xee02_0f50, // mcr p15, 0, r0, c2, c0, 2 (TTBCR)
        0xe3a0_0001, // mov r0, #1
        0xee03_0f10, // mcr p15, 0, r0, c3, c0, 0 (DACR: domain 0 client)
        0xee11_0f10, // mrc p15, 0, r0, c1, c0, 0
        0xe380_0001, // orr r0, r0, #1
        0xee01_0f10, // mcr p15, 0, r0, c1, c0, 0 (MMU on)
        0xf57f_f06f, // isb
        0xee07_1f38, // mcr p15, 0, r1, c7, c8, 1 (ATS1CPW)
        0xee17_7f14, // mrc p15, 0, r7, c7, c4, 0 (PAR)
        0xee07_1f58, // mcr p15, 0, r1, c7, c8, 2 (ATS1CUR)
        0xee17_8f14, // mrc p15, 0, r8, c7, c4, 0
        0xee07_2f18, // mcr p15, 0, r2, c7, c8, 0 (ATS1CPR)
        0xee17_9f14, // mrc p15, 0, r9, c7, c4, 0
        0xee07_3f38, // mcr p15, 0, r3, c7, c8, 1 (ATS1CPW)
        0xee17_af14, // mrc p15, 0, r10, c7, c4, 0
        0xee07_4f78, // mcr p15, 0, r4, c7, c8, 3 (ATS1CUW)
        0xee17_bf14, // mrc p15, 0, r11, c7, c4, 0
        0xee07_5f18, // mcr p15, 0, r5, c7, c8, 0 (ATS1CPR)
        0xee17_cf14, // mrc p15, 0, r12, c7, c4, 0
        0xee07_6f18, // mcr p15, 0, r6, c7, c8, 0 (ATS1CPR)
        0xee17_0f14, // mrc p15, 0, r0, c7, c4, 0
        NOP,
    ];
    let mut table: Vec<(u32, u32)> = vec![
        (0, 0x0000_0c02),           // identity section, AP 3
        (1, 0x0040_0402),           // to 0x00400000, AP 1 (PL1 only)
        (2, 0x0010_0c02 | 1 << 19), // to 0x00100000, NS
        (3, COARSE | 1),            // coarse table
    ];
    // Index 4 stays a translation fault. A supersection at 0x01000000 to 0x02000000.
    table.extend((16..32).map(|index| (index, 0x0200_0c02 | 1 << 18)));
    let cpus = backends(&program);
    for cpu in &cpus {
        for (index, descriptor) in &table {
            cpu.write_memory(u64::from(TABLE + 4 * index), &descriptor.to_le_bytes())
                .unwrap();
        }
        // A small page to 0x5000, AP 3; the next page is a translation fault.
        cpu.write_memory(COARSE.into(), &0x5032_u32.to_le_bytes())
            .unwrap();
        for (r, address) in [
            0x0010_0123,
            0x0020_0456,
            0x0030_0789,
            0x0030_1000,
            0x0040_0000,
            0x0123_4567,
        ]
        .into_iter()
        .enumerate()
        {
            put(&**cpu, arm::CORE[r + 1], address);
        }
        run(&**cpu, program.len() - 1).unwrap();
    }
    let [unicorn, dynarmic] = &cpus;
    let r = registers(&**unicorn);
    assert_eq!(
        [r[7], r[8], r[9], r[10], r[11], r[12], r[0]],
        [
            0x0040_0000,
            0x1b,
            0x0010_0200,
            0x5000,
            0xf,
            0xb,
            0x0200_0002
        ]
    );
    assert_eq!(registers(&**dynarmic), r);
}

/// Instructions neither core answers, each after a NOP.
const UNANSWERED: [u32; 4] = [
    0xee00_0710, // mcr p7, 0, r0, c0, c0, 0
    0xee00_0f00, // cdp p15, 0, c0, c0, c0, 0
    0xec51_0f0f, // mrrc p15, 0, r0, r1, c15
    0xfe10_0f10, // mrc2 p15, 0, r0, c0, c0, 0
];

#[test]
fn unanswered_coprocessor_instructions_are_refused_like_unicorn() {
    for word in UNANSWERED {
        let cpus = backends(&[NOP, word, NOP]);
        for cpu in &cpus {
            let result = run(&**cpu, 3);
            assert!(
                matches!(result, Err(ExecutionError::InvalidInstruction(_))),
                "{word:#010x}: {result:?}"
            );
        }
        let [unicorn, dynarmic] = &cpus;
        assert_eq!(
            registers(&**dynarmic),
            registers(&**unicorn),
            "{word:#010x}"
        );
        assert_eq!(get(&**dynarmic, Register::Pc), CODE + 4);
        assert_eq!(get(&**dynarmic, arm::CPSR), get(&**unicorn, arm::CPSR));
    }
}

#[test]
fn unanswered_coprocessor_instructions_retire_on_a_failed_condition() {
    let cpus = backends(&[
        0xe150_0000, // cmp r0, r0
        0x1e00_0710, // mcrne p7, 0, r0, c0, c0, 0
        0x1c51_0f0f, // mrrcne p15, 0, r0, r1, c15
        NOP,
    ]);
    for cpu in &cpus {
        run(&**cpu, 3).unwrap();
    }
    let [unicorn, dynarmic] = &cpus;
    assert_eq!(registers(&**dynarmic), registers(&**unicorn));
    assert_eq!(get(&**dynarmic, Register::Pc), CODE + 12);
}

#[test]
fn unanswered_thumb_coprocessor_instructions_are_refused_like_unicorn() {
    let cpus = backends(&[
        0xe28f_0001, // add r0, pc, #1
        0xe12f_ff10, // bx r0
        0x0710_ee00, // mcr p7, 0, r0, c0, c0, 0
        0xbf00_bf00, // nop; nop
    ]);
    for cpu in &cpus {
        let result = run(&**cpu, 3);
        assert!(
            matches!(result, Err(ExecutionError::InvalidInstruction(_))),
            "{result:?}"
        );
    }
    let [unicorn, dynarmic] = &cpus;
    assert_eq!(registers(&**dynarmic), registers(&**unicorn));
    assert_eq!(get(&**dynarmic, Register::Pc), CODE + 8);
    assert_eq!(get(&**dynarmic, arm::CPSR), get(&**unicorn, arm::CPSR));
}
