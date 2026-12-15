//! Passive processor read watch (`--watch-reads`). Every processor load whose address falls in a
//! watched range is recorded as a note for the host to print: the core, the load instruction's
//! address and link register, on AArch64 the next return addresses of its frame-pointer chain,
//! the processor and physical address, the size and the guest time.
//! The value is not recorded: a read hook runs before the load reaches memory or a device, and
//! the host must not read a device register itself, because a read can change device state.
//!
//! Ranges are processor addresses, matched as each processor sees them. No execution or device
//! decision consumes the notes, and they are outside board state, keyframes and snapshots.
//!
//! The hooks read board state on the thread that runs the load, so a board with an armed read
//! watch runs no parallel interactive windows: one processor runs at a time.
use super::{Board, State, write_watch::core_tick};
use fujimod_emulator_cpu::{Access, Architecture, Cpu, Hook, HookRange, Register, arm};
use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::{Rc, Weak};

/// Notes kept between two `take_read_notes` calls (the boot host takes them after each run
/// slice, so the bound is per slice, not per run); later ones are counted as dropped.
const NOTE_LIMIT: usize = 100_000;
/// Return addresses kept from the frame-pointer chain beyond the link register. Register access
/// helpers are usually leaf functions, so the link register names the helper's caller and these
/// name the code above it.
const CALLERS: usize = 4;

/// One processor load that started inside a watched range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadNote {
    pub core: usize,
    /// The load instruction's address and link register.
    pub pc: Option<u64>,
    pub lr: Option<u64>,
    /// AArch64: the saved return addresses of the frame-pointer chain, innermost first, at most
    /// `CALLERS`; read from bus-backed memory only. Empty elsewhere.
    pub callers: Vec<u64>,
    /// The address as the processor issued it.
    pub address: u64,
    /// The physical address, when the processor's translation answers.
    pub physical: Option<u64>,
    pub size: u64,
    /// Guest time in board ticks, when the board state was available to the hook.
    pub tick: Option<u64>,
}

impl ReadNote {
    /// One log line without a prefix, with guest time in seconds at `ticks_per_second`:
    /// `core 0 pc 0x... lr 0x... callers 0x...,0x... addr 0xff90b004 phys 0xff90b004 size 4 at
    /// 1.250000 s (tick N)`.
    pub fn line(&self, ticks_per_second: u64) -> String {
        let mut line = format!("core {}", self.core);
        if let Some(pc) = self.pc {
            line += &format!(" pc {pc:#x}");
        }
        if let Some(lr) = self.lr {
            line += &format!(" lr {lr:#x}");
        }
        if !self.callers.is_empty() {
            let callers: Vec<_> = self.callers.iter().map(|a| format!("{a:#x}")).collect();
            line += &format!(" callers {}", callers.join(","));
        }
        line += &format!(" addr {:#x}", self.address);
        match self.physical {
            Some(physical) => line += &format!(" phys {physical:#x}"),
            None => line += " phys ?",
        }
        line += &format!(" size {}", self.size);
        match self.tick {
            Some(tick) => {
                let seconds = tick as f64 / ticks_per_second.max(1) as f64;
                line += &format!(" at {seconds:.6} s (tick {tick})");
            }
            None => line += " at ?",
        }
        line
    }
}

#[derive(Default)]
struct Notes {
    notes: Vec<ReadNote>,
    dropped: u64,
}

impl Notes {
    fn push(&mut self, note: ReadNote) {
        if self.notes.len() < NOTE_LIMIT {
            self.notes.push(note);
        } else {
            self.dropped = self.dropped.saturating_add(1);
        }
    }
}

/// What one installed read hook needs to describe a load.
struct Context {
    core: usize,
    cpus: Weak<Vec<Rc<dyn Cpu>>>,
    state: Weak<RefCell<State>>,
    notes: Rc<RefCell<Notes>>,
}

/// The armed read watch: its notes and the hook contexts, boxed so the hook data pointers stay
/// valid until the board removes its hooks. The hooks are in the board's hook list, like the
/// write watch's.
pub(super) struct ReadWatch {
    notes: Rc<RefCell<Notes>>,
    /// Boxed so each hook's data pointer stays valid while the vector grows.
    #[allow(clippy::vec_box)]
    _contexts: Vec<Box<Context>>,
}

