//! The M-profile controller and its processor run on the same host thread.
use super::{Entry, Profile, ProfileSlot, window_hint};
use fujimod_emulator_cpu::{
    Cpu, ExecutionError, Exit, Hint, LocalMProfile, MProfileAction, MProfileObservation, Register,
    Run, arm::thumb,
};
use std::{
    cell::RefCell,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
};

struct Active {
    profile: ProfileSlot,
    hint: Option<Hint>,
}

thread_local! {
    static ACTIVE: RefCell<Option<Active>> = const { RefCell::new(None) };
}

#[derive(Default)]
pub(in crate::board) struct Inputs {
    pending: AtomicBool,
    /// The upper word marks which levels changed. The lower word carries
    /// their latest values until the processor observes them.
    levels: [AtomicU64; 8],
    pulses: [AtomicU32; 8],
}

impl Inputs {
    pub(in crate::board) fn publish(&self, line: u32, level: Option<bool>) -> Result<(), String> {
        let bank = (line / 32) as usize;
        let mask = 1u32 << (line % 32);
        let levels = self
            .levels
            .get(bank)
            .ok_or("NVIC input exceeds supported external lines")?;
        if let Some(high) = level {
            let high = if high { u64::from(mask) } else { 0 };
            #[allow(deprecated)] // Use the operation available on the workspace MSRV.
            let _ = levels.fetch_update(Ordering::Release, Ordering::Relaxed, |current| {
                Some((current & !u64::from(mask)) | high | (u64::from(mask) << 32))
            });
        } else {
            self.pulses[bank].fetch_or(mask, Ordering::Release);
        }
        self.pending.store(true, Ordering::Release);
        Ok(())
    }

    pub(in crate::board) fn apply(&self, profile: &mut Profile) {
        if !self.pending.swap(false, Ordering::AcqRel) {
            return;
        }
        for bank in 0..self.levels.len() {
            let update = self.levels[bank].swap(0, Ordering::AcqRel);
            let mask = (update >> 32) as u32;
            profile.levels[bank] = (profile.levels[bank] & !mask) | (update as u32 & mask);
            let mut pulses = self.pulses[bank].swap(0, Ordering::AcqRel);
            while pulses != 0 {
                let line = (bank * 32) as u32 + pulses.trailing_zeros();
                profile.pulse(line).expect("validated interrupt line");
                pulses &= pulses - 1;
            }
        }
    }
}

pub(in crate::board) struct WindowProfile {
    profile: Mutex<Option<ProfileSlot>>,
    inputs: Arc<Inputs>,
    sole_processor: bool,
}

impl WindowProfile {
    pub(in crate::board) fn new(inputs: Arc<Inputs>, sole_processor: bool) -> Self {
        Self {
            profile: Mutex::new(None),
            inputs,
            sole_processor,
        }
    }

    pub(in crate::board) fn lend(&self, profile: ProfileSlot) {
        assert!(self.profile.lock().unwrap().replace(profile).is_none());
    }

    pub(in crate::board) fn recover(&self) -> Option<ProfileSlot> {
        self.profile.lock().unwrap().take()
    }
}

