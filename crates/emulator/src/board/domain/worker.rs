//! A device domain as the thread that runs its processor services it.
//!
//! The owner keeps this module's requests and replies; the processor thread
//! keeps the domain, its clock and its devices. Hot paths stay on the
//! processor thread. Operations that need the board's own device API hand the
//! device list back to the owner for the duration of one call.
use super::{Domain, PendingEffect, Proxy, Side};
use crate::board::memory::{BusMapping, Memory};
use crate::board::mprofile::{Entry, SharedProfile};
use fujimod_emulator_cpu::domain::{
    DomainAccess, DomainReport, DomainService, DomainWake, DomainWindow,
};
use fujimod_emulator_cpu::{
    Clock, Cpu, Exit, FastMmioRead, Hint, MProfileAction, MProfileObservation, Register, arm::thumb,
};
use fujimod_emulator_devices::Host;
use serde_json::Value;
use std::any::Any;
use std::sync::Arc;

/// The owner's requests to a domain that runs on its processor's thread.
pub(super) enum Request {
    Access {
        at: Clock,
        core: usize,
        pc: u64,
        address: u64,
        size: u8,
        value: Option<u64>,
        published: bool,
    },
    FireDue {
        at: Clock,
    },
    WakeInbound {
        at: Clock,
        source: usize,
    },
    /// Hand the device list to the owner for one board-side operation.
    Detach,
    /// Take the device list back after that operation.
    Attach(Box<dyn Any + Send>),
}

/// What the domain's thread answers with.
pub(super) enum Reply {
    Unit,
    Access(u64, bool),
    Domain(Box<dyn Any + Send>),
}

/// A notice the owner posts without reading a reply.
pub(super) enum Notice {
    QuietReads { address: u64, size: u8, count: u64 },
}

/// Board RAM as the domain thread reaches it.
///
/// The regions are shared allocations, so the view stays valid for as long as
/// the thread holds it. Writes are reported to the owner at its next
/// synchronization, which applies page and code notifications there.
pub(crate) struct SharedRam {
    regions: Vec<(u64, Arc<fujimod_emulator_cpu::memory::Backing>)>,
    mappings: Vec<BusMapping>,
    written: Vec<(u64, usize)>,
    code: fujimod_emulator_cpu::code::CodeTracker,
    code_changed: bool,
    exclusive: fujimod_emulator_cpu::exclusive::Shared,
}
impl SharedRam {
    pub(crate) fn view(
        memory: &Memory,
        exclusive: fujimod_emulator_cpu::exclusive::Shared,
    ) -> Self {
        Self {
            regions: memory.regions().to_vec(),
            mappings: memory.bus_mappings(),
            written: Vec::new(),
            code: memory.code_tracker.clone(),
            code_changed: false,
            exclusive,
        }
    }

    fn chunks(
        &self,
        address: u64,
        bytes: usize,
        permission: u32,
    ) -> Result<Vec<(u64, *mut u8, usize)>, String> {
        let mut chunks = Vec::new();
        let mut cursor = address;
        let end = address
            .checked_add(bytes as u64)
            .ok_or("DMA range overflow")?;
        while cursor < end {
            let (physical, pointer, len) = self.chunk(cursor, permission)?;
            let len = len.min((end - cursor) as usize);
            chunks.push((physical, pointer, len));
            cursor += len as u64;
        }
        Ok(chunks)
    }

    fn chunk(&self, address: u64, permission: u32) -> Result<(u64, *mut u8, usize), String> {
        let map = self
            .mappings
            .iter()
            .find(|map| map.address <= address && address < map.address + map.size as u64)
            .ok_or_else(|| format!("no physical bus memory at {address:#x}"))?;
        if map.permissions & permission != permission {
            return Err(format!(
                "physical bus memory denies DMA access at {address:#x}"
            ));
        }
        let physical = map.physical + (address - map.address);
        let (base, backing) = self
            .regions
            .iter()
            .find(|(base, backing)| *base <= physical && physical < *base + backing.len() as u64)
            .ok_or("physical bus mapping has no backing")?;
        let len =
            (map.address + map.size as u64 - address).min(*base + backing.len() as u64 - physical);
        let pointer = unsafe { backing.as_ptr().add((physical - base) as usize) };
        Ok((physical, pointer, len as usize))
    }

