//! Signed, source-authored checks for synchronous exits at a native time limit.
#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn main() {
    panic!("trap_budget requires macOS ARM64");
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn main() -> Result<(), String> {
    use fujimod_emulator_cpu::*;
    use fujimod_emulator_cpu_hvf::Vm;
    use std::ffi::c_void;

    const CODE: u64 = 0x10000;
    const DEVICE: u64 = 0x8000000;
    const TINY_BUDGET: usize = 1;
    const ATTEMPTS: usize = 32;

    fn set(cpu: &dyn Cpu, register: Register, value: u64) {
        cpu.write_register(register, &value.to_le_bytes()).unwrap();
    }
    fn get(cpu: &dyn Cpu, register: Register) -> u64 {
        let mut bytes = [0; 8];
        cpu.read_register(register, &mut bytes).unwrap();
        u64::from_le_bytes(bytes)
    }
    fn code(cpu: &dyn Cpu, word: u32) {
        // The following instruction cannot repeat the access or escape the budget.
        let bytes = [word, 0x14000000]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        cpu.write_memory(CODE, &bytes).unwrap();
    }
    fn run(cpu: &dyn Cpu, begin: u64, budget: usize) -> Result<Exit, String> {
        cpu.run(Run {
            begin,
            until: None,
            watchdog_us: 1_000_000,
            instructions: Some(budget),
        })
        .map_err(|error| error.to_string())
    }

    let vm = Vm::new()?;
    let cpu = vm.cpu(Model::ArmV8A)?;
    cpu.map_zeroed(CODE, 0x4000, 7)?;
    cpu.set_execution_policy(ExecutionPolicy::Interactive)?;

    // Implementation-defined MRS/MSR must reach the framework owner even if
    // the native exit consumed more than the whole time budget. A canceled
    // entry may retry, but cannot indefinitely hide the synchronous trap.
    let encoding = 0xcf91_u16;
    for (read, word) in [
        (true, 0xd5200001 | (u32::from(encoding) << 5)),
        (false, 0xd5000001 | (u32::from(encoding) << 5)),
    ] {
        for budget in [20_000_000, TINY_BUDGET] {
            code(&cpu, word);
            set(&cpu, Register::X(1), 0x55);
            let mut observed = false;
            for _ in 0..ATTEMPTS {
                match run(&cpu, CODE, budget)? {
                    Exit::Trap(trap) => {
                        assert_eq!(trap.syndrome >> 26, 0x18);
                        assert_eq!(trap.syndrome & 1 != 0, read);
                        assert_eq!((trap.syndrome >> 5) & 31, 1);
                        assert_eq!(
                            arm::SystemRegister::from_trap_syndrome(trap.syndrome).encoding()?,
                            encoding
                        );
                        observed = true;
                        break;
                    }
                    Exit::Stopped => assert_eq!(get(&cpu, Register::Pc), CODE),
                    other => return Err(format!("unexpected system-register exit: {other:?}")),
                }
            }
            assert!(
                observed,
                "lost synchronous system-register trap: read={read}, budget={budget}"
            );
            assert_eq!(get(&cpu, Register::Pc), CODE);
            assert_eq!(get(&cpu, Register::X(1)), 0x55);
        }
    }
    println!("PASS: MRS and MSR traps survive an exhausted native budget");

    #[derive(Default)]
    struct Device {
        reads: usize,
        writes: Vec<u64>,
    }
    unsafe fn read(_: u64, size: u32, data: *mut c_void) -> u64 {
        assert_eq!(size, 8);
        let device = unsafe { &mut *data.cast::<Device>() };
        device.reads += 1;
        0x1234
    }
    unsafe fn write(_: u64, size: u32, value: u64, data: *mut c_void) {
        assert_eq!(size, 8);
        let device = unsafe { &mut *data.cast::<Device>() };
        device.writes.push(value);
    }
    let mut device = Box::<Device>::default();
    unsafe {
        cpu.map_mmio(
            DEVICE,
            0x4000,
            Mmio {
                read,
                write,
                data: std::ptr::from_mut(&mut *device).cast(),
            },
        )?;
    }
    set(&cpu, Register::X(1), DEVICE);
    for (load, word) in [(true, 0xf9400020), (false, 0xf9000020)] {
        code(&cpu, word); // ldr/str x0, [x1]
        set(&cpu, Register::X(0), 0x5678);
        let mut completed = false;
        for _ in 0..ATTEMPTS {
            assert!(matches!(run(&cpu, CODE, TINY_BUDGET)?, Exit::Stopped));
            if get(&cpu, Register::Pc) == CODE + 4 {
                completed = true;
                break;
            }
            assert_eq!(get(&cpu, Register::Pc), CODE);
        }
        assert!(completed, "lost MMIO access at native budget: load={load}");
        assert_eq!(device.reads, 1);
        assert_eq!(
            get(&cpu, Register::X(0)),
            if load { 0x1234 } else { 0x5678 }
        );
        assert_eq!(
            device.writes.as_slice(),
            if load { &[][..] } else { &[0x5678][..] }
        );
        assert!(matches!(run(&cpu, CODE + 4, TINY_BUDGET)?, Exit::Stopped));
        assert_eq!(device.reads, 1);
        assert_eq!(device.writes.len(), usize::from(!load));
    }
    cpu.unmap(DEVICE, 0x4000)?;
    println!("PASS: MMIO completes exactly once at the native budget boundary");

    code(&cpu, 0xd503207f); // wfi
    let mut waited = false;
    for _ in 0..ATTEMPTS {
        match run(&cpu, CODE, TINY_BUDGET)? {
            Exit::Hint(Hint::WaitForInterrupt) => {
                waited = true;
                break;
            }
            Exit::Stopped => assert_eq!(get(&cpu, Register::Pc), CODE),
            other => return Err(format!("unexpected WFI exit: {other:?}")),
        }
    }
    assert!(waited, "lost WFI at native budget boundary");
    assert_eq!(get(&cpu, Register::Pc), CODE + 4);
    println!("PASS: WFI retires at the native budget boundary");
    Ok(())
}
