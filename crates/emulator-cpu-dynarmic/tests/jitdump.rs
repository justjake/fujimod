#![cfg(all(feature = "jit", target_arch = "x86_64", target_os = "linux"))]

//! The jitdump keeps every block a JIT emitted, with its time, across code
//! cache clears. This binary holds one test, so it sets the dump directory
//! before any JIT in the process registers code.

use fujimod_emulator_cpu::{Cpu, Model, Run};
use fujimod_emulator_cpu_dynarmic::Core;

const CODE: u64 = 0x1000;
const LOOP: [u8; 6] = [
    0x01, 0x20, // movs r0, #1
    0x01, 0x30, // adds r0, #1
    0xfd, 0xe7, // b . - 2
];

struct Load {
    timestamp: u64,
    tid: u32,
    address: u64,
    name: String,
}

fn loads(dump: &[u8]) -> Vec<Load> {
    let word = |at: usize| u32::from_le_bytes(dump[at..at + 4].try_into().unwrap());
    let quad = |at: usize| u64::from_le_bytes(dump[at..at + 8].try_into().unwrap());
    assert_eq!(word(0), 0x4A69_5444, "jitdump magic");
    assert_eq!(word(4), 1, "jitdump version");
    assert_eq!(word(12), 62, "EM_X86_64");
    assert_eq!(word(20), std::process::id());
    let mut records = Vec::new();
    let mut at = word(8) as usize;
    while at < dump.len() {
        let (id, size) = (word(at), word(at + 4) as usize);
        assert!(size >= 56 && at + size <= dump.len(), "record at {at:#x}");
        if id == 0 {
            let code_size = quad(at + 40) as usize;
            let name = &dump[at + 56..at + size - code_size];
            assert_eq!(name.last(), Some(&0), "name terminator");
            assert_eq!(quad(at + 24), quad(at + 32), "vma equals code address");
            records.push(Load {
                timestamp: quad(at + 8),
                tid: word(at + 20),
                address: quad(at + 32),
                name: String::from_utf8(name[..name.len() - 1].to_vec()).unwrap(),
            });
        }
        at += size;
    }
    records
}

fn run(cpu: &Core) {
    cpu.run(Run {
        begin: CODE | 1,
        until: None,
        watchdog_us: 0,
        instructions: Some(64),
    })
    .unwrap();
}

#[test]
fn blocks_from_before_and_after_a_cache_clear_stay_in_the_jitdump() {
    let directory = std::env::temp_dir().join(format!("fujimod-jitdump-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    // SAFETY: the only test in this binary, before any thread reads the environment.
    unsafe { std::env::set_var("FUJIMOD_JITDUMP_DIR", &directory) };

    let cpu = Core::new(Model::CortexM4).unwrap();
    cpu.map_zeroed(CODE, 0x1000, 7).unwrap();
    cpu.write_memory(CODE, &LOOP).unwrap();
    run(&cpu);
    cpu.invalidate_code(None).unwrap();
    run(&cpu);

    let path = directory.join(format!("jit-{}.dump", std::process::id()));
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
    assert!(
        maps.lines()
            .any(|line| line.ends_with(path.to_str().unwrap()) && line.contains("r-x")),
        "perf finds the dump through an executable mapping"
    );
    let records = loads(&std::fs::read(&path).unwrap());
    std::fs::remove_dir_all(&directory).unwrap();

    let blocks: Vec<_> = records
        .iter()
        .filter(|load| load.name.starts_with("a32_t00001000_"))
        .collect();
    assert!(
        blocks.len() >= 2,
        "one load per cache epoch: {:?}",
        records.iter().map(|load| &load.name).collect::<Vec<_>>()
    );
    assert!(
        blocks
            .windows(2)
            .all(|pair| pair[0].timestamp <= pair[1].timestamp)
    );
    assert!(blocks.iter().all(|load| load.tid != 0 && load.address != 0));
}