impl LocalMProfile for WindowProfile {
    fn run(
        &self,
        cpu: &dyn Cpu,
        mut request: Run,
        paused: &dyn Fn() -> bool,
    ) -> Result<Exit, ExecutionError> {
        if paused() {
            return Ok(Exit::Stopped);
        }
        let profile = self
            .recover()
            .ok_or("missing windowed M-profile controller")?;
        let entry = (|| -> Result<(), String> {
            let mut profile = profile.lock();
            self.inputs.apply(&mut profile);
            if profile.take_pending(cpu, request.begin & !1, false)? {
                request.begin = u64::from(super::get(cpu, Register::Pc)?) | 1;
            }
            Ok(())
        })();
        if let Err(error) = entry {
            self.lend(profile);
            return Err(error.into());
        }
        cpu.set_window_sole_processor(self.sole_processor);
        let result = ACTIVE.with(|active| {
            assert!(
                active
                    .replace(Some(Active {
                        profile,
                        hint: None
                    }))
                    .is_none()
            );
            let mut observe = |observation| {
                if paused() {
                    return Ok(MProfileAction::Stop);
                }
                let mut active = active.borrow_mut();
                let active = active.as_mut().unwrap();
                let mut profile = active.profile.lock();
                self.inputs.apply(&mut profile);
                let pc = u64::from(match observation {
                    MProfileObservation::Instruction { pc, .. }
                    | MProfileObservation::Recheck { pc } => pc,
                });
                if profile.take_pending(cpu, pc, false)? {
                    return Ok(
                        if matches!(observation, MProfileObservation::Recheck { .. }) {
                            MProfileAction::Execute
                        } else {
                            MProfileAction::Stop
                        },
                    );
                }
                let MProfileObservation::Instruction { first, .. } = observation else {
                    return Ok(MProfileAction::Execute);
                };
                if let Some(hint) = window_hint(cpu, pc, first)? {
                    active.hint = Some(hint);
                    return Ok(MProfileAction::Emulated);
                }
                match profile.before_instruction(cpu, pc, first)? {
                    Entry::Execute => Ok(MProfileAction::Execute),
                    entry => {
                        if matches!(entry, Entry::Wait) {
                            active.hint = Some(Hint::WaitForInterrupt);
                        }
                        Ok(MProfileAction::Emulated)
                    }
                }
            };
            let mut observe_exit = |exit| {
                let mut active = active.borrow_mut();
                let mut profile = active.as_mut().unwrap().profile.lock();
                match exit {
                    Exit::MProfileExceptionReturn(target) => {
                        profile.exception_return(cpu, target)?
                    }
                    Exit::Trap(trap) if matches!(trap.syndrome, thumb::INVSTATE | thumb::NOCP) => {
                        profile.usage_fault(
                            cpu,
                            trap.syndrome as u32,
                            trap.virtual_address as u32,
                        )?;
                    }
                    other => return Ok(Some(other)),
                }
                Ok(None)
            };
            let result =
                cpu.run_mprofile_batch_with_exits(request, &mut observe, &mut observe_exit);
            let Active { profile, hint } = active.take().unwrap();
            self.lend(profile);
            result.map(|exit| match (exit, hint) {
                (Exit::Stopped, Some(hint)) => Exit::Hint(hint),
                (exit, _) => exit,
            })
        });
        cpu.set_window_sole_processor(false);
        result
    }
}

pub(in crate::board) const BASE: u64 = 0xe000_0000;
pub(in crate::board) const END: u64 = 0xe010_0000;

pub(in crate::board) fn access(
    cpu: &dyn Cpu,
    tick: u64,
    address: u64,
    size: u32,
    value: Option<u64>,
) -> Option<Result<u64, String>> {
    if !(BASE..END).contains(&address) {
        return None;
    }
    ACTIVE.with(|active| {
        let mut active = active.borrow_mut();
        let active = active.as_mut()?;
        Some(
            u8::try_from(size)
                .map_err(|_| "invalid M-profile MMIO width".to_owned())
                .and_then(|size| {
                    let mut profile = active.profile.lock();
                    let word = profile.access(cpu, address, size, value, tick)?;
                    if value.is_some() && profile.exception_ready(cpu)? {
                        cpu.recheck_mprofile_interrupts_after_access()?;
                    }
                    Ok(word)
                }),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::mprofile::{Config, MemoryView};

    #[test]
    fn irq_mailbox_latches_pulses_and_preserves_unrelated_levels() {
        let mut profile = Profile::new(
            Config {
                clock_hz: 100_000_000,
                board_ticks_per_second: 1_000_000_000,
                vector_base: 0,
            },
            Default::default(),
            vec![MemoryView {
                address: 0,
                physical: 0,
                size: 4096,
            }],
        )
        .unwrap();
        profile.needs_reset = false;
        profile.level(62, true).unwrap();
        profile.level(64, true).unwrap();
        let inputs = Inputs::default();
        std::thread::scope(|scope| {
            scope.spawn(|| inputs.publish(62, Some(false)).unwrap());
            scope.spawn(|| inputs.publish(63, Some(true)).unwrap());
            scope.spawn(|| inputs.publish(68, None).unwrap());
        });
        inputs.apply(&mut profile);
        assert_eq!(profile.levels[1], 1 << 31);
        assert_eq!(profile.levels[2], 1);
        assert_eq!(profile.nvic.pending[2] & (1 << 4), 1 << 4);
    }
}
