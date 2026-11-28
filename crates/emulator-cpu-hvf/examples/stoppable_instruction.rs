//! Signed, source-authored regression for interception before instruction entry.
#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn main() {
    panic!("requires macOS ARM64");
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn main() -> Result<(), String> {
    use fujimod_emulator_cpu::*;
    use fujimod_emulator_cpu_hvf::Vm;
    use std::ffi::c_void;
    struct Context<'a> {
        cpu: &'a dyn Cpu,
        calls: usize,
    }
    unsafe fn stop(_: u64, _: u32, data: *mut c_void) {
        let context = unsafe { &mut *data.cast::<Context<'_>>() };
        context.calls += 1;
        context.cpu.stop_before_instruction().unwrap();
    }
    fn get(cpu: &dyn Cpu, r: Register) -> u64 {
        let mut raw = [0; 8];
        cpu.read_register(r, &mut raw).unwrap();
        u64::from_le_bytes(raw)
    }
    let vm = Vm::new()?;
    let cpu = vm.cpu(Model::ArmV8A)?;
    cpu.map_zeroed(0x10000, 0x4000, 7)?;
    cpu.write_memory(0x10000, &0x91000400u32.to_le_bytes())?; // ADD x0,x0,#1
    cpu.write_register(Register::X(0), &41u64.to_le_bytes())?;
    let mut context = Context {
        cpu: &cpu,
        calls: 0,
    };
    assert!(cpu.stop_before_instruction().is_err());
    let hook = unsafe {
        cpu.install_hook(Hook::Instruction {
            callback: stop,
            data: (&mut context as *mut Context<'_>).cast(),
            range: HookRange::Inclusive {
                begin: 0x10000,
                end: 0x10000,
            },
        })?
    };
    cpu.run(Run {
        begin: 0x10000,
        until: Some(0x10004),
        instructions: Some(1),
        watchdog_us: 1_000_000,
    })
    .map_err(|e| e.to_string())?;
    assert_eq!(context.calls, 1);
    assert_eq!(get(&cpu, Register::Pc), 0x10000);
    assert_eq!(get(&cpu, Register::X(0)), 41);
    assert_eq!(cpu.instruction_progress(), Some(0));
    cpu.remove_hook(hook)?;
    cpu.run(Run {
        begin: 0x10000,
        until: Some(0x10004),
        instructions: Some(1),
        watchdog_us: 1_000_000,
    })
    .map_err(|e| e.to_string())?;
    assert_eq!(get(&cpu, Register::Pc), 0x10004);
    assert_eq!(get(&cpu, Register::X(0)), 42);
    assert_eq!(cpu.instruction_progress(), Some(1));
    assert!(cpu.stop_before_instruction().is_err());
    println!(
        "stoppable instruction: unchanged PC/registers and zero entries, then one-entry resume passed"
    );

    // A responder publishes its flag and parks at MMIO. The initiator must
    // retire its own MMIO at the owner barrier without clearing that flag.
    const FLAG: u64 = 0x12000;
    const DEVICE: u64 = 0x8000000;
    const RESPONDER: u64 = 0x10100;
    const INITIATOR: u64 = 0x10200;
    unsafe fn read_device(_: u64, _: u32, _: *mut c_void) -> u64 {
        0
    }
    unsafe fn write_device(_: u64, _: u32, _: u64, _: *mut c_void) {}
    fn wait(cpu: &dyn Cpu, run: RunToken, wakeup: &RunWakeup) -> Result<RunStatus, String> {
        loop {
            let generation = wakeup.generation();
            match cpu.poll_run(run).map_err(|error| error.to_string())? {
                RunStatus::Running => wakeup.wait_for_change(generation),
                status => return Ok(status),
            }
        }
    }
    let peer = vm.cpu(Model::ArmV8A)?;
    let wakeup = RunWakeup::default();
    for processor in [&cpu, &peer] {
        processor.set_execution_policy(ExecutionPolicy::Interactive)?;
        processor.set_run_wakeup(wakeup.clone())?;
        processor.write_register(Register::Pstate, &0x3c5u64.to_le_bytes())?;
        processor.write_register(Register::X(0), &1u64.to_le_bytes())?;
        processor.write_register(Register::X(1), &FLAG.to_le_bytes())?;
        processor.write_register(Register::X(2), &DEVICE.to_le_bytes())?;
        unsafe {
            processor.map_mmio(
                DEVICE,
                0x4000,
                Mmio {
                    read: read_device,
                    write: write_device,
                    data: std::ptr::null_mut(),
                },
            )?;
        }
    }
    let code = |address, words: &[u32]| {
        cpu.write_memory(
            address,
            &words
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect::<Vec<_>>(),
        )
    };
    peer.write_register(Register::X(11), &0u64.to_le_bytes())?;
    code(
        RESPONDER,
        &[
            0xd5087e4b, // dc cisw, x11
            0xd5033f9f, // dsb sy
            0xb9000020, // str w0, [x1]
            0xb9400040, // ldr w0, [x2]
            0xd503207f, // wfi
        ],
    )?;
    code(
        INITIATOR,
        &[
            0xb9400040, // ldr w0, [x2]
            0xb900003f, // str wzr, [x1]
            0xd503207f, // wfi
        ],
    )?;
    let request = |begin| Run {
        begin,
        until: None,
        instructions: Some(100_000_000),
        watchdog_us: 2_000_000,
    };
    let peer_run = peer
        .start_run(request(RESPONDER))
        .map_err(|error| error.to_string())?;
    assert!(matches!(
        wait(&peer, peer_run, &wakeup)?,
        RunStatus::CallbackPending
    ));
    assert_eq!(get(&peer, Register::Pc), RESPONDER + 12);
    let issuer_run = cpu
        .start_run(request(INITIATOR))
        .map_err(|error| error.to_string())?;
    assert!(matches!(
        wait(&cpu, issuer_run, &wakeup)?,
        RunStatus::CallbackPending
    ));
    cpu.service_pending_callback_in_place(issuer_run, &mut |_| unreachable!(), &mut || {
        assert_eq!(get(&cpu, Register::Pc), INITIATOR);
        assert!(matches!(
            peer.poll_run(peer_run)?,
            RunStatus::CallbackPending
        ));
        cpu.request_pause(issuer_run)
    })
    .map_err(|error| error.to_string())?;
    assert!(matches!(
        wait(&cpu, issuer_run, &wakeup)?,
        RunStatus::Complete(Ok(Exit::Stopped))
    ));
    assert_eq!(get(&cpu, Register::Pc), INITIATOR + 4);
    let mut flag = [0; 4];
    cpu.read_memory(FLAG, &mut flag)?;
    assert_eq!(u32::from_le_bytes(flag), 1);
    peer.request_pause(peer_run)
        .map_err(|error| error.to_string())?;
    peer.service_pending_callback(peer_run)
        .map_err(|error| error.to_string())?;
    assert!(matches!(
        wait(&peer, peer_run, &wakeup)?,
        RunStatus::Complete(Ok(Exit::Stopped))
    ));
    cpu.run(request(INITIATOR + 4))
        .map_err(|error| error.to_string())?;
    cpu.read_memory(FLAG, &mut flag)?;
    assert_eq!(u32::from_le_bytes(flag), 0);
    println!("callback barrier preserved the peer flag until the guest clear ran");
    Ok(())
}