    fn read(&self, address: u64, out: &mut [u8]) -> Result<(), String> {
        if out.is_empty() {
            return Ok(());
        }
        let (_, pointer, len) = self.chunk(address, 1)?;
        if out.len() <= len {
            unsafe { std::ptr::copy_nonoverlapping(pointer, out.as_mut_ptr(), out.len()) };
            return Ok(());
        }
        let mut offset = 0;
        for (_, pointer, len) in self.chunks(address, out.len(), 1)? {
            unsafe {
                std::ptr::copy_nonoverlapping(pointer, out.as_mut_ptr().add(offset), len);
            }
            offset += len;
        }
        Ok(())
    }

    fn write(&mut self, address: u64, bytes: &[u8]) -> Result<(), String> {
        if bytes.is_empty() {
            return Ok(());
        }
        let (physical, pointer, len) = self.chunk(address, 2)?;
        if bytes.len() <= len {
            return self.write_chunk(physical, pointer, bytes);
        }
        let mut offset = 0;
        for (physical, pointer, len) in self.chunks(address, bytes.len(), 2)? {
            self.write_chunk(physical, pointer, &bytes[offset..offset + len])?;
            offset += len;
        }
        Ok(())
    }

    fn write_chunk(&mut self, physical: u64, pointer: *mut u8, bytes: &[u8]) -> Result<(), String> {
        let len = bytes.len();
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer, len);
            self.code_changed |= self.code.overlaps(pointer, len);
            self.code.note_write(pointer, len);
        }
        self.exclusive
            .lock()
            .map_err(|_| "exclusive monitors poisoned")?
            .written(Some((physical, len)))?;
        self.written.push((physical, len));
        Ok(())
    }

    /// Take the physical ranges this thread wrote since the owner last looked.
    pub(super) fn take_written(&mut self) -> Vec<(u64, usize)> {
        std::mem::take(&mut self.written)
    }
}

