//! Wire Unicorn's native AArch64 exclusives into the board's physical domain.

use super::*;
use crate::ffi;

impl Core {
    /// Join the exclusive monitor of this board's shared memory.
    pub fn with_board_exclusives(self, invalidates_on_write: bool) -> Result<Self, String> {
        let e = &self.execution;
        if e.a32 || e.a64_monitor.get().is_some() {
            return Err("board AArch64 exclusives must be configured once".into());
        }
        let owner = e
            .memory
            .monitors
            .lock()
            .map_err(|_| "exclusive monitors poisoned")?
            .register_native(64, invalidates_on_write)?;
        e.watch_a64_exclusives.set(invalidates_on_write);
        e.a64_monitor.set(Some(owner));
        e.cpu.check(unsafe {
            ffi::uc_embedder_set_a64_exclusive(
                e.cpu.raw,
                Some(exclusive),
                Rc::as_ptr(e).cast_mut().cast(),
            )
        })?;
        Ok(self)
    }
}

// Keep in sync with enum uc_embedder_exclusive_op in Unicorn.
const CLEAR: u32 = 0;
const LOAD: u32 = 1;
const CHECK: u32 = 2;
const WRITTEN: u32 = 3;

unsafe extern "C" fn exclusive(data: *mut c_void, address: u64, size: usize, op: u32) -> bool {
    let e = unsafe { &*data.cast::<Execution>() };
    let mut allowed = true;
    e.guarded(|| {
        let owner = e.a64_monitor.get().ok_or("missing AArch64 monitor owner")?;
        let physical = if op == CLEAR {
            None
        } else {
            // The native engine owns address faults and the host CAS.
            e.memory.canonical(e.id.get(), address, size).ok()
        };
        if op == LOAD
            && physical.is_some()
            && e.watch_a64_exclusives.get()
            && !e.memory.window_write_watches()
        {
            e.memory.watch_exclusive(e.id.get(), address, size)?;
        }
        let mut monitor = e
            .memory
            .monitors
            .lock()
            .map_err(|_| "exclusive monitors poisoned")?;
        match (op, physical) {
            (LOAD, Some(physical)) => monitor.load(owner, physical, size),
            (CHECK, Some(physical)) => {
                allowed = monitor.reservation(owner)
                    == Some(exclusive::Reservation {
                        address: physical,
                        size,
                    });
            }
            (WRITTEN, Some(physical)) => monitor.written(Some((physical, size)))?,
            _ => monitor.clear(owner),
        }
        if op == CHECK && allowed && e.exclusive_yield.get() {
            // The store completes with its block; the run ends at the next.
            e.yield_pending.set(true);
        }
        Ok(())
    });
    allowed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;
    use fujimod_emulator_cpu::memory::Backing;

    #[test]
    fn aliased_peer_store_of_the_same_value_clears_an_aarch64_reservation() {
        let memory = Memory::default();
        let backing = Backing::aligned_zeros(4096, 4096).unwrap();
        let cpu = |code, data| {
            let raw = test_support::library()
                .open(Model::ArmV8A, 1 << 20)
                .unwrap();
            let cpu = Core::new(raw, memory.clone())
                .unwrap()
                .with_board_exclusives(true)
                .unwrap();
            cpu.map_zeroed(code, 4096, 7).unwrap();
            unsafe {
                cpu.map_physical(
                    data,
                    0x4000,
                    4096,
                    3,
                    NonNull::new(backing.as_ptr()).unwrap(),
                )
                .unwrap();
            }
            cpu.write_register(Register::X(1), &data.to_le_bytes())
                .unwrap();
            cpu
        };
        let reader = cpu(0x1000, 0x4000);
        let writer = cpu(0x2000, 0x8000);
        reader
            .write_memory(0x1000, &0x885f_7c20u32.to_le_bytes())
            .unwrap(); // ldxr w0, [x1]
        reader
            .write_memory(0x1004, &0x8802_7c23u32.to_le_bytes())
            .unwrap(); // stxr w2, w3, [x1]
        writer
            .write_memory(0x2000, &0xb900_0020u32.to_le_bytes())
            .unwrap(); // str w0, [x1]
        writer
            .write_memory(0x2004, &0x885f_7c20u32.to_le_bytes())
            .unwrap(); // ldxr w0, [x1]
        writer
            .write_memory(0x2008, &0x8802_7c3fu32.to_le_bytes())
            .unwrap(); // stxr w2, wzr, [x1]
        reader
            .write_register(Register::X(3), &7u64.to_le_bytes())
            .unwrap();
        let instruction = |cpu: &Core, begin| {
            cpu.run(Run {
                begin,
                until: None,
                instructions: Some(1),
                watchdog_us: 0,
            })
            .unwrap();
            assert_eq!(cpu.instruction_progress(), Some(1));
        };
        instruction(&reader, 0x1000);
        instruction(&writer, 0x2000);
        instruction(&reader, 0x1004);
        assert_eq!(reader.execution.scalar(Register::X(2)).unwrap(), 1);
        instruction(&reader, 0x1000);
        instruction(&writer, 0x2004);
        instruction(&writer, 0x2008);
        assert_eq!(writer.execution.scalar(Register::X(2)).unwrap(), 0);
        instruction(&reader, 0x1004);
        assert_eq!(reader.execution.scalar(Register::X(2)).unwrap(), 1);
        instruction(&reader, 0x1000);
        instruction(&reader, 0x1004);
        assert_eq!(reader.execution.scalar(Register::X(2)).unwrap(), 0);
        let mut value = [0; 4];
        writer.read_memory(0x8000, &mut value).unwrap();
        assert_eq!(u32::from_le_bytes(value), 7);
    }

    #[test]
    fn a_doubleword_store_exclusive_completes_in_a_parallel_translation() {
        // Parallel windows translate with CF_PARALLEL. A 64-bit store-exclusive
        // there needs the host's 64-bit compare-exchange (CONFIG_ATOMIC64);
        // without it the store exits to EXCP_ATOMIC, which Unicorn does not
        // step: the instruction runs again, never storing, until the limit.
        let memory = Memory::default();
        let backing = Backing::aligned_zeros(4096, 4096).unwrap();
        let raw = test_support::library()
            .open(Model::ArmV8A, 1 << 20)
            .unwrap();
        let cpu = Core::new(raw, memory)
            .unwrap()
            .with_board_exclusives(true)
            .unwrap();
        cpu.map_zeroed(0x1000, 4096, 7).unwrap();
        unsafe {
            cpu.map_physical(
                0x4000,
                0x4000,
                4096,
                3,
                NonNull::new(backing.as_ptr()).unwrap(),
            )
            .unwrap();
        }
        let words: [u32; 2] = [
            0xc85f_7c20, // ldxr x0, [x1]
            0xc802_7c23, // stxr w2, x3, [x1]
        ];
        for (i, word) in words.iter().enumerate() {
            cpu.write_memory(0x1000 + 4 * i as u64, &word.to_le_bytes())
                .unwrap();
        }
        cpu.write_register(Register::X(1), &0x4000u64.to_le_bytes())
            .unwrap();
        cpu.write_register(Register::X(2), &9u64.to_le_bytes())
            .unwrap();
        cpu.write_register(Register::X(3), &0x0123_4567_89ab_cdefu64.to_le_bytes())
            .unwrap();
        cpu.execution.cpu.set_parallel_cpus(true).unwrap();
        cpu.run(Run {
            begin: 0x1000,
            until: None,
            instructions: Some(2),
            watchdog_us: 0,
        })
        .unwrap();
        assert_eq!(cpu.instruction_progress(), Some(2));
        assert_eq!(cpu.execution.scalar(Register::X(2)).unwrap(), 0);
        let mut value = [0; 8];
        cpu.read_memory(0x4000, &mut value).unwrap();
        assert_eq!(u64::from_le_bytes(value), 0x0123_4567_89ab_cdef);
    }

    #[test]
    fn exclusive_store_yield_ends_the_run_at_the_block_after_a_successful_store() {
        let memory = Memory::default();
        let backing = Backing::aligned_zeros(4096, 4096).unwrap();
        let raw = test_support::library()
            .open(Model::ArmV8A, 1 << 20)
            .unwrap();
        let cpu = Core::new(raw, memory)
            .unwrap()
            .with_board_exclusives(true)
            .unwrap();
        cpu.map_zeroed(0x1000, 4096, 7).unwrap();
        unsafe {
            cpu.map_physical(
                0x4000,
                0x4000,
                4096,
                3,
                NonNull::new(backing.as_ptr()).unwrap(),
            )
            .unwrap();
        }
        let words: [u32; 7] = [
            0x8802_7c23, // stxr w2, w3, [x1]: no reservation, fails
            0x885f_7c20, // ldxr w0, [x1]
            0x8802_7c23, // stxr w2, w3, [x1]: succeeds
            0x35ff_ffc2, // cbnz w2, 0x1004: not taken, ends the block
            0xd503_201f, // nop
            0xd503_201f, // nop
            0xd503_201f, // nop
        ];
        for (i, word) in words.iter().enumerate() {
            cpu.write_memory(0x1000 + 4 * i as u64, &word.to_le_bytes())
                .unwrap();
        }
        cpu.write_register(Register::X(1), &0x4000u64.to_le_bytes())
            .unwrap();
        cpu.write_register(Register::X(3), &7u64.to_le_bytes())
            .unwrap();
        cpu.set_exclusive_store_yield(true).unwrap();
        cpu.run(Run {
            begin: 0x1000,
            until: None,
            instructions: Some(7),
            watchdog_us: 0,
        })
        .unwrap();
        assert_eq!(cpu.instruction_progress(), Some(4));
        assert_eq!(cpu.execution.scalar(Register::X(2)).unwrap(), 0);
        assert_eq!(cpu.execution.scalar(Register::Pc).unwrap(), 0x1010);
        let mut value = [0; 4];
        cpu.read_memory(0x4000, &mut value).unwrap();
        assert_eq!(u32::from_le_bytes(value), 7);

        cpu.set_exclusive_store_yield(false).unwrap();
        cpu.run(Run {
            begin: 0x1000,
            until: None,
            instructions: Some(7),
            watchdog_us: 0,
        })
        .unwrap();
        assert_eq!(cpu.instruction_progress(), Some(7));
        assert_eq!(cpu.execution.scalar(Register::Pc).unwrap(), 0x101c);
    }

    /// Coarse block guards call back only where a translation happens to
    /// begin, and that differs between the first pass over code and later
    /// ones. The yield is taken at an observed instruction instead, so the
    /// run ends at the same entry count on every pass.
    #[test]
    fn exclusive_store_yield_ends_an_interactive_run_at_the_same_entry_on_every_pass() {
        unsafe fn observed(_: u64, _: u32, _: *mut c_void) {}
        unsafe fn read(_: u64, _: u32, _: *mut c_void) -> u64 {
            42
        }
        unsafe fn write(_: u64, _: u32, _: u64, _: *mut c_void) {}
        let memory = Memory::default();
        let backing = Backing::aligned_zeros(4096, 4096).unwrap();
        let raw = test_support::library()
            .open(Model::ArmV8A, 1 << 20)
            .unwrap();
        let cpu = Core::new(raw, memory)
            .unwrap()
            .with_board_exclusives(true)
            .unwrap();
        cpu.map_zeroed(0x1000, 4096, 7).unwrap();
        unsafe {
            cpu.map_physical(
                0x4000,
                0x4000,
                4096,
                3,
                NonNull::new(backing.as_ptr()).unwrap(),
            )
            .unwrap();
        }
        unsafe {
            cpu.map_mmio(
                0x8000,
                0x1000,
                Mmio {
                    read,
                    write,
                    data: std::ptr::null_mut(),
                },
            )
            .unwrap();
        }
        cpu.write_register(Register::X(6), &0x8000u64.to_le_bytes())
            .unwrap();
        // The device read restarts as a block of its own the first time it
        // runs, which is one more block callback than on later passes.
        let words: [u32; 10] = [
            0x1400_0001, // b . + 4
            0x885f_7c20, // ldxr w0, [x1]
            0x8802_7c23, // stxr w2, w3, [x1]: succeeds
            0x9100_0400, // add x0, x0, #1
            0xb940_00c5, // ldr w5, [x6]: device
            0x9100_0400, // add x0, x0, #1
            0x1400_0001, // b . + 4
            0xd503_201f, // nop: observed
            0x9100_0484, // count: add x4, x4, #1
            0x17ff_ffff, // b count
        ];
        for (i, word) in words.iter().enumerate() {
            cpu.write_memory(0x1000 + 4 * i as u64, &word.to_le_bytes())
                .unwrap();
        }
        cpu.write_register(Register::Pstate, &0x3cdu64.to_le_bytes())
            .unwrap();
        cpu.write_register(Register::X(1), &0x4000u64.to_le_bytes())
            .unwrap();
        cpu.write_register(Register::X(3), &7u64.to_le_bytes())
            .unwrap();
        unsafe {
            cpu.install_hook(Hook::Instruction {
                range: HookRange::Inclusive {
                    begin: 0x101c,
                    end: 0x101c,
                },
                callback: observed,
                data: std::ptr::null_mut(),
            })
            .unwrap();
        }
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        cpu.set_exclusive_store_yield(true).unwrap();
        for pass in ["first", "second"] {
            cpu.run(Run {
                begin: 0x1000,
                until: None,
                instructions: Some(100),
                watchdog_us: 0,
            })
            .unwrap();
            assert_eq!(cpu.instruction_progress(), Some(7), "{pass} pass");
            assert_eq!(
                cpu.execution.scalar(Register::Pc).unwrap(),
                0x101c,
                "{pass} pass"
            );
        }
    }
}