/// Sorted, merged, half-open ranges from (address, length) pairs; empty or overflowing ones are
/// refused.
fn merged(ranges: &[(u64, u64)]) -> Result<Vec<(u64, u64)>, String> {
    let mut spans = ranges
        .iter()
        .map(|&(address, length)| match address.checked_add(length) {
            Some(end) if length > 0 => Ok((address, end)),
            _ => Err(format!(
                "read watch range {address:#x}:{length:#x} is empty or overflows"
            )),
        })
        .collect::<Result<Vec<_>, String>>()?;
    spans.sort_unstable();
    let mut merged: Vec<(u64, u64)> = vec![];
    for (begin, end) in spans {
        match merged.last_mut() {
            Some(last) if begin <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((begin, end)),
        }
    }
    Ok(merged)
}

/// The physical address of a load by `core` at processor address `address`.
fn physical(
    state: Option<&State>,
    cpu: &dyn Cpu,
    core: usize,
    address: u64,
    size: usize,
) -> Option<u64> {
    match state.and_then(|state| state.mprofile[core].as_ref()) {
        Some(profile) => profile.lock().physical(address, size).ok(),
        None => cpu.translate(address, Access::Read).ok(),
    }
}

/// AArch64 frame-pointer chain: the saved return address of each `{fp, lr}` frame record,
/// innermost first, read from bus-backed memory without device access.
fn callers(state: &State, cpu: &dyn Cpu) -> Vec<u64> {
    frame_chain(cpu, CALLERS, |address, bytes| {
        state.memory.read_host(address, bytes).ok()
    })
}

impl Board {
    /// Saved AArch64 return addresses from a stopped core, innermost first.
    /// Follow translated frame records in RAM only. An inaccessible or
    /// non-increasing frame pointer ends the trace without device reads.
    pub fn saved_return_addresses(&self, core: usize) -> Result<Vec<u64>, String> {
        Ok(frame_chain(self.cpu(core)?, 16, |address, bytes| {
            let physical = self
                .translated_span(core, address, 16, Access::Read)
                .ok()?
                .unwrap_or(address);
            self.inspect_physical(physical, bytes).ok()
        }))
    }
}

pub(super) fn frame_chain(
    cpu: &dyn Cpu,
    limit: usize,
    mut read: impl FnMut(u64, &mut [u8; 16]) -> Option<()>,
) -> Vec<u64> {
    let mut callers = vec![];
    if cpu.model().architecture() != Architecture::Arm64 {
        return callers;
    }
    let mut fp = super::scalar(cpu, Register::X(29)).unwrap_or(0);
    while callers.len() < limit {
        let mut frame = [0u8; 16];
        if fp == 0 || fp & 7 != 0 || fp.checked_add(15).is_none() || read(fp, &mut frame).is_none()
        {
            break;
        }
        let next = u64::from_le_bytes(frame[..8].try_into().unwrap());
        callers.push(u64::from_le_bytes(frame[8..].try_into().unwrap()));
        if next <= fp {
            break;
        }
        fp = next;
    }
    callers
}

unsafe fn watched_read(access: Access, address: u64, size: i32, _: i64, data: *mut c_void) {
    if access != Access::Read {
        return;
    }
    let context = unsafe { &*data.cast::<Context>() };
    let Some(cpus) = context.cpus.upgrade() else {
        return;
    };
    let cpu = &*cpus[context.core];
    let size = usize::try_from(size).unwrap_or(0);
    let state = context.state.upgrade();
    let borrowed = state.as_ref().and_then(|state| state.try_borrow().ok());
    let (pc, lr) = if cpu.model().architecture() == Architecture::Arm64 {
        (Register::Pc, Register::X(30))
    } else {
        (Register::Pc, Register::Arm32(arm::Register::R(14)))
    };
    let note = ReadNote {
        core: context.core,
        pc: super::scalar(cpu, pc).ok(),
        lr: super::scalar(cpu, lr).ok(),
        callers: borrowed
            .as_deref()
            .map(|state| callers(state, cpu))
            .unwrap_or_default(),
        address,
        physical: physical(borrowed.as_deref(), cpu, context.core, address, size),
        size: size as u64,
        tick: borrowed
            .as_deref()
            .map(|state| core_tick(state, cpu, context.core)),
    };
    drop(borrowed);
    context.notes.borrow_mut().push(note);
}