/// The domain thread's side of a service call.
pub(super) struct WorkerSide {
    at: Clock,
    ram: SharedRam,
    pending: Vec<PendingEffect>,
    proxy_at: Option<u64>,
    failure: Option<String>,
    profile: Option<SharedProfile>,
    core: usize,
    irq_changed: bool,
}
impl Proxy for WorkerSide {
    fn cancel_proxy(&mut self) {
        self.proxy_at = None;
    }
    fn schedule_proxy(&mut self, at: u64, _token: u64) -> Result<(), String> {
        self.proxy_at = Some(at);
        Ok(())
    }
}
impl Side for WorkerSide {
    fn host(&mut self) -> &mut dyn Host {
        self
    }
    fn compute_workers(&self) -> usize {
        0
    }
    fn ram_read(&self, address: u64, out: &mut [u8]) -> Result<(), String> {
        self.ram.read(address, out)
    }
    fn board_clock(&self) -> Clock {
        self.at
    }
    fn raise_irq(&mut self, core: usize, line: u32) -> Result<(), String> {
        if core == self.core
            && let Some(profile) = &self.profile
        {
            self.irq_changed = true;
            return profile.lock().pulse(line);
        }
        self.pending.push(PendingEffect::RaiseIrq { core, line });
        Ok(())
    }
    fn set_core_irq(&mut self, core: usize, line: u32, level: bool) -> Result<(), String> {
        if core == self.core
            && let Some(profile) = &self.profile
        {
            self.irq_changed = true;
            return profile.lock().level(line, level);
        }
        self.pending
            .push(PendingEffect::CoreIrq { core, line, level });
        Ok(())
    }
}
impl Host for WorkerSide {
    fn now(&self) -> u64 {
        self.at.now
    }
    fn request_pause(&mut self) -> Result<(), String> {
        self.pending.push(PendingEffect::Pause);
        Ok(())
    }
    fn power_off(&mut self) -> Result<(), String> {
        self.pending.push(PendingEffect::PowerOff);
        Ok(())
    }
    fn compute_workers(&self) -> usize {
        0
    }
    fn schedule(&mut self, _device: usize, _at: u64, _token: u64) {
        // The servicing side schedules into the domain's own queue.
        self.failure = Some("domain device scheduled on its host instead of its clock".into());
    }
    fn set_irq(&mut self, line: u32, level: bool) {
        self.pending.push(PendingEffect::Irq { line, level });
    }
    fn pulse_irq(&mut self, line: u32) {
        self.pending.push(PendingEffect::Pulse { line });
    }
    fn raise_irq(&mut self, cpu: usize, line: u32) -> Result<(), String> {
        Side::raise_irq(self, cpu, line)
    }
    fn set_core_irq(&mut self, cpu: usize, line: u32, level: bool) -> Result<(), String> {
        Side::set_core_irq(self, cpu, line, level)
    }
    fn reset_core(&mut self, cpu: usize, asserted: bool) -> Result<(), String> {
        self.pending.push(PendingEffect::Reset {
            core: cpu,
            asserted,
        });
        Ok(())
    }
    fn select_memory(&mut self, decoder: usize, choice: usize) -> Result<(), String> {
        self.pending
            .push(PendingEffect::SelectMemory { decoder, choice });
        Ok(())
    }
    fn ram_read(&self, address: u64, out: &mut [u8]) -> Result<(), String> {
        self.ram.read(address, out)
    }
    fn ram_write(&mut self, address: u64, bytes: &[u8]) -> Result<(), String> {
        self.ram.write(address, bytes)
    }
    fn scanout(
        &mut self,
        frame: fujimod_emulator_devices::graphics::scanout::Frame,
    ) -> Result<(), String> {
        self.pending.push(PendingEffect::Scanout(frame));
        Ok(())
    }
    fn output_status(&mut self, output: usize, state: Value) -> Result<(), String> {
        self.pending
            .push(PendingEffect::OutputStatus { output, state });
        Ok(())
    }
    fn record(&mut self, record: fujimod_emulator_devices::Record) {
        self.pending.push(PendingEffect::Record(record));
    }
    fn log(&mut self, line: &str) {
        self.pending.push(PendingEffect::Log(line.into()));
    }
    fn console(&mut self, line: &str) {
        self.pending.push(PendingEffect::Log(line.into()));
    }
}

/// The domain, serviced on the thread that runs its processor.
pub(crate) struct WorkerDomain {
    /// Absent while the owner holds the device list.
    domain: Option<Domain>,
    side: WorkerSide,
    /// Published reads declared by the mappings this thread serves.
    published: Vec<(u64, u64, Vec<FastMmioRead>)>,
    waiting: bool,
}
impl WorkerDomain {
    pub(crate) fn new(
        domain: Domain,
        ram: SharedRam,
        windows: &[DomainWindow],
        at: Clock,
        profile: Option<SharedProfile>,
    ) -> Self {
        let core = domain.core();
        Self {
            domain: Some(domain),
            side: WorkerSide {
                at,
                ram,
                pending: Vec::new(),
                proxy_at: None,
                failure: None,
                profile,
                core,
                irq_changed: false,
            },
            published: windows
                .iter()
                .map(|window| (window.physical, window.bytes, window.published.clone()))
                .collect(),
            waiting: false,
        }
    }

    fn domain(&mut self) -> Result<&mut Domain, String> {
        self.domain
            .as_mut()
            .ok_or("the board holds this device domain".into())
    }

