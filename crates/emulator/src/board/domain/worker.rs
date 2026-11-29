//! A device domain as the thread that runs its processor services it.
//!
//! The owner keeps this module's requests and replies; the processor thread
//! keeps the domain, its clock and its devices. Hot paths stay on the
//! processor thread. Operations that need the board's own device API hand the
//! device list back to the owner for the duration of one call.
use super::{Domain, PendingEffect, Proxy, Side};
use crate::board::memory::{BusMapping, Memory};
use fujimod_emulator_cpu::Clock;
use fujimod_emulator_cpu::FastMmioRead;
use fujimod_emulator_cpu::domain::{DomainAccess, DomainReport, DomainService, DomainWindow};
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
}
impl SharedRam {
    pub(crate) fn view(memory: &Memory) -> Self {
        Self {
            regions: memory.regions().to_vec(),
            mappings: memory.bus_mappings(),
            written: Vec::new(),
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
            let Some(map) = self
                .mappings
                .iter()
                .find(|m| m.address <= cursor && cursor < m.address + m.size as u64)
            else {
                return Err(format!("no physical bus memory at {cursor:#x}"));
            };
            if map.permissions & permission != permission {
                return Err(format!(
                    "physical bus memory denies DMA access at {cursor:#x}"
                ));
            }
            let physical = map.physical + (cursor - map.address);
            let (base, backing) = self
                .regions
                .iter()
                .find(|(base, b)| *base <= physical && physical < *base + b.len() as u64)
                .ok_or("physical bus mapping has no backing")?;
            let len = (end.min(map.address + map.size as u64) - cursor)
                .min(*base + backing.len() as u64 - physical);
            let pointer = unsafe { backing.as_ptr().add((physical - base) as usize) };
            chunks.push((physical, pointer, len as usize));
            cursor += len;
        }
        Ok(chunks)
    }

    fn read(&self, address: u64, out: &mut [u8]) -> Result<(), String> {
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
        let mut offset = 0;
        for (physical, pointer, len) in self.chunks(address, bytes.len(), 2)? {
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr().add(offset), pointer, len);
            }
            self.written.push((physical, len));
            offset += len;
        }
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
        self.pending.push(PendingEffect::RaiseIrq { core, line });
        Ok(())
    }
    fn set_core_irq(&mut self, core: usize, line: u32, level: bool) -> Result<(), String> {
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
}
impl WorkerDomain {
    pub(crate) fn new(domain: Domain, ram: SharedRam, windows: &[DomainWindow], at: Clock) -> Self {
        Self {
            domain: Some(domain),
            side: WorkerSide {
                at,
                ram,
                pending: Vec::new(),
                proxy_at: None,
                failure: None,
            },
            published: windows
                .iter()
                .map(|window| (window.physical, window.bytes, window.published.clone()))
                .collect(),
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
        self.side.at = at;
    }

    fn take_failure(&mut self) -> Result<(), String> {
        match self.side.failure.take() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn published_reads(&self, address: u64) -> Option<(Vec<FastMmioRead>, u64)> {
        self.published
            .iter()
            .find(|(base, bytes, _)| address >= *base && address < base + bytes)
            .map(|(base, _, reads)| (reads.clone(), *base))
    }
}
impl DomainService for WorkerDomain {
    fn owns(&self, address: u64, size: u8) -> bool {
        self.domain
            .as_ref()
            .is_some_and(|domain| domain.owns(address, size))
    }

    fn advance(&mut self, at: Clock) -> Result<(), String> {
        self.set_clock(at);
        let (domain, side) = self.parts()?;
        let result = domain.fire_due(side);
        self.take_failure()?;
        result
    }

    fn access(&mut self, access: DomainAccess) -> Result<u64, String> {
        self.set_clock(access.at);
        let (reads, base) = self.published_reads(access.address).unwrap_or_default();
        let (domain, side) = self.parts()?;
        let result = domain.access(
            side,
            access.core,
            access.pc,
            access.address,
            access.size,
            access.value,
            &reads,
            base,
            access.published,
        );
        self.take_failure()?;
        result.map(|(value, _)| value)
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
                self.set_clock(at);
                let (reads, base) = self.published_reads(address).unwrap_or_default();
                let (domain, side) = self.parts()?;
                let (word, hit) = domain.access(
                    side, core, pc, address, size, value, &reads, base, published,
                )?;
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