impl Board {
    /// Watch processor loads from `ranges` (processor address, length) on every core: each load
    /// that starts in a range is recorded for `take_read_notes`. A board arms one read watch.
    /// Loads need a processor read hook, which the hypervisor backend does not have, so a board
    /// with such a processor refuses.
    pub fn watch_reads(&mut self, ranges: &[(u64, u64)]) -> Result<(), String> {
        if ranges.is_empty() {
            return Ok(());
        }
        let ranges = merged(ranges)?;
        if self
            .cpus
            .iter()
            .any(|cpu| cpu.features().shared_physical_maps)
        {
            return Err(
                "read watches need processor read hooks, which the hypervisor engine lacks; \
                        run with --engine unicorn"
                    .into(),
            );
        }
        if self.read_watch.is_some() {
            return Err("a read watch is already armed".into());
        }
        let notes = Rc::new(RefCell::new(Notes::default()));
        let mut contexts = Vec::with_capacity(self.cpus.len());
        let mut hooks = Vec::with_capacity(self.cpus.len() * ranges.len());
        for core in 0..self.cpus.len() {
            let context = Box::new(Context {
                core,
                cpus: Rc::downgrade(&self.cpus),
                state: Rc::downgrade(&self.state),
                notes: notes.clone(),
            });
            let data = (&*context as *const Context).cast_mut().cast();
            for &(begin, end) in &ranges {
                // The context box stays at this address until Board drops its CPU hooks.
                let hook = unsafe {
                    self.cpus[core].install_hook(Hook::Memory {
                        callback: watched_read,
                        data,
                        read: true,
                        write: false,
                        range: HookRange::Inclusive {
                            begin,
                            end: end - 1,
                        },
                    })
                };
                match hook {
                    Ok(hook) => hooks.push((core, hook)),
                    Err(error) => {
                        for (core, hook) in hooks {
                            let _ = self.cpus[core].remove_hook(hook);
                        }
                        return Err(format!("CPU{core} read watch: {error}"));
                    }
                }
            }
            contexts.push(context);
        }
        self.hooks.extend(hooks);
        self.read_watch = Some(ReadWatch {
            notes,
            _contexts: contexts,
        });
        Ok(())
    }
    /// Take the watched reads recorded so far and the count of notes dropped over the bound.
    pub fn take_read_notes(&self) -> (Vec<ReadNote>, u64) {
        self.read_watch
            .as_ref()
            .map(|watch| {
                let mut notes = watch.notes.borrow_mut();
                (
                    std::mem::take(&mut notes.notes),
                    std::mem::take(&mut notes.dropped),
                )
            })
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_merge_and_refuse_empty_or_overflowing() {
        assert_eq!(
            merged(&[(0x20, 0x10), (0x10, 0x10), (0x40, 4)]).unwrap(),
            vec![(0x10, 0x30), (0x40, 0x44)]
        );
        assert!(merged(&[(0x10, 0)]).is_err());
        assert!(merged(&[(u64::MAX, 2)]).is_err());
    }

    #[test]
    fn a_note_prints_unknown_fields_as_question_marks() {
        let note = ReadNote {
            core: 4,
            pc: Some(0x2f58),
            lr: None,
            callers: vec![],
            address: 0x4000_0010,
            physical: None,
            size: 4,
            tick: None,
        };
        assert_eq!(
            note.line(1_000_000_000),
            "core 4 pc 0x2f58 addr 0x40000010 phys ? size 4 at ?"
        );
        let note = ReadNote {
            physical: Some(0xff90_b004),
            tick: Some(1_250_000_000),
            lr: Some(0x1408824),
            callers: vec![0x1408964, 0x1409ac8],
            ..note
        };
        assert_eq!(
            note.line(1_000_000_000),
            "core 4 pc 0x2f58 lr 0x1408824 callers 0x1408964,0x1409ac8 addr 0x40000010 phys 0xff90b004 size 4 at 1.250000 s (tick 1250000000)"
        );
    }
}
