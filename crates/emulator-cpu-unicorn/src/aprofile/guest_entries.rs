//! Registers at watched function entries during a guest profile.
//!
//! The wrapper owns instruction observers, so the entry hooks go through its own
//! hook table and are removed with the profile.
use super::*;

/// Entries kept per watched address.
const SAMPLES_PER_ADDRESS: usize = 64;

struct Samples {
    cpu: *const RawCore,
    samples: RefCell<Vec<GuestEntrySample>>,
}

pub(super) struct Capture {
    hooks: Vec<HookId>,
    data: Box<Samples>,
}

unsafe fn entered(address: u64, _size: u32, data: *mut c_void) {
    let data = unsafe { &*data.cast::<Samples>() };
    let mut samples = data.samples.borrow_mut();
    if samples
        .iter()
        .filter(|sample| sample.address == address)
        .count()
        >= SAMPLES_PER_ADDRESS
    {
        return;
    }
    let cpu = unsafe { &*data.cpu };
    // Only a hook that fires with the processor at the watched address is an entry.
    let mut pc = [0u8; 8];
    if cpu.read_register(Register::Pc, &mut pc).is_err() || u64::from_le_bytes(pc) != address {
        return;
    }
    let mut registers = [0u64; 8];
    for (number, slot) in registers.iter_mut().enumerate() {
        let mut bytes = [0u8; 8];
        if cpu
            .read_register(Register::X(number as u8), &mut bytes)
            .is_ok()
        {
            *slot = u64::from_le_bytes(bytes);
        }
    }
    samples.push(GuestEntrySample { address, registers });
}

impl Core {
    pub(super) fn begin_entry_capture(&self) -> Result<(), String> {
        let e = &self.execution;
        let watch = e.guest_watch.borrow().clone();
        if watch.is_empty() || e.a32 {
            return Ok(());
        }
        let data = Box::new(Samples {
            cpu: Rc::as_ptr(&e.cpu),
            samples: RefCell::new(Vec::new()),
        });
        let pointer = (&*data as *const Samples).cast_mut().cast::<c_void>();
        let mut hooks = Vec::new();
        for address in watch {
            // The callback only reads `data`, which the capture owns until it removes the hooks.
            let installed = unsafe {
                self.install_hook(Hook::Instruction {
                    callback: entered,
                    data: pointer,
                    range: HookRange::Inclusive {
                        begin: address,
                        end: address,
                    },
                })
            };
            match installed {
                Ok(hook) => hooks.push(hook),
                Err(error) => {
                    for hook in hooks {
                        let _ = self.remove_hook(hook);
                    }
                    return Err(format!("watch entry {address:#x}: {error}"));
                }
            }
        }
        *e.guest_capture.borrow_mut() = Some(Capture { hooks, data });
        Ok(())
    }

    pub(super) fn end_entry_capture(&self) -> Result<(), String> {
        let e = &self.execution;
        let Some(capture) = e.guest_capture.borrow_mut().take() else {
            return Ok(());
        };
        for hook in capture.hooks {
            self.remove_hook(hook)?;
        }
        *e.guest_samples.borrow_mut() = capture.data.samples.take();
        Ok(())
    }
}