    fn parts(&mut self) -> Result<(&mut Domain, &mut WorkerSide), String> {
        match self.domain.as_mut() {
            Some(domain) => Ok((domain, &mut self.side)),
            None => Err("the board holds this device domain".into()),
        }
    }

    fn set_clock(&mut self, at: Clock) {
        // A peer can request an access while its clock trails the domain.
        // The shared bus sees that access at the domain's current position.
        if (at.now, at.phase) >= (self.side.at.now, self.side.at.phase) {
            self.side.at = at;
        }
    }

    fn take_failure(&mut self) -> Result<(), String> {
        match self.side.failure.take() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn published_reads(
        published: &[(u64, u64, Vec<FastMmioRead>)],
        address: u64,
    ) -> (&[FastMmioRead], u64) {
        published
            .iter()
            .find(|(base, bytes, _)| address >= *base && address < base + bytes)
            .map_or((&[], 0), |(base, _, reads)| (reads.as_slice(), *base))
    }

    fn access_bus(&mut self, access: DomainAccess) -> Result<(u64, bool), String> {
        self.set_clock(access.at);
        let (reads, base) = Self::published_reads(&self.published, access.address);
        // The immutable descriptors and the mutable models have disjoint storage.
        let domain = self
            .domain
            .as_mut()
            .ok_or("the board holds this device domain")?;
        let result = domain.access(
            &mut self.side,
            access.core,
            access.pc,
            access.address,
            access.size,
            access.value,
            reads,
            base,
            access.published,
        );
        self.take_failure()?;
        result
    }

    fn next_deadline(&self) -> Result<Option<u64>, String> {
        let device = self.device_deadline();
        let processor = self
            .side
            .profile
            .as_ref()
            .map(|profile| profile.lock().next_deadline())
            .transpose()?
            .flatten();
        Ok(device.into_iter().chain(processor).min())
    }

    fn device_deadline(&self) -> Option<u64> {
        self.domain
            .as_ref()
            .and_then(Domain::queued_proxy)
            .map(|(at, _)| at)
    }

    fn settle_profile(&mut self, cpu: &dyn Cpu, pc: u64) -> Result<bool, String> {
        self.side.irq_changed = false;
        let mut profile = self
            .side
            .profile
            .as_ref()
            .ok_or("missing M-profile controller")?
            .lock();
        profile.tick(self.side.at.now)?;
        profile.take_pending(cpu, pc, false)
    }
}
impl DomainService for WorkerDomain {
    fn owns(&self, address: u64, size: u8) -> bool {
        (self.side.profile.is_some() && (0xe0000000..0xe0100000).contains(&address))
            || self
                .domain
                .as_ref()
                .is_some_and(|domain| domain.owns(address, size))
    }

    fn advance(&mut self, at: Clock) -> Result<(), String> {
        self.set_clock(at);
        if self
            .device_deadline()
            .is_none_or(|deadline| deadline > self.side.at.now)
        {
            return Ok(());
        }
        let (domain, side) = self.parts()?;
        let result = domain.fire_due(side);
        self.take_failure()?;
        result
    }

    fn check_wait(&mut self, at: Clock) -> Result<DomainWake, String> {
        self.advance(at)?;
        let domain = self
            .domain
            .as_ref()
            .ok_or("the board holds this device domain")?;
        if !domain.pending.is_empty()
            || domain.bus.has_external_wakes()
            || !self.side.pending.is_empty()
            || !self.side.ram.written.is_empty()
        {
            return Ok(DomainWake::Publish);
        }
        let mut profile = self
            .side
            .profile
            .as_ref()
            .ok_or("missing M-profile controller")?
            .lock();
        profile.tick(self.side.at.now)?;
        if profile.pending() {
            return Ok(DomainWake::Ready);
        }
        let deadline = self
            .device_deadline()
            .into_iter()
            .chain(profile.next_deadline()?)
            .min();
        Ok(DomainWake::Deadline(deadline))
    }

