//! M-profile architectural state on the board timeline. No firmware policy.
mod batches;
#[cfg(test)]
mod cache_tests;
#[cfg(test)]
mod exclusive_tests;
#[cfg(not(target_os = "emscripten"))]
pub(super) mod window;
use crate::architecture::mprofile;
use crate::architecture::mprofile::nvic::Nvic;
use fujimod_emulator_cpu::{Access, Cpu, Register, arm, exclusive};
use serde_json::{Value, json};
use std::cell::{RefCell, RefMut};
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex, MutexGuard};

/// The architectural controller moves between the board and a window worker.
/// A threaded device domain can keep a shared handle outside fixed windows.
pub(super) enum ProfileSlot {
    Local(Box<RefCell<Profile>>),
    Shared(Arc<Mutex<Profile>>),
}

impl ProfileSlot {
    pub(super) fn new(profile: Profile, local: bool) -> Self {
        if local {
            Self::Local(Box::new(RefCell::new(profile)))
        } else {
            Self::Shared(Arc::new(Mutex::new(profile)))
        }
    }

    pub(super) fn share(self) -> (Self, Self) {
        let profile = match self {
            Self::Local(profile) => Arc::new(Mutex::new(profile.into_inner())),
            Self::Shared(profile) => profile,
        };
        (Self::Shared(profile.clone()), Self::Shared(profile))
    }

    pub(super) fn lock(&self) -> ProfileGuard<'_> {
        match self {
            Self::Local(profile) => ProfileGuard::Local(profile.borrow_mut()),
            Self::Shared(profile) => {
                ProfileGuard::Shared(profile.lock().unwrap_or_else(|error| error.into_inner()))
            }
        }
    }
}

pub(super) enum ProfileGuard<'a> {
    Local(RefMut<'a, Profile>),
    Shared(MutexGuard<'a, Profile>),
}

impl Deref for ProfileGuard<'_> {
    type Target = Profile;

    fn deref(&self) -> &Profile {
        match self {
            Self::Local(profile) => profile,
            Self::Shared(profile) => profile,
        }
    }
}