    fn access(&mut self, cpu: &dyn Cpu, access: DomainAccess) -> Result<u64, String> {
        self.set_clock(access.at);
        let system = (0xe0000000..0xe0100000).contains(&access.address);
        let (word, earlier_deadline) = if system {
            let mut profile = self
                .side
                .profile
                .as_ref()
                .ok_or("missing M-profile controller")?
                .lock();
            let touches_timer =
                access.value.is_some() && (0xe000e010..0xe000e020).contains(&access.address);
            let word = profile.access(
                cpu,
                access.address,
                access.size,
                access.value,
                self.side.at.now,
            )?;
            self.side.irq_changed |= access.value.is_some();
            (
                word,
                if touches_timer {
                    profile.next_deadline()?
                } else {
                    None
                },
            )
        } else {
            let prior = self.device_deadline();
            let word = self.access_bus(access)?.0;
            let next = self.device_deadline();
            (
                word,
                next.filter(|next| prior.is_none_or(|prior| *next < prior)),
            )
        };
        if std::mem::take(&mut self.side.ram.code_changed) {
            cpu.tighten_instruction_limit(cpu.instruction_progress().unwrap_or(0))?;
        }
        if self.side.irq_changed {
            self.side.irq_changed = false;
            if let Some(profile) = &self.side.profile
                && profile.lock().exception_ready(cpu)?
            {
                cpu.tighten_instruction_limit(cpu.instruction_progress().unwrap_or(0))?;
                return Ok(word);
            }
        }
        if let Some(deadline) = earlier_deadline {
            let at = self.side.at;
            let room = at.ratio.budget(at.now, at.phase, deadline.max(at.now))?;
            cpu.tighten_instruction_limit(
                cpu.instruction_progress().unwrap_or(0).saturating_add(room),
            )?;
        }
        Ok(word)
    }

    fn prepare_batch(&mut self, cpu: &dyn Cpu, at: Clock, cap: u64) -> Result<(u64, u64), String> {
        self.advance(at)?;
        let pc = crate::board::scalar(cpu, Register::Pc)?;
        let pc = if self.settle_profile(cpu, pc)? {
            crate::board::scalar(cpu, Register::Pc)?
        } else {
            pc
        };
        let at = self.side.at;
        let room = self
            .next_deadline()?
            .map(|deadline| at.ratio.budget(at.now, at.phase, deadline.max(at.now)))
            .transpose()?
            .unwrap_or(cap);
        Ok((pc | 1, room.min(cap)))
    }

    fn observe(
        &mut self,
        cpu: &dyn Cpu,
        at: Clock,
        observation: MProfileObservation,
    ) -> Result<MProfileAction, String> {
        self.advance(at)?;
        let pc = match observation {
            MProfileObservation::Recheck { pc } | MProfileObservation::Instruction { pc, .. } => {
                u64::from(pc)
            }
        };
        if self.settle_profile(cpu, pc)? {
            return Ok(MProfileAction::Stop);
        }
        let MProfileObservation::Instruction { first, .. } = observation else {
            return Ok(MProfileAction::Execute);
        };
        let mut profile = self
            .side
            .profile
            .as_ref()
            .ok_or("missing M-profile controller")?
            .lock();
        match profile.before_instruction(cpu, pc, first)? {
            Entry::Wait => {
                self.waiting = true;
                Ok(MProfileAction::Emulated)
            }
            Entry::Emulated | Entry::Exclusive => Ok(MProfileAction::Emulated),
            Entry::Redirect => Ok(MProfileAction::Stop),
            Entry::Execute => Ok(MProfileAction::Execute),
        }
    }

    fn finish_batch(&mut self, cpu: &dyn Cpu, exit: Exit) -> Result<Exit, String> {
        let mut profile = self
            .side
            .profile
            .as_ref()
            .ok_or("missing M-profile controller")?
            .lock();
        let exit = match exit {
            Exit::MProfileExceptionReturn(target) => {
                profile.exception_return(cpu, target)?;
                Exit::Stopped
            }
            Exit::Trap(trap) if matches!(trap.syndrome, thumb::INVSTATE | thumb::NOCP) => {
                profile.usage_fault(cpu, trap.syndrome as u32, trap.virtual_address as u32)?;
                Exit::Stopped
            }
            Exit::Stopped if std::mem::take(&mut self.waiting) => {
                Exit::Hint(Hint::WaitForInterrupt)
            }
            exit => exit,
        };
        profile.take_stopped();
        profile.take_alias_write();
        Ok(exit)
    }

    fn note_store(&mut self, address: u64, size: usize) -> Result<(), String> {
        let profile = self
            .side
            .profile
            .as_ref()
            .ok_or("missing M-profile controller")?;
        let Ok(physical) = profile.lock().physical(address, size) else {
            return Ok(());
        };
        let mut monitors = self
            .side
            .ram
            .exclusive
            .lock()
            .map_err(|_| "exclusive monitors poisoned")?;
        if monitors.active() {
            monitors.written(Some((physical, size)))?;
        }
        Ok(())
    }

    fn report(&mut self) -> DomainReport {
        let mut effects = self
            .domain
            .as_mut()
            .map(Domain::take_pending)
            .unwrap_or_default();
        effects.append(&mut self.side.pending);
        DomainReport {
            effects: effects
                .into_iter()
                .map(|effect| Box::new(effect) as Box<dyn Any + Send>)
                .collect(),
            wakes: self
                .domain
                .as_mut()
                .map(Domain::take_external_wakes)
                .unwrap_or_default(),
            next_event: self.domain.as_ref().and_then(Domain::queued_proxy),
            now: self.side.at.now,
            written: self.side.ram.take_written(),
        }
    }

    fn request(&mut self, request: Box<dyn Any + Send>) -> Result<Box<dyn Any + Send>, String> {
        let reply = match *request
            .downcast::<Request>()
            .map_err(|_| "unexpected device domain request")?
        {
            Request::FireDue { at } => {
                self.set_clock(at);
                let (domain, side) = self.parts()?;
                domain.proxy_fired();
                domain.fire_due(side)?;
                Reply::Unit
            }
            Request::Access {
                at,
                core,
                pc,
                address,
                size,
                value,
                published,
            } => {
                let (word, hit) = self.access_bus(DomainAccess {
                    at,
                    core,
                    pc,
                    address,
                    size,
                    value,
                    published,
                })?;
                Reply::Access(word, hit)
            }
            Request::WakeInbound { at, source } => {
                self.set_clock(at);
                let (domain, side) = self.parts()?;
                domain.wake_inbound(side, source)?;
                Reply::Unit
            }
            Request::Detach => match self.domain.take() {
                Some(domain) => Reply::Domain(Box::new(domain)),
                None => return Err("device domain is already detached".into()),
            },
            Request::Attach(domain) => {
                if self.domain.is_some() {
                    return Err("device domain is already attached".into());
                }
                let domain = domain
                    .downcast::<Domain>()
                    .map_err(|_| "unexpected device domain attachment")?;
                self.side.at = domain.clock();
                self.domain = Some(*domain);
                Reply::Unit
            }
        };
        self.take_failure()?;
        Ok(Box::new(reply))
    }

    fn notice(&mut self, notice: Box<dyn Any + Send>) -> Result<(), String> {
        match *notice
            .downcast::<Notice>()
            .map_err(|_| "unexpected device domain notice")?
        {
            Notice::QuietReads {
                address,
                size,
                count,
            } => {
                self.domain()?
                    .bus_mut()
                    .left_out_reads(address, size, count);
                Ok(())
            }
        }
    }
}