impl DerefMut for ProfileGuard<'_> {
    fn deref_mut(&mut self) -> &mut Profile {
        match self {
            Self::Local(profile) => profile,
            Self::Shared(profile) => profile,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub clock_hz: u64,
    pub board_ticks_per_second: u64,
    pub vector_base: u32,
}
/// Retire event hints that need the fixed-window scheduler's event register.
pub(super) fn window_hint(
    cpu: &dyn Cpu,
    pc: u64,
    first: u16,
) -> Result<Option<fujimod_emulator_cpu::Hint>, String> {
    use fujimod_emulator_cpu::Hint;
    let hint = match first {
        0xbf20 => Hint::WaitForEvent,
        0xbf40 => Hint::SendEvent,
        _ => return Ok(None),
    };
    let cpsr = get(cpu, special(arm::Register::Cpsr))?;
    if !arm::thumb::condition_passed(cpsr) {
        return Ok(None);
    }
    set(
        cpu,
        special(arm::Register::Cpsr),
        arm::thumb::advance_it(cpsr),
    )?;
    set(cpu, Register::Pc, (pc as u32).wrapping_add(2) | 1)?;
    Ok(Some(hint))
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemoryView {
    pub address: u64,
    pub physical: u64,
    pub size: usize,
}
pub(super) struct Profile {
    config: Config,
    pub nvic: Nvic,
    pub levels: [u32; 8],
    pub needs_reset: bool,
    dwt_control: u32,
    dwt_frozen: u32,
    dwt_anchor: u64,
    domain: exclusive::Shared,
    owner: exclusive::Owner,
    views: Vec<MemoryView>,
    physical_spans: Vec<(u64, u64)>,
    alias_write: bool,
    /// Host-only: the last entry asked the engine to stop (an exclusive
    /// instruction), as distinct from only moving the PC.
    stopped: bool,
    /// Host-only: the last entry found an exception ready (pending and
    /// enabled, whatever the masks).
    ready: bool,
    /// Host-only: the exclusive-monitor answer and the reservations generation
    /// it was computed from. Reservations change only on an exclusive
    /// load/store or a conflicting write, so the walk over every peer slot is
    /// repeated only when that generation moved.
    every_store: std::cell::Cell<Option<(u64, bool)>>,
}
pub(super) enum Entry {
    Execute,
    Redirect,
    Emulated,
    Wait,
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Checkpoint {
    config: Config,
    views: Vec<MemoryView>,
    nvic: Nvic,
    levels: [u32; 8],
    needs_reset: bool,
    dwt_control: u32,
    dwt_frozen: u32,
    dwt_anchor: u64,
    alias_write: bool,
}
impl Drop for Profile {
    fn drop(&mut self) {
        self.domain
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unregister(self.owner);
    }
}
fn special(r: arm::Register) -> Register {
    Register::Arm32(r)
}
fn reg(n: u8) -> Register {
    special(arm::Register::R(n))
}
fn get(cpu: &dyn Cpu, r: Register) -> Result<u32, String> {
    super::scalar(cpu, r).and_then(|v| {
        u32::try_from(v).map_err(|_| "M-profile register width exceeds 32 bits".into())
    })
}
fn set(cpu: &dyn Cpu, r: Register, v: u32) -> Result<(), String> {
    super::set(cpu, r, v as u64)
}
impl Profile {
    pub(super) fn window_clock(
        &self,
        now: u64,
        time_scale: std::num::NonZeroU64,
    ) -> Result<fujimod_emulator_cpu::Clock, String> {
        let ticks_per_second = self
            .config
            .board_ticks_per_second
            .checked_mul(time_scale.get())
            .ok_or("M-profile window clock scale overflow")?;
        Ok(fujimod_emulator_cpu::Clock {
            now,
            phase: 0,
            ratio: fujimod_emulator_cpu::timeline::Ratio::new(
                self.config.clock_hz,
                ticks_per_second,
            )?,
        })
    }
    pub(super) fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        if saved.config != self.config
            || saved.views != self.views
            || saved.nvic.clock_hz != self.nvic.clock_hz
            || saved.nvic.enabled.len() != self.nvic.enabled.len()
            || saved.nvic.pending.len() != self.nvic.pending.len()
            || saved.nvic.priority.len() != self.nvic.priority.len()
            || saved
                .nvic
                .active
                .iter()
                .any(|id| usize::from(*id) >= saved.nvic.priority.len())
        {
            return Err("M-profile snapshot configuration/state differs".into());
        }
        Ok(())
    }
    pub(super) fn checkpoint(&self) -> Checkpoint {
        let Self {
            config,
            nvic,
            levels,
            needs_reset,
            dwt_control,
            dwt_frozen,
            dwt_anchor,
            domain: _,
            owner: _,
            views,
            physical_spans: _,
            alias_write,
            stopped: _,
            ready: _,
            every_store: _,
        } = self;
        Checkpoint {
            config: *config,
            views: views.clone(),
            nvic: nvic.clone(),
            levels: *levels,
            needs_reset: *needs_reset,
            dwt_control: *dwt_control,
            dwt_frozen: *dwt_frozen,
            dwt_anchor: *dwt_anchor,
            alias_write: *alias_write,
        }
    }
    pub(super) fn restore_checkpoint(&mut self, saved: &Checkpoint) {
        self.nvic.clone_from(&saved.nvic);
        self.levels = saved.levels;
        self.needs_reset = saved.needs_reset;
        self.dwt_control = saved.dwt_control;
        self.dwt_frozen = saved.dwt_frozen;
        self.dwt_anchor = saved.dwt_anchor;
        self.alias_write = saved.alias_write;
    }
    pub fn new(
        config: Config,
        domain: exclusive::Shared,
        views: Vec<MemoryView>,
    ) -> Result<Self, String> {
        if config.clock_hz == 0
            || config.clock_hz > 1_000_000_000
            || config.board_ticks_per_second < config.clock_hz
            || config.vector_base & 127 != 0
        {
            return Err("invalid M-profile clock/vector configuration".into());
        }
        if views.is_empty()
            || views.iter().any(|v| {
                v.size == 0
                    || v.address
                        .checked_add(v.size as u64)
                        .is_none_or(|end| end > 1u64 << 32)
                    || v.physical
                        .checked_add(v.size as u64)
                        .is_none_or(|end| end > 1u64 << 32)
            })
        {
            return Err("invalid M-profile physical RAM views".into());
        }
        for (i, a) in views.iter().enumerate() {
            if views[..i].iter().any(|b| {
                a.address < b.address + b.size as u64 && b.address < a.address + a.size as u64
            }) {
                return Err("overlapping M-profile RAM views".into());
            }
        }
        let physical_spans = views
            .iter()
            .map(|view| (view.physical, view.physical + view.size as u64))
            .collect();
        let owner = domain
            .lock()
            .map_err(|_| "exclusive monitors poisoned")?
            .register(64)?;
        Ok(Self {
            config,
            nvic: Nvic::new(config.clock_hz),
            levels: [0; 8],
            needs_reset: true,
            dwt_control: 0,
            dwt_frozen: 0,
            dwt_anchor: 0,
            domain,
            owner,
            views,
            physical_spans,
            alias_write: false,
            stopped: false,
            ready: false,
            every_store: std::cell::Cell::new(None),
        })
    }
    fn ns(&self, now: u64) -> Result<u64, String> {
        u64::try_from(now as u128 * 1_000_000_000 / self.config.board_ticks_per_second as u128)
            .map_err(|_| "M-profile virtual time exceeds nanosecond range".into())
    }
    fn cycles(&self, now: u64) -> u64 {
        (now as u128 * self.config.clock_hz as u128 / self.config.board_ticks_per_second as u128)
            as u64
    }
    fn traced(&self) -> bool {
        self.dwt_control & 1 != 0
            && self.nvic.regs.get(&0xdfc).copied().unwrap_or(0) & (1 << 24) != 0
    }
    fn counter(&self, now: u64) -> u32 {
        if self.traced() {
            self.dwt_frozen
                .wrapping_add(self.cycles(now).wrapping_sub(self.dwt_anchor) as u32)
        } else {
            self.dwt_frozen
        }
    }
    pub(super) fn physical(&self, address: u64, size: usize) -> Result<u64, String> {
        let end = address
            .checked_add(size as u64)
            .ok_or("M-profile RAM range overflow")?;
        self.views
            .iter()
            .find_map(|v| {
                (address >= v.address && end <= v.address + v.size as u64)
                    .then(|| v.physical + address - v.address)
            })
            .ok_or_else(|| "M-profile exclusive/write is outside checked RAM views".into())
    }
    pub(super) fn clear_exclusive(&self) -> Result<(), String> {
        self.domain
            .lock()
            .map_err(|_| "exclusive monitors poisoned")?
            .clear(self.owner);
        Ok(())
    }
    pub(super) fn writes_an_alias(&self, address: u64, size: usize) -> bool {
        let Ok(physical) = self.physical(address, size) else {
            return false;
        };
        self.views.iter().any(|v| {
            physical >= v.physical
                && physical + size as u64 <= v.physical + v.size as u64
                && v.address + physical - v.physical != address
        })
    }
    /// Whether any byte of a physical range is RAM this processor maps.
    pub(super) fn maps_physical(&self, physical: u64, size: usize) -> bool {
        let end = physical.saturating_add(size as u64);
        self.views
            .iter()
            .any(|v| physical < v.physical.saturating_add(v.size as u64) && v.physical < end)
    }
    pub(super) fn take_alias_write(&mut self) -> bool {
        std::mem::take(&mut self.alias_write)
    }
    /// Whether two of this processor's views show the same physical RAM. Its
    /// stores through one view must then be seen for the other.
    pub(super) fn aliased(&self) -> bool {
        self.views.iter().enumerate().any(|(i, a)| {
            self.views[..i].iter().any(|b| {
                a.physical < b.physical + b.size as u64 && b.physical < a.physical + a.size as u64
            })
        })
    }
    /// Whether this processor's store hook must see every store for the
    /// exclusive monitors: another owner holds a reservation overlapping this
    /// processor's mapped physical RAM, or this processor holds a live
    /// reservation of its own (which clears on STREX, CLREX, or exception
    /// entry/return).
    pub(super) fn monitors_need_every_store(&self) -> Result<bool, String> {
        let monitors = self
            .domain
            .lock()
            .map_err(|_| "exclusive monitors poisoned")?;
        let generation = monitors.reservations();
        if let Some((cached_generation, answer)) = self.every_store.get()
            && cached_generation == generation
        {
            return Ok(answer);
        }
        let answer = monitors.reservation(self.owner).is_some()
            || monitors.active_except_overlapping(self.owner, &self.physical_spans);
        drop(monitors);
        self.every_store.set(Some((generation, answer)));
        Ok(answer)
    }
    /// Whether the last entry found an exception ready.
    pub(super) fn ready(&self) -> bool {
        self.ready
    }
    /// Whether the processor is in Thread Mode (no active exception handler).
    /// EXC_RETURN is only legal in Handler Mode, so Thread Mode may run
    /// `POP {..., pc}` and `BX LR` inline.
    pub(super) fn in_thread_mode(&self) -> bool {
        self.nvic.active.is_empty()
    }
    /// Whether the last emulated entry stopped the engine itself.
    pub(super) fn take_stopped(&mut self) -> bool {
        std::mem::take(&mut self.stopped)
    }
    fn enter(&mut self, cpu: &dyn Cpu, exception: u16, pc: u32) -> Result<(), String> {
        mprofile::enter(cpu, &mut self.nvic, exception, pc)?;
        self.clear_exclusive()?;
        let stack = if get(cpu, reg(14))? & 4 != 0 {
            arm::Register::Psp
        } else {
            arm::Register::Msp
        };
        let stack = get(cpu, special(stack))? as u64;
        self.alias_write |= self.writes_an_alias(stack, 32);
        let address = self.physical(stack, 32)?;
        self.domain
            .lock()
            .map_err(|_| "exclusive monitors poisoned")?
            .written(Some((address, 32)))
    }
    pub(super) fn exception_return(&mut self, cpu: &dyn Cpu, target: u32) -> Result<(), String> {
        mprofile::exception_return(cpu, &mut self.nvic, target)?;
        self.clear_exclusive()
    }
    pub(super) fn usage_fault(
        &mut self,
        cpu: &dyn Cpu,
        status: u32,
        pc: u32,
    ) -> Result<(), String> {
        *self.nvic.regs.entry(0xd28).or_default() |= status;
        let shcsr = self.nvic.regs.get(&0xd24).copied().unwrap_or(0);
        let priority = self.nvic.priority[6];
        let active = self.nvic.active.last().copied();
        let masked = get(cpu, special(arm::Register::Primask))? != 0;
        let basepri = get(cpu, special(arm::Register::Basepri))?;
        let faultmask = get(cpu, special(arm::Register::Faultmask))? != 0;
        if shcsr & (1 << 18) != 0
            && !masked
            && !faultmask
            && (basepri == 0 || u32::from(priority) < basepri)
            && active.is_none_or(|e| e > 3 && priority < self.nvic.priority[usize::from(e)])
        {
            self.enter(cpu, 6, pc)
        } else {
            *self.nvic.regs.entry(0xd2c).or_default() |= 1 << 30;
            if faultmask || matches!(active, Some(2 | 3)) {
                return Err(format!(
                    "M-profile fault lockup at {pc:#010x} (CFSR {status:#010x})"
                ));
            }
            self.enter(cpu, 3, pc)
        }
    }
    fn exclusive(
        &mut self,
        cpu: &dyn Cpu,
        pc: u64,
        instruction: arm::thumb::exclusive::Instruction,
    ) -> Result<(), String> {
        use arm::thumb::exclusive::Instruction;
        match instruction {
            Instruction::Clear => self.clear_exclusive()?,
            Instruction::Transfer {
                load,
                base,
                data,
                status,
                bytes,
                offset,
            } => {
                let address = get(cpu, reg(base))?.wrapping_add(offset as u32) as u64;
                let size = bytes as usize;
                if !address.is_multiple_of(size as u64) {
                    return Err("unaligned M-profile exclusive".into());
                }
                let physical = self.physical(address, size)?;
                let mut value = [0; 4];
                // This checks permissions and refuses MMIO without driving a device.
                cpu.read_virtual(
                    address,
                    if load { Access::Read } else { Access::Write },
                    &mut value[..size],
                )
                .map_err(|e| {
                    format!("M-profile exclusive at {pc:#x}, address {address:#x}: {e}")
                })?;
                let mut domain = self
                    .domain
                    .lock()
                    .map_err(|_| "exclusive monitors poisoned")?;
                if load {
                    domain.load(self.owner, physical, size);
                    set(cpu, reg(data), u32::from_le_bytes(value))?;
                } else {
                    let success = domain.store(self.owner, physical, size);
                    if success {
                        cpu.write_memory(address, &get(cpu, reg(data))?.to_le_bytes()[..size])?;
                        self.alias_write |= self.writes_an_alias(address, size);
                        domain.written(Some((physical, size)))?;
                    }
                    set(cpu, reg(status), u32::from(!success))?;
                }
            }
        }
        let cpsr = get(cpu, special(arm::Register::Cpsr))?;
        set(
            cpu,
            special(arm::Register::Cpsr),
            arm::thumb::advance_it(cpsr),
        )?;
        set(cpu, Register::Pc, (pc as u32).wrapping_add(4) | 1)?;
        self.stopped = true;
        cpu.stop()?;
        Ok(())
    }
    pub fn reset(&mut self, cpu: &dyn Cpu) -> Result<(), String> {
        self.alias_write = false;
        let mut vectors = [0; 8];
        cpu.read_memory(self.config.vector_base as u64, &mut vectors)?;
        let sp = u32::from_le_bytes(vectors[..4].try_into().unwrap());
        let pc = u32::from_le_bytes(vectors[4..].try_into().unwrap());
        if sp & 3 != 0 || pc & 1 == 0 {
            return Err("M-profile reset vectors require aligned SP and Thumb entry".into());
        }
        self.nvic = Nvic::new(self.config.clock_hz);
        self.nvic.vtor = self.config.vector_base;
        self.dwt_control = 0;
        self.dwt_frozen = 0;
        self.dwt_anchor = 0;
        for r in [
            arm::Register::Control,
            arm::Register::Primask,
            arm::Register::Basepri,
            arm::Register::Faultmask,
            arm::Register::Psp,
        ] {
            set(cpu, special(r), 0)?;
        }
        set(cpu, special(arm::Register::Cpsr), 0x20)?;
        set(cpu, special(arm::Register::Xpsr), 1 << 24)?;
        set(cpu, special(arm::Register::Msp), sp)?;
        set(cpu, Register::Sp, sp)?;
        set(cpu, reg(14), u32::MAX)?;
        set(cpu, Register::Pc, pc)?;
        self.clear_exclusive()?;
        self.needs_reset = false;
        Ok(())
    }
    pub fn next_deadline(&self) -> Result<Option<u64>, String> {
        if self.needs_reset || self.nvic.control & 1 == 0 {
            return Ok(None);
        }
        let at = (self.nvic.deadline as u128 * self.config.board_ticks_per_second as u128)
            .div_ceil(1_000_000_000);
        Ok(Some(u64::try_from(at).map_err(
            |_| "M-profile deadline exceeds board timeline",
        )?))
    }
    pub fn tick(&mut self, now: u64) -> Result<(), String> {
        self.nvic.tick(self.ns(now)?);
        Ok(())
    }
    pub fn level(&mut self, line: u32, high: bool) -> Result<(), String> {
        if line >= 256 {
            return Err("NVIC input exceeds supported external lines".into());
        }
        let mask = 1 << (line % 32);
        if high {
            self.levels[line as usize / 32] |= mask;
        } else {
            self.levels[line as usize / 32] &= !mask;
        }
        Ok(())
    }
    pub fn pulse(&mut self, line: u32) -> Result<(), String> {
        if line >= 256 {
            return Err("NVIC pulse exceeds supported external lines".into());
        }
        if !self.needs_reset {
            self.nvic.pend(line as u16);
        }
        Ok(())
    }
    pub fn pending(&mut self) -> bool {
        for (bank, levels) in self.levels.into_iter().enumerate() {
            let mut bits = levels;
            while bits != 0 {
                let irq = (bank * 32 + bits.trailing_zeros() as usize) as u16;
                if !self.nvic.active.contains(&(irq + 16)) {
                    self.nvic.pend(irq);
                }
                bits &= bits - 1;
            }
        }
        self.nvic.wake_pending()
    }
    /// `fetched` is the instruction's first halfword when the owner already
    /// read it from the processor's memory. `idle` is the owner's knowledge
    /// that no exception is ready and nothing changed the controller since:
    /// the pending scan would find the same.
    pub fn before(
        &mut self,
        cpu: &dyn Cpu,
        pc: u64,
        fetched: Option<u16>,
        idle: bool,
    ) -> Result<Entry, String> {
        if self.take_pending(cpu, pc, idle)? {
            return Ok(Entry::Redirect);
        }
        let mut bytes = [0; 2];
        let word = match fetched {
            Some(word) => {
                // Debug builds check the owner's host read against the engine.
                #[cfg(debug_assertions)]
                {
                    cpu.read_memory(pc, &mut bytes)?;
                    debug_assert_eq!(word, u16::from_le_bytes(bytes));
                }
                word
            }
            None => {
                cpu.read_memory(pc, &mut bytes)?;
                u16::from_le_bytes(bytes)
            }
        };
        self.before_instruction(cpu, pc, word)
    }

    pub(super) fn take_pending(
        &mut self,
        cpu: &dyn Cpu,
        pc: u64,
        idle: bool,
    ) -> Result<bool, String> {
        self.ready = !idle && self.pending();
        // Without a ready exception the mask registers cannot select one.
        if self.ready
            && let Some(exception) = self.nvic.next(
                get(cpu, special(arm::Register::Primask))?,
                get(cpu, special(arm::Register::Basepri))?,
                get(cpu, special(arm::Register::Faultmask))?,
            )
        {
            self.enter(
                cpu,
                exception,
                u32::try_from(pc).map_err(|_| "M-profile PC width")?,
            )?;
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn before_instruction(
        &mut self,
        cpu: &dyn Cpu,
        pc: u64,
        word: u16,
    ) -> Result<Entry, String> {
        // Only the encodings handled below need the condition state; every
        // other instruction executes natively whether or not it passes.
        if !super::mprofile_blocks::observed(word) {
            return Ok(Entry::Execute);
        }
        let cpsr = get(cpu, special(arm::Register::Cpsr))?;
        if !arm::thumb::condition_passed(cpsr) {
            return Ok(Entry::Execute);
        }
        let mut handled = true;
        if word == 0xbf30 {
            set(
                cpu,
                special(arm::Register::Cpsr),
                arm::thumb::advance_it(cpsr),
            )?;
            set(cpu, Register::Pc, (pc as u32).wrapping_add(2) | 1)?;
            cpu.stop()?;
            return Ok(Entry::Wait);
        } else if word == 0xbf20 {
            return Err("M-profile WFE event-register emulation is not installed".into());
        } else if word & 0xff00 == 0xdf00 {
            set(
                cpu,
                special(arm::Register::Cpsr),
                arm::thumb::advance_it(cpsr),
            )?;
            self.enter(cpu, 11, (pc as u32).wrapping_add(2))?;
        } else if word == 0xf3ef && !cpu.features().architectural_exits {
            let mut bytes = [0; 2];
            cpu.read_memory(pc + 2, &mut bytes)?;
            let suffix = u16::from_le_bytes(bytes);
            if matches!(suffix & 255, 1 | 3 | 5 | 7) {
                let rt = ((suffix >> 8) & 15) as u8;
                if rt == 15 {
                    return Err("unpredictable M-profile MRS destination".into());
                }
                let mask = if suffix & 4 == 0 { 0xf80f0000 } else { 0 };
                set(
                    cpu,
                    reg(rt),
                    mprofile::exception_status(cpu, &self.nvic)? & (mask | 511),
                )?;
                set(
                    cpu,
                    special(arm::Register::Cpsr),
                    arm::thumb::advance_it(cpsr),
                )?;
                set(cpu, Register::Pc, (pc as u32).wrapping_add(4) | 1)?;
            } else {
                handled = false;
            }
        } else if word & 0xff87 == 0x4700 && !cpu.features().architectural_exits {
            let target = get(cpu, reg(((word >> 3) & 15) as u8))?;
            if target >= 0xffffffe0 {
                self.exception_return(cpu, target)?;
            } else {
                handled = false;
            }
        } else if matches!(word & 0xfff0, 0xe850 | 0xe840 | 0xe8d0 | 0xe8c0) || word == 0xf3bf {
            let mut bytes = [0; 2];
            cpu.read_virtual(pc + 2, Access::Fetch, &mut bytes)?;
            let suffix = u16::from_le_bytes(bytes);
            if let Some(instruction) = arm::thumb::exclusive::decode(word, suffix)? {
                self.exclusive(cpu, pc, instruction)?;
            } else {
                handled = false;
            }
        } else {
            handled = false;
        }
        Ok(if handled {
            Entry::Emulated
        } else {
            Entry::Execute
        })
    }
    /// Serve a System Control Space access (`offset` from `0xe000e000`) that
    /// needs neither the processor's registers nor an exact guest time, so
    /// translated code can make it in place. A batch ends before the next
    /// SysTick deadline, so the controller's tick finds at any instruction
    /// of it what it finds at `now`, the batch's start. None declines:
    /// SysTick, the registers with processor or system effects, and a write
    /// after which an exception can preempt now, which the ordinary access
    /// then makes again; every write accepted here is idempotent. The flag
    /// is whether an exception is pending afterwards, masked for now.
    pub fn access_in_place(
        &mut self,
        cpu: &dyn Cpu,
        offset: u64,
        size: u8,
        value: Option<u64>,
        now: u64,
    ) -> Option<(u64, bool)> {
        if offset >= 0x1000
            || (0x10..0x20).contains(&offset)
            || matches!(offset, 0xd0c | 0xd88 | 0xdfc)
        {
            return None;
        }
        let ns = self.ns(now).ok()?;
        let Some(v) = value else {
            return Some((self.nvic.read(offset, u32::from(size), ns).ok()?, false));
        };
        self.nvic.write(offset, u32::from(size), v, ns).ok()?;
        if !self.pending() {
            return Some((0, false));
        }
        (!self.exception_ready(cpu).ok()?).then_some((0, true))
    }
    /// Whether a pending exception preempts before the next instruction.
    pub fn exception_ready(&mut self, cpu: &dyn Cpu) -> Result<bool, String> {
        Ok(self.pending()
            && self
                .nvic
                .next(
                    get(cpu, special(arm::Register::Primask))?,
                    get(cpu, special(arm::Register::Basepri))?,
                    get(cpu, special(arm::Register::Faultmask))?,
                )
                .is_some())
    }
    pub fn access(
        &mut self,
        cpu: &dyn Cpu,
        address: u64,
        size: u8,
        value: Option<u64>,
        now: u64,
    ) -> Result<u64, String> {
        let ns = self.ns(now)?;
        if (0xe000e000..0xe000f000).contains(&address) {
            let offset = address - 0xe000e000;
            if let Some(v) = value {
                let counter = self.counter(now);
                if offset == 0xd88 {
                    if size != 4 || v & !0x00f00000 != 0 {
                        return Err("unsupported M-profile coprocessor access control".into());
                    }
                    set(cpu, special(arm::Register::Cpacr), v as u32)?;
                }
                self.nvic.write(offset, size as u32, v, ns)?;
                if offset == 0xdfc {
                    self.dwt_frozen = counter;
                    self.dwt_anchor = self.cycles(now);
                }
                return Ok(0);
            }
            return self.nvic.read(offset, size as u32, ns);
        }
        if size == 4 && matches!(address, 0xe0001000 | 0xe0001004) {
            if let Some(v) = value {
                let counter = self.counter(now);
                if address == 0xe0001000 {
                    if v & 0x0ffffffe != 0 {
                        return Err("unsupported DWT counters/trace controls".into());
                    }
                    self.dwt_control = v as u32 & 1;
                    self.dwt_frozen = counter;
                } else {
                    self.dwt_frozen = v as u32;
                }
                self.dwt_anchor = self.cycles(now);
            }
            return Ok(if address == 0xe0001000 {
                self.dwt_control
            } else {
                self.counter(now)
            } as u64);
        }
        Err(format!(
            "unmodeled M-profile system access {address:#x}/{size}"
        ))
    }
    pub fn state(&self, now: u64) -> Value {
        let reservation = self
            .domain
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .reservation(self.owner)
            .map(|r| json!({"address":r.address,"bytes":r.size}));
        json!({"exclusive":reservation,"nvic":self.nvic,"irq_levels":self.levels,"needs_reset":self.needs_reset,"clock_hz":self.config.clock_hz,"board_ticks_per_second":self.config.board_ticks_per_second,"dwt_control":self.dwt_control,"dwt_counter":self.counter(now)})
    }
}

#[cfg(test)]
pub(super) fn test_backends() -> impl Iterator<Item = fujimod_catalog_configuration::RunCpuBackend>
{
    use fujimod_catalog_configuration::RunCpuBackend::*;
    [
        Unicorn,
        #[cfg(all(
            feature = "dynarmic",
            any(target_arch = "aarch64", target_arch = "x86_64"),
            any(target_os = "linux", target_os = "macos")
        ))]
        Dynarmic,
    ]
    .into_iter()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dwt_cycle_counter_is_guest_clocked_gated_and_observational() {
        for backend in test_backends() {
            let board = exclusive_tests::board(backend, &[0xbf30], &[0xbf30]);
            check_dwt_cycle_counter(board.cpu(0).unwrap());
        }
    }

    fn check_dwt_cycle_counter(cpu: &dyn Cpu) {
        let mut p = Profile::new(
            Config {
                clock_hz: 100_000_000,
                board_ticks_per_second: 1_000_000_000,
                vector_base: 0,
            },
            Default::default(),
            vec![MemoryView {
                address: 0,
                physical: 0,
                size: 0x4000,
            }],
        )
        .unwrap();
        p.access(cpu, 0xe0001000, 4, Some(1), 0).unwrap();
        assert_eq!(p.access(cpu, 0xe0001004, 4, None, 100).unwrap(), 0);
        p.access(cpu, 0xe000edfc, 4, Some(1 << 24), 100).unwrap();
        let saved = p.state(150);
        assert_eq!(saved["dwt_counter"], 5);
        assert_eq!(saved, p.state(150));
        p.access(cpu, 0xe0001004, 4, Some(100), 150).unwrap();
        assert_eq!(p.access(cpu, 0xe0001004, 4, None, 200).unwrap(), 105);
        p.access(cpu, 0xe000edfc, 4, Some(0), 200).unwrap();
        assert_eq!(p.access(cpu, 0xe0001004, 4, None, 1000).unwrap(), 105);
        p.access(cpu, 0xe000edfc, 4, Some(1 << 24), 1000).unwrap();
        assert_eq!(p.access(cpu, 0xe0001004, 4, None, 1050).unwrap(), 110);
        p.access(cpu, 0xe0001000, 4, Some(0), 1050).unwrap();
        assert_eq!(p.access(cpu, 0xe0001004, 4, None, 10000).unwrap(), 110);
    }

    #[test]
    fn monitors_need_every_store_tracks_own_and_overlapping_external_reservations() {
        let domain: exclusive::Shared = Default::default();
        let peer = domain.lock().unwrap().register(64).unwrap();
        let profile = Profile::new(
            Config {
                clock_hz: 100_000_000,
                board_ticks_per_second: 1_000_000_000,
                vector_base: 0,
            },
            domain.clone(),
            vec![MemoryView {
                address: 0x10000,
                physical: 0x10000,
                size: 0x4000,
            }],
        )
        .unwrap();

        assert!(!profile.monitors_need_every_store().unwrap());

        // External reservation outside M4's physical RAM does not force all-stores.
        domain.lock().unwrap().load(peer, 0x20000, 4);
        assert!(!profile.monitors_need_every_store().unwrap());

        // External reservation inside M4's physical RAM forces all-stores.
        domain.lock().unwrap().load(peer, 0x12000, 4);
        assert!(profile.monitors_need_every_store().unwrap());
        domain.lock().unwrap().clear(peer);
        assert!(!profile.monitors_need_every_store().unwrap());

        // Own reservation forces all-stores only while active.
        domain.lock().unwrap().load(profile.owner, 0x11000, 4);
        assert!(profile.monitors_need_every_store().unwrap());
        profile.clear_exclusive().unwrap();
        assert!(!profile.monitors_need_every_store().unwrap());
    }
}
