//! A device domain serviced beside the shared board bus.
mod messages;
#[cfg(not(target_os = "emscripten"))]
pub(super) mod worker;

use super::Services;
use super::bus::{Bus, BusLink, DeviceSlot, GraphBuses};
use fujimod_emulator_cpu::FastMmioRead;
use fujimod_emulator_cpu::timeline::{Ratio, Target, Timeline};
use fujimod_emulator_devices::{Host, Record};
use serde_json::Value;
use std::any::Any;
use std::collections::BTreeMap;

/// The board's side of a domain that may run on another thread.
pub(crate) enum Service {
    /// The domain is serviced on the board's own thread.
    Inline(Box<Domain>),
    /// The domain is serviced on its processor's thread.
    Thread(Box<Remote>),
}

/// The owner's link to a domain on a processor thread.
pub(super) trait Channel {
    fn request(&self, request: Box<dyn Any + Send>) -> Result<Box<dyn Any + Send>, String>;
    fn notice(&self, notice: Box<dyn Any + Send>) -> Result<(), String>;
    fn report(&self) -> Option<fujimod_emulator_cpu::domain::DomainReport>;
}

impl Channel for std::rc::Weak<dyn fujimod_emulator_cpu::Cpu> {
    fn request(&self, request: Box<dyn Any + Send>) -> Result<Box<dyn Any + Send>, String> {
        self.upgrade()
            .ok_or("device domain processor is gone")?
            .domain_request(request)
    }
    fn notice(&self, notice: Box<dyn Any + Send>) -> Result<(), String> {
        self.upgrade()
            .ok_or("device domain processor is gone")?
            .domain_notice(notice)
    }
    fn report(&self) -> Option<fujimod_emulator_cpu::domain::DomainReport> {
        self.upgrade()?.take_domain_report()
    }
}

/// A domain the board reaches only through its processor's thread.
pub(crate) struct Remote {
    channel: Box<dyn Channel>,
    name: String,
    core: usize,
    /// Windows this domain owns on the physical bus, sorted.
    ranges: Vec<(u64, u64)>,
    /// Fast reads the domain bus declares, with absolute addresses.
    fast: Vec<(u64, fujimod_emulator_devices::bus::FastReadValue)>,
    /// Domain device to shared bus device it wakes.
    outbound: BTreeMap<usize, Vec<usize>>,
    proxy: u64,
    proxy_at: Option<u64>,
    pending: Vec<PendingEffect>,
    wakes: Vec<usize>,
    /// Physical ranges the domain thread wrote, for the owner's next sync.
    written: Vec<(u64, usize)>,
    /// The next domain event reported by the processor thread.
    next: Option<u64>,
    /// Whether the domain bus allows instruction-loop windows.
    loop_window: bool,
}

impl Remote {
    /// Take over a domain built on the board's thread.
    pub(super) fn new(meta: RemoteMeta, channel: Box<dyn Channel>) -> Self {
        let RemoteMeta {
            name,
            core,
            ranges,
            fast,
            loop_window,
            outbound,
            proxy,
            proxy_at,
        } = meta;
        Self {
            channel,
            name,
            core,
            ranges,
            fast,
            outbound,
            proxy,
            proxy_at,
            pending: Vec::new(),
            wakes: Vec::new(),
            written: Vec::new(),
            next: proxy_at,
            loop_window,
        }
    }

    fn request(&mut self, request: messages::Request) -> Result<messages::Reply, String> {
        let reply = self.channel.request(Box::new(request))?;
        reply
            .downcast::<messages::Reply>()
            .map(|reply| *reply)
            .map_err(|_| "unexpected device domain reply".into())
    }

    /// Ask the processor thread for the device list.
    fn take(&self) -> Result<Domain, String> {
        let reply = self.channel.request(Box::new(messages::Request::Detach))?;
        match *reply
            .downcast::<messages::Reply>()
            .map_err(|_| "unexpected device domain reply")?
        {
            messages::Reply::Domain(domain) => domain
                .downcast::<Domain>()
                .map(|domain| *domain)
                .map_err(|_| "unexpected device domain attachment".into()),
            _ => Err("device domain did not hand over its devices".into()),
        }
    }

    /// Hand the device list back.
    fn give(&self, domain: Domain) -> Result<(), String> {
        let reply = self.channel.request(Box::new(messages::Request::Attach(
            Box::new(domain) as Box<dyn Any + Send>
        )))?;
        match *reply
            .downcast::<messages::Reply>()
            .map_err(|_| "unexpected device domain reply")?
        {
            messages::Reply::Unit => Ok(()),
            _ => Err("device domain refused its devices".into()),
        }
    }

    fn detach(&mut self) -> Result<Domain, String> {
        self.take()
    }

    fn attach(&mut self, domain: Domain) -> Result<(), String> {
        self.give(domain)
    }

    /// Absorb what the processor thread reported since the owner last looked.
    fn absorb(&mut self) {
        if let Some(report) = self.channel.report() {
            self.absorb_report(report);
        }
    }

    fn absorb_report(&mut self, report: fujimod_emulator_cpu::domain::DomainReport) {
        self.pending.extend(
            report
                .effects
                .into_iter()
                .filter_map(|effect| effect.downcast::<PendingEffect>().ok())
                .map(|effect| *effect),
        );
        self.wakes.extend(report.wakes);
        self.written.extend(report.written);
        self.next = report.next_event.map(|(at, _)| at);
    }

    /// Queue the domain's reported next event on the board timeline.
    fn queue_proxy(&mut self, board: &mut Timeline, needed: bool) -> Result<(), String> {
        let at = self.next.filter(|_| needed);
        if at == self.proxy_at {
            return Ok(());
        }
        if self.proxy_at.is_some() {
            board.cancel_proxy();
        }
        self.proxy_at = at;
        if let Some(at) = at {
            self.proxy = self.proxy.wrapping_add(1);
            board.schedule_proxy(at.max(board.now()), self.proxy)?;
        }
        Ok(())
    }
}

/// What the owner keeps of a domain that moves to its processor thread.
pub(super) struct RemoteMeta {
    name: String,
    core: usize,
    ranges: Vec<(u64, u64)>,
    fast: Vec<(u64, fujimod_emulator_devices::bus::FastReadValue)>,
    loop_window: bool,
    outbound: BTreeMap<usize, Vec<usize>>,
    proxy: u64,
    proxy_at: Option<u64>,
}
impl RemoteMeta {
    /// Read everything the owner answers without the domain's thread.
    pub(super) fn of(domain: &Domain) -> Self {
        Self {
            name: domain.name().to_owned(),
            core: domain.core(),
            ranges: domain.bus().declared_ranges(),
            fast: domain.bus().declared_fast_reads(),
            loop_window: domain.bus().loop_window(),
            outbound: domain.outbound.clone(),
            proxy: domain.proxy,
            proxy_at: domain.proxy_at,
        }
    }
}

impl Service {
    pub(super) fn inline(domain: Domain) -> Self {
        Self::Inline(Box::new(domain))
    }

    /// Run one board-side device operation with the device list on this thread.
    /// A threaded domain hands its list over for the call.
    fn with_domain<T>(
        &mut self,
        f: impl FnOnce(&mut Domain) -> Result<T, String>,
    ) -> Result<T, String> {
        match self {
            Self::Inline(domain) => f(domain),
            Self::Thread(remote) => {
                let mut domain = remote.detach()?;
                let result = f(&mut domain);
                remote.attach(domain)?;
                result
            }
        }
    }

    fn with_side_domain<T>(
        &mut self,
        side: &mut dyn Side,
        f: impl FnOnce(&mut Domain, &mut dyn Side) -> Result<T, String>,
    ) -> Result<T, String> {
        match self {
            Self::Inline(domain) => f(domain, side),
            Self::Thread(remote) => {
                let mut domain = remote.detach()?;
                let result = f(&mut domain, side);
                remote.attach(domain)?;
                result
            }
        }
    }

    fn with_proxy_domain<T>(
        &mut self,
        proxy: &mut dyn Proxy,
        f: impl FnOnce(&mut Domain, &mut dyn Proxy) -> Result<T, String>,
    ) -> Result<T, String> {
        match self {
            Self::Inline(domain) => f(domain, proxy),
            Self::Thread(remote) => {
                let mut domain = remote.detach()?;
                let result = f(&mut domain, proxy);
                remote.proxy = domain.proxy_token();
                remote.proxy_at = domain.queued_proxy().map(|(at, _)| at);
                remote.next = remote.proxy_at;
                remote.attach(domain)?;
                result
            }
        }
    }

    /// Read the device list on this thread.
    fn read_domain<T>(&self, f: impl FnOnce(&Domain) -> T) -> Result<T, String> {
        match self {
            Self::Inline(domain) => Ok(f(domain)),
            Self::Thread(remote) => {
                let domain = remote.take()?;
                let value = f(&domain);
                remote.give(domain)?;
                Ok(value)
            }
        }
    }

    pub(super) fn core(&self) -> usize {
        match self {
            Self::Inline(domain) => domain.core(),
            Self::Thread(remote) => remote.core,
        }
    }

    pub(super) fn name(&self) -> &str {
        match self {
            Self::Inline(domain) => domain.name(),
            Self::Thread(remote) => &remote.name,
        }
    }

    pub(super) fn owns(&self, address: u64, size: u8) -> bool {
        match self {
            Self::Inline(domain) => domain.owns(address, size),
            Self::Thread(remote) => range_contains(&remote.ranges, address, u64::from(size)),
        }
    }

    pub(super) fn owns_range(&self, address: u64, bytes: usize) -> bool {
        match self {
            Self::Inline(domain) => domain.owns_range(address, bytes),
            Self::Thread(remote) => range_contains(&remote.ranges, address, bytes as u64),
        }
    }

    /// Published reads the domain declares inside one physical mapping.
    pub(super) fn fast_reads(
        &self,
        physical: u64,
        bytes: usize,
    ) -> Vec<(u64, fujimod_emulator_devices::bus::FastReadValue)> {
        match self {
            Self::Inline(domain) => domain.bus().fast_reads(physical, bytes),
            Self::Thread(remote) => {
                let Some(end) = physical.checked_add(bytes as u64) else {
                    return Vec::new();
                };
                let mut reads = remote
                    .fast
                    .iter()
                    .filter(|(address, value)| {
                        *address >= physical && address + value.width() <= end
                    })
                    .map(|(address, value)| (address - physical, value.clone()))
                    .collect::<Vec<_>>();
                reads.sort_by_key(|(offset, _)| *offset);
                reads
            }
        }
    }

    /// Whether repeated reads of this register may be left out.
    pub(super) fn poll_stable(&self, address: u64, size: u8) -> bool {
        match self {
            Self::Inline(domain) => domain.bus().poll_stable(address, size),
            // A threaded domain keeps its device state on the processor
            // thread; repeated reads are served rather than left out.
            Self::Thread(_) => false,
        }
    }

    pub(super) fn loop_window(&self) -> bool {
        match self {
            Self::Inline(domain) => domain.bus().loop_window(),
            Self::Thread(remote) => remote.loop_window,
        }
    }

    pub(super) fn has_host_requests(&self) -> bool {
        match self {
            Self::Inline(domain) => domain.bus().has_host_requests(),
            Self::Thread(_) => false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn access(
        &mut self,
        side: &mut dyn Side,
        core: usize,
        pc: u64,
        address: u64,
        size: u8,
        value: Option<u64>,
        published: &[FastMmioRead],
        binding_base: u64,
        published_enabled: bool,
    ) -> Result<(u64, bool), String> {
        match self {
            Self::Inline(domain) => domain.access(
                side,
                core,
                pc,
                address,
                size,
                value,
                published,
                binding_base,
                published_enabled,
            ),
            Self::Thread(remote) => {
                let reply = remote.request(messages::Request::Access {
                    at: side.board_clock(),
                    core,
                    pc,
                    address,
                    size,
                    value,
                    published: published_enabled,
                })?;
                match reply {
                    messages::Reply::Access(word, hit) => Ok((word, hit)),
                    _ => Err("device domain returned a non-access reply".into()),
                }
            }
        }
    }

    pub(super) fn fire_due(&mut self, side: &mut dyn Side) -> Result<(), String> {
        match self {
            Self::Inline(domain) => domain.fire_due(side),
            Self::Thread(remote) => {
                remote.request(messages::Request::FireDue {
                    at: side.board_clock(),
                })?;
                Ok(())
            }
        }
    }

    pub(super) fn inputs_changed(
        &mut self,
        side: &mut dyn Side,
        device: usize,
    ) -> Result<(), String> {
        self.with_side_domain(side, |domain, side| domain.inputs_changed(side, device))
    }

    pub(super) fn set_scene(&mut self, side: &mut dyn Side, scene: &Value) -> Result<(), String> {
        self.with_side_domain(side, |domain, side| domain.set_scene(side, scene))
    }

    pub(super) fn finish(&mut self) -> Result<(), String> {
        self.with_domain(Domain::finish)
    }

    pub(super) fn advance_unpowered(
        &mut self,
        side: &mut dyn Proxy,
        at: u64,
    ) -> Result<(), String> {
        self.with_proxy_domain(side, |domain, side| domain.advance_unpowered(side, at))
    }

    pub(super) fn take_pending(&mut self) -> Vec<PendingEffect> {
        match self {
            Self::Inline(domain) => domain.take_pending(),
            Self::Thread(remote) => std::mem::take(&mut remote.pending),
        }
    }

    /// Merge the report a processor attached to its last run event. This is
    /// cheap: the worker already sent it with the callback.
    pub(super) fn absorb_cpu(&mut self, cpu: &dyn fujimod_emulator_cpu::Cpu) -> Option<bool> {
        if let Self::Thread(remote) = self
            && let Some(report) = cpu.take_domain_report()
        {
            let has_effects = !(report.effects.is_empty()
                && report.wakes.is_empty()
                && report.written.is_empty());
            remote.absorb_report(report);
            return Some(has_effects);
        }
        None
    }

    pub(super) fn take_external_wakes(&mut self) -> Vec<usize> {
        match self {
            Self::Inline(domain) => domain.take_external_wakes(),
            Self::Thread(remote) => {
                remote.absorb();
                std::mem::take(&mut remote.wakes)
            }
        }
    }

    /// Physical ranges the domain thread wrote, for the owner's next sync.
    pub(super) fn take_written(&mut self) -> Vec<(u64, usize)> {
        match self {
            Self::Inline(_) => Vec::new(),
            Self::Thread(remote) => std::mem::take(&mut remote.written),
        }
    }

    pub(super) fn outbound_dependents(&self, source: usize) -> &[usize] {
        match self {
            Self::Inline(domain) => domain.outbound_dependents(source),
            Self::Thread(remote) => remote.outbound.get(&source).map_or(&[], Vec::as_slice),
        }
    }

    pub(super) fn wake_inbound(
        &mut self,
        side: &mut dyn Side,
        source: usize,
    ) -> Result<(), String> {
        match self {
            Self::Inline(domain) => domain.wake_inbound(side, source),
            Self::Thread(remote) => {
                remote.request(messages::Request::WakeInbound {
                    at: side.board_clock(),
                    source,
                })?;
                Ok(())
            }
        }
    }

    pub(super) fn checkpoint(&self, previous: Option<&Checkpoint>) -> Result<Checkpoint, String> {
        match self {
            Self::Inline(domain) => domain.checkpoint(previous),
            Self::Thread(remote) => {
                // Run boundaries relay worker effects before stopping. Refuse
                // owner-side work that has arrived but has not been applied.
                if !remote.pending.is_empty()
                    || !remote.wakes.is_empty()
                    || !remote.written.is_empty()
                {
                    return Err("device domain checkpoint requires delivered worker effects".into());
                }
                let domain = remote.take()?;
                let checkpoint = domain.checkpoint(previous);
                remote.give(domain)?;
                checkpoint
            }
        }
    }

    pub(super) fn import_checkpoint(
        &self,
        encoded: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<Checkpoint, String> {
        self.read_domain(|domain| domain.import_checkpoint(encoded))?
    }

    pub(super) fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        match self {
            Self::Inline(domain) => domain.validate_checkpoint(saved),
            Self::Thread(remote) => {
                let domain = remote.take()?;
                let result = domain.validate_checkpoint(saved);
                remote.give(domain)?;
                result
            }
        }
    }

    pub(super) fn restore_checkpoint(
        &mut self,
        saved: &Checkpoint,
        side: &mut dyn Proxy,
    ) -> Result<(), String> {
        self.with_proxy_domain(side, |domain, side| domain.restore_checkpoint(saved, side))
    }

    pub(super) fn state_capture(&self) -> Result<super::bus::State, String> {
        self.read_domain(Domain::state_capture)?
    }

    pub(super) fn clock_faults(&self) -> Result<Vec<Value>, String> {
        self.read_domain(|domain| domain.bus().clock_faults())
    }

    pub(super) fn device_costs(&self) -> Result<Vec<super::run_report::DeviceCost>, String> {
        self.read_domain(|domain| domain.bus().device_costs(Some(domain.name())))
    }

    pub(super) fn device_states(&self, kind: &str) -> Result<Vec<Value>, String> {
        self.read_domain(|domain| domain.bus().device_states(kind))
    }

    pub(super) fn runtime_state(&self) -> Value {
        self.read_domain(Domain::runtime_state)
            .unwrap_or_else(|error| serde_json::json!({"error": error}))
    }

    pub(super) fn state(&self) -> Value {
        self.read_domain(Domain::state)
            .unwrap_or_else(|error| serde_json::json!({"error": error}))
    }
    pub(super) fn export_state(
        &self,
        sink: &mut dyn fujimod_emulator_devices::state::export::Sink,
    ) -> Result<Value, String> {
        self.read_domain(|domain| {
            let mut state = domain.runtime_state();
            state["bus"] = domain.bus.export_state(sink)?;
            Ok(state)
        })?
    }

    pub(super) fn complete_host_request(
        &mut self,
        side: &mut dyn Side,
        device: usize,
        id: u64,
        result: &[u8],
    ) -> Result<(), String> {
        self.with_side_domain(side, |domain, side| {
            domain.complete_host_request(side, device, id, result)
        })
    }

    pub(super) fn take_host_requests(
        &mut self,
    ) -> Vec<(usize, fujimod_emulator_devices::bus::HostRequest)> {
        match self {
            Self::Inline(domain) => domain.bus_mut().take_host_requests(),
            Self::Thread(remote) => remote
                .take()
                .map(|mut domain| {
                    let requests = domain.bus_mut().take_host_requests();
                    let _ = remote.give(domain);
                    requests
                })
                .unwrap_or_default(),
        }
    }

    pub(super) fn project_read(
        &mut self,
        address: u64,
        size: u8,
        at: u64,
    ) -> Option<super::bus::ProjectedRead> {
        match self {
            Self::Inline(domain) => domain.project_read(address, size, at),
            // Projected reads are evaluated by the owner; a threaded domain
            // serves the read itself instead.
            Self::Thread(_) => None,
        }
    }

    pub(super) fn remember_quiet_reads(&mut self, source: usize, reads: u64) {
        if let Self::Inline(domain) = self {
            domain.remember_quiet_reads(source, reads);
        }
    }

    /// Account reads a poll fast-forward left out on the owning bus.
    pub(super) fn left_out_reads(&mut self, address: u64, size: u8, count: u64) {
        match self {
            Self::Inline(domain) => domain.bus_mut().left_out_reads(address, size, count),
            Self::Thread(remote) => {
                let _ = remote
                    .channel
                    .notice(Box::new(messages::Notice::QuietReads {
                        address,
                        size,
                        count,
                    }));
            }
        }
    }

    pub(super) fn proxy_token(&self) -> u64 {
        match self {
            Self::Inline(domain) => domain.proxy_token(),
            Self::Thread(remote) => remote.proxy,
        }
    }

    pub(super) fn proxy_fired(&mut self) {
        match self {
            Self::Inline(domain) => domain.proxy_fired(),
            Self::Thread(remote) => remote.proxy_at = None,
        }
    }

    /// Queue a threaded domain's reported next event. An inline domain
    /// already keeps its own entry where it services the domain.
    pub(super) fn refresh_proxy(
        &mut self,
        side: &mut Timeline,
        needed: bool,
    ) -> Result<(), String> {
        match self {
            Self::Inline(_) => Ok(()),
            Self::Thread(remote) => {
                remote.absorb();
                remote.queue_proxy(side, needed)
            }
        }
    }

    pub(super) fn next_remote_deadline(&self) -> Option<u64> {
        match self {
            Self::Inline(_) => None,
            Self::Thread(remote) => remote.next,
        }
    }

    pub(super) fn with_device_inputs<T: fujimod_emulator_devices::Device, R>(
        &mut self,
        device: usize,
        f: impl FnOnce(&mut T, u64) -> Result<R, String>,
    ) -> Result<R, String> {
        self.with_domain(|domain| domain.with_device_inputs::<T, R>(device, f))
    }

    pub(super) fn with_device<T: fujimod_emulator_devices::Device, R>(
        &self,
        device: usize,
        f: impl FnOnce(&T) -> R,
    ) -> Result<R, String> {
        match self {
            Self::Inline(domain) => domain.with_device::<T, R>(device, f),
            Self::Thread(remote) => {
                let domain = remote.take()?;
                let value = domain.with_device::<T, R>(device, f);
                remote.give(domain)?;
                value
            }
        }
    }

    /// Change one modelled device with the device list on this thread.
    pub(super) fn with_device_mut<T: fujimod_emulator_devices::Device, R>(
        &mut self,
        device: usize,
        f: impl FnOnce(&mut T) -> Result<R, String>,
    ) -> Result<R, String> {
        self.with_domain(|domain| domain.bus_mut().device_mut::<T>(device).and_then(f))
    }

    /// Read one device through its type-erased model.
    pub(super) fn with_device_dyn<R>(
        &self,
        device: usize,
        f: impl FnOnce(&dyn fujimod_emulator_devices::Device) -> R,
    ) -> Result<R, String> {
        match self {
            Self::Inline(domain) => Ok(f(domain.bus().device_dyn(device)?)),
            Self::Thread(remote) => {
                let domain = remote.take()?;
                let result = domain.bus().device_dyn(device).map(f);
                remote.give(domain)?;
                result
            }
        }
    }

    /// Change one device through its type-erased model.
    pub(super) fn with_device_dyn_mut<R>(
        &mut self,
        device: usize,
        f: impl FnOnce(&mut dyn fujimod_emulator_devices::Device) -> R,
    ) -> Result<R, String> {
        self.with_domain(|domain| Ok(f(domain.bus_mut().device_dyn_mut(device)?)))
    }

    /// Change one modelled device while it runs against this thread's host.
    pub(super) fn with_side_device_inputs<T: fujimod_emulator_devices::Device, R>(
        &mut self,
        device: usize,
        side: &mut dyn Side,
        f: impl FnOnce(&mut T, &mut dyn fujimod_emulator_devices::Host) -> Result<R, String>,
    ) -> Result<R, String> {
        self.with_side_domain(side, |domain, side| {
            let device = domain.bus_mut().device_mut::<T>(device)?;
            f(device, side.host())
        })
    }

    /// Change one device through its type-erased capability against this
    /// thread's host, which carries the access's IRQ and DMA wires.
    pub(super) fn with_side_capability<R>(
        &mut self,
        device: usize,
        side: &mut dyn Side,
        f: impl FnOnce(
            &mut dyn fujimod_emulator_devices::Device,
            &mut dyn fujimod_emulator_devices::Host,
        ) -> Result<R, String>,
    ) -> Result<R, String> {
        self.with_side_domain(side, |domain, side| {
            let device = domain.bus_mut().device_dyn_mut(device)?;
            f(device, side.host())
        })
    }
}

/// Whether a sorted range list owns the whole access.
fn range_contains(ranges: &[(u64, u64)], address: u64, bytes: u64) -> bool {
    let Some(end) = address.checked_add(bytes) else {
        return false;
    };
    let first = ranges.partition_point(|&(_, hi)| hi <= address);
    ranges[first..]
        .iter()
        .take_while(|(lo, _)| *lo < end)
        .any(|&(lo, hi)| lo <= address && end <= hi)
}

/// A board effect a domain recorded for the next board synchronization.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PendingEffect {
    Irq {
        line: u32,
        level: bool,
    },
    Pulse {
        line: u32,
    },
    Reset {
        core: usize,
        asserted: bool,
    },
    /// A per-core interrupt request the servicing thread cannot apply.
    RaiseIrq {
        core: usize,
        line: u32,
    },
    CoreIrq {
        core: usize,
        line: u32,
        level: bool,
    },
    SelectMemory {
        decoder: usize,
        choice: usize,
    },
    Pause,
    PowerOff,
    Scanout(fujimod_emulator_devices::graphics::scanout::Frame),
    OutputStatus {
        output: usize,
        state: Value,
    },
    Record(Record),
    Log(String),
}

/// The board entry a domain advances.
pub(super) trait Proxy {
    fn cancel_proxy(&mut self);
    fn schedule_proxy(&mut self, at: u64, token: u64) -> Result<(), String>;
}

impl Proxy for Timeline {
    fn cancel_proxy(&mut self) {
        self.cancel_target(Target::DomainEvent);
    }
    fn schedule_proxy(&mut self, at: u64, token: u64) -> Result<(), String> {
        self.schedule(Target::DomainEvent, at, token)
    }
}

/// One side that services a domain: its device host and its guest time.
pub(super) trait Side: Proxy {
    fn host(&mut self) -> &mut dyn Host;
    fn compute_workers(&self) -> usize;
    /// The board's host scene ([`Host::host_scene`]); a side that serves no
    /// imaging model keeps none.
    fn host_scene(&self) -> Option<fujimod_emulator_devices::HostSceneSlot> {
        None
    }
    fn ram_read(&self, address: u64, out: &mut [u8]) -> Result<(), String>;
    /// The guest clock the domain must reach before this service.
    fn board_clock(&self) -> fujimod_emulator_cpu::Clock;
    /// A per-core interrupt request. The owner applies it immediately; a
    /// thread that owns only the domain records it for the owner's next
    /// synchronization.
    fn raise_irq(&mut self, core: usize, line: u32) -> Result<(), String>;
    fn set_core_irq(&mut self, core: usize, line: u32, level: bool) -> Result<(), String>;
}

impl Proxy for Services<'_> {
    fn cancel_proxy(&mut self) {
        self.timeline.cancel_target(Target::DomainEvent);
    }
    fn schedule_proxy(&mut self, at: u64, token: u64) -> Result<(), String> {
        self.timeline.schedule(Target::DomainEvent, at, token)
    }
}

impl Side for Services<'_> {
    fn host(&mut self) -> &mut dyn Host {
        self
    }
    fn compute_workers(&self) -> usize {
        Host::compute_workers(self)
    }
    fn host_scene(&self) -> Option<fujimod_emulator_devices::HostSceneSlot> {
        Host::host_scene(self)
    }
    fn ram_read(&self, address: u64, out: &mut [u8]) -> Result<(), String> {
        Host::ram_read(self, address, out)
    }
    fn board_clock(&self) -> fujimod_emulator_cpu::Clock {
        fujimod_emulator_cpu::Clock {
            now: self.timeline.now(),
            phase: self.timeline.phase(),
            ratio: self.timeline.ratio(),
        }
    }
    fn raise_irq(&mut self, core: usize, line: u32) -> Result<(), String> {
        Host::raise_irq(self, core, line)
    }
    fn set_core_irq(&mut self, core: usize, line: u32, level: bool) -> Result<(), String> {
        Host::set_core_irq(self, core, line, level)
    }
}

#[derive(Clone)]
pub(crate) struct Checkpoint {
    bus: super::bus::Checkpoint,
    timeline: Value,
    deadlines: Vec<Option<u64>>,
    generations: Vec<u64>,
    pending: Vec<PendingEffect>,
    proxy: u64,
}
impl Checkpoint {
    pub(super) fn encoded_bytes(&self) -> usize {
        self.bus.encoded_bytes()
            + self.deadlines.len() * std::mem::size_of::<Option<u64>>()
            + self.generations.len() * std::mem::size_of::<u64>()
    }
}

const CHECKPOINT_KIND: &str = "board-domain-v1";

/// Scheduling data of a portable domain checkpoint; the device graph is its one child.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckpointHeader {
    timeline: Value,
    deadlines: Vec<Option<u64>>,
    generations: Vec<u64>,
    proxy: u64,
}
impl Checkpoint {
    /// Portable form. Effects the board has not yet applied are board state in flight,
    /// so a checkpoint that still holds any is refused instead of dropping them.
    pub(super) fn export(
        &self,
    ) -> Result<fujimod_emulator_devices::checkpoint::Checkpoint, String> {
        if !self.pending.is_empty() {
            return Err("portable snapshots cannot carry undelivered domain effects".into());
        }
        let header = CheckpointHeader {
            timeline: self.timeline.clone(),
            deadlines: self.deadlines.clone(),
            generations: self.generations.clone(),
            proxy: self.proxy,
        };
        Ok(
            fujimod_emulator_devices::checkpoint::Checkpoint::encode(CHECKPOINT_KIND, &header)?
                .with_children(vec![self.bus.export()?]),
        )
    }
}

/// One named device domain: its own bus, event queue and deadline generations.
pub(crate) struct Domain {
    name: String,
    bus: Bus,
    timeline: Timeline,
    deadlines: Vec<Option<u64>>,
    generations: Vec<u64>,
    core: usize,
    /// Shared bus device -> domain device it wakes.
    inbound: BTreeMap<usize, Vec<usize>>,
    /// Domain device -> shared bus device it wakes.
    outbound: BTreeMap<usize, Vec<usize>>,
    pending: Vec<PendingEffect>,
    proxy: u64,
    /// When the board's live proxy entry fires, if one is queued.
    proxy_at: Option<u64>,
}

/// The domain's devices before the board timeline exists.
pub struct DomainSeed {
    name: String,
    bus: Bus,
    links: Vec<BusLink>,
}
impl DomainSeed {
    pub(super) fn name(&self) -> &str {
        &self.name
    }

    /// Devices the selected domain bus holds.
    pub fn device_count(&self) -> usize {
        self.bus.len()
    }
}

/// A split device domain handed to the factory that maps the board's windows.
pub struct DomainAttachment {
    pub seed: DomainSeed,
    pub slots: Vec<DeviceSlot>,
    pub core: usize,
}

/// Split one named domain out of a graph's buses.
pub fn seed(
    name: &str,
    buses: GraphBuses,
) -> Result<(Bus, Option<DomainSeed>, Vec<DeviceSlot>), String> {
    let GraphBuses {
        mut shared,
        mut domains,
        slots,
        links,
    } = buses;
    let bus = domains
        .remove(name)
        .ok_or_else(|| format!("graph selects no device domain {name}"))?;
    if !domains.is_empty() {
        return Err("one domain service serves one selected domain".into());
    }
    let inbound = links.iter().filter_map(|link| {
        (link.source.domain.is_none() && link.dependent.domain.as_deref() == Some(name))
            .then_some(link.source.device)
    });
    shared.external_sources(inbound);
    Ok((
        shared,
        Some(DomainSeed {
            name: name.into(),
            bus,
            links,
        }),
        slots,
    ))
}

impl Domain {
    pub(super) fn new(
        seed: DomainSeed,
        core: usize,
        start_tick: u64,
        ratio: Ratio,
    ) -> Result<Self, String> {
        let DomainSeed { name, bus, links } = seed;
        let mut inbound = BTreeMap::<usize, Vec<usize>>::new();
        let mut outbound = BTreeMap::<usize, Vec<usize>>::new();
        for link in links {
            match (&link.source.domain, &link.dependent.domain) {
                (None, Some(dependent)) if dependent == &name => inbound
                    .entry(link.source.device)
                    .or_default()
                    .push(link.dependent.device),
                (Some(source), None) if source == &name => outbound
                    .entry(link.source.device)
                    .or_default()
                    .push(link.dependent.device),
                (Some(source), Some(dependent)) if source != &name || dependent != &name => {
                    return Err(format!(
                        "cross-domain dependency {source} -> {dependent} needs its own domain service"
                    ));
                }
                _ => (),
            }
        }
        let mut bus = bus;
        bus.external_sources(outbound.keys().copied());
        let timeline = Timeline::new_at(ratio, 0, start_tick)?;
        let mut domain = Self {
            name,
            bus,
            timeline,
            deadlines: Vec::new(),
            generations: Vec::new(),
            core,
            inbound,
            outbound,
            pending: Vec::new(),
            proxy: 0,
            proxy_at: None,
        };
        domain.deadlines = vec![None; domain.bus.len()];
        domain.generations = vec![0; domain.bus.len()];
        schedule_deadlines(
            &mut domain.timeline,
            &mut domain.deadlines,
            &mut domain.generations,
            &mut domain.bus,
        )?;
        Ok(domain)
    }

    pub(super) fn core(&self) -> usize {
        self.core
    }

    fn clock(&self) -> fujimod_emulator_cpu::Clock {
        fujimod_emulator_cpu::Clock {
            now: self.timeline.now(),
            phase: self.timeline.phase(),
            ratio: self.timeline.ratio(),
        }
    }

    pub(super) fn name(&self) -> &str {
        &self.name
    }

    pub(super) fn bus(&self) -> &Bus {
        &self.bus
    }

    pub(super) fn bus_mut(&mut self) -> &mut Bus {
        &mut self.bus
    }

    pub(super) fn inputs_changed(
        &mut self,
        side: &mut dyn Side,
        device: usize,
    ) -> Result<(), String> {
        self.with_services(side, |services, bus| {
            services.sync_time()?;
            services.fire_due(bus)?;
            bus.inputs_changed(device)?;
            services.refresh_deadlines(bus)?;
            services.sync_proxy(bus)?;
            Ok(())
        })
    }

    pub(super) fn set_scene(&mut self, side: &mut dyn Side, scene: &Value) -> Result<(), String> {
        self.with_services(side, |services, bus| {
            services.sync_time()?;
            services.fire_due(bus)?;
            bus.set_scene(scene)?;
            services.refresh_deadlines(bus)?;
            services.sync_proxy(bus)?;
            Ok(())
        })
    }

    /// Re-queue the domain's changed deadlines and proxy them to the board.
    #[cfg(test)]
    pub(super) fn reschedule(&mut self, side: &mut dyn Proxy) -> Result<(), String> {
        schedule_deadlines(
            &mut self.timeline,
            &mut self.deadlines,
            &mut self.generations,
            &mut self.bus,
        )?;
        self.synchronize_proxy(side)
    }

    pub(super) fn finish(&mut self) -> Result<(), String> {
        self.bus.finish()
    }

    /// Skip the unpowered interval: its events cannot run.
    pub(super) fn advance_unpowered(
        &mut self,
        side: &mut dyn Proxy,
        at: u64,
    ) -> Result<(), String> {
        self.timeline.advance_unpowered(at)?;
        self.deadlines.fill(None);
        self.pending.clear();
        self.bus.take_external_wakes();
        self.synchronize_proxy(side)
    }

    pub(super) fn owns(&self, address: u64, size: u8) -> bool {
        self.bus.contains(address, size)
    }

    pub(super) fn owns_range(&self, address: u64, bytes: usize) -> bool {
        self.bus.contains_range(address, bytes)
    }

    pub(super) fn inbound_dependents(&self, source: usize) -> &[usize] {
        self.inbound.get(&source).map_or(&[], Vec::as_slice)
    }

    pub(super) fn outbound_dependents(&self, source: usize) -> &[usize] {
        self.outbound.get(&source).map_or(&[], Vec::as_slice)
    }

    pub(super) fn take_pending(&mut self) -> Vec<PendingEffect> {
        std::mem::take(&mut self.pending)
    }

    pub(super) fn take_external_wakes(&mut self) -> Vec<usize> {
        self.bus.take_external_wakes()
    }

    pub(super) fn checkpoint(&self, previous: Option<&Checkpoint>) -> Result<Checkpoint, String> {
        Ok(Checkpoint {
            bus: self
                .bus
                .checkpoint(previous.map(|previous| &previous.bus))?,
            timeline: self.timeline.save(),
            deadlines: self.deadlines.clone(),
            generations: self.generations.clone(),
            pending: self.pending.clone(),
            proxy: self.proxy,
        })
    }

    pub(super) fn import_checkpoint(
        &self,
        encoded: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<Checkpoint, String> {
        let header: CheckpointHeader = encoded.decode(CHECKPOINT_KIND)?;
        if !encoded.blobs().is_empty() || encoded.children().len() != 1 {
            return Err("domain snapshot has an unexpected layout".into());
        }
        let saved = Checkpoint {
            bus: self.bus.import_checkpoint(&encoded.children()[0])?,
            timeline: header.timeline,
            deadlines: header.deadlines,
            generations: header.generations,
            pending: Vec::new(),
            proxy: header.proxy,
        };
        self.validate_checkpoint(&saved)?;
        Ok(saved)
    }

    pub(super) fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        self.bus.validate_checkpoint(&saved.bus)?;
        if saved.deadlines.len() != self.deadlines.len()
            || saved.generations.len() != self.generations.len()
        {
            return Err("domain deadline geometry differs".into());
        }
        let timeline = Timeline::restore(&saved.timeline)?;
        if timeline.ratio() != self.timeline.ratio() {
            return Err("domain snapshot clock ratio differs".into());
        }
        timeline.validate_targets(self.bus.len(), 0)?;
        if timeline.has_target(Target::DomainEvent) {
            return Err("domain snapshot queue contains a board proxy".into());
        }
        Ok(())
    }

    pub(super) fn restore_checkpoint(
        &mut self,
        saved: &Checkpoint,
        side: &mut dyn Proxy,
    ) -> Result<(), String> {
        self.validate_checkpoint(saved)?;
        self.bus.restore_checkpoint(&saved.bus)?;
        self.timeline = Timeline::restore(&saved.timeline)?;
        self.deadlines.clone_from(&saved.deadlines);
        self.generations.clone_from(&saved.generations);
        self.pending.clone_from(&saved.pending);
        self.proxy = saved.proxy;
        self.proxy_at = None;
        side.cancel_proxy();
        if let Some(event) = self.timeline.next_event() {
            side.schedule_proxy(event.at, self.proxy)?;
            self.proxy_at = Some(event.at);
        }
        Ok(())
    }

    pub(super) fn state_capture(&self) -> Result<super::bus::State, String> {
        self.bus.state_capture()
    }

    pub(super) fn runtime_state(&self) -> Value {
        serde_json::json!({
            "timeline": self.timeline.save(),
            "deadlines": self.deadlines,
            "generations": self.generations,
            "pending": self.pending.len(),
            "proxy": self.proxy,
        })
    }

    /// The domain's devices and its own clock, for host diagnostics.
    pub(super) fn state(&self) -> Value {
        let mut state = self.runtime_state();
        state["bus"] = self.bus.state();
        state
    }

    pub(super) fn wake_inbound(
        &mut self,
        side: &mut dyn Side,
        source: usize,
    ) -> Result<(), String> {
        let dependents = self.inbound_dependents(source).to_vec();
        self.with_services(side, |services, bus| {
            services.sync_time()?;
            services.fire_due(bus)?;
            for device in dependents {
                bus.wake_external_dependent(services, device)?;
            }
            services.refresh_deadlines(bus)?;
            services.sync_proxy(bus)?;
            Ok(())
        })
    }

    pub(super) fn complete_host_request(
        &mut self,
        side: &mut dyn Side,
        device: usize,
        id: u64,
        result: &[u8],
    ) -> Result<(), String> {
        self.with_services(side, |services, bus| {
            services.sync_time()?;
            services.fire_due(bus)?;
            bus.complete_host_request(services, device, id, result)?;
            services.refresh_deadlines(bus)?;
            services.sync_proxy(bus)?;
            Ok(())
        })
    }

    pub(super) fn access(
        &mut self,
        side: &mut dyn Side,
        core: usize,
        pc: u64,
        address: u64,
        size: u8,
        value: Option<u64>,
        published: &[FastMmioRead],
        binding_base: u64,
        published_enabled: bool,
    ) -> Result<(u64, bool), String> {
        self.with_services(side, |services, bus| {
            services.sync_time()?;
            services.fire_due(bus)?;
            if published_enabled && value.is_none() && !published.is_empty() && bus.loop_window() {
                let tick = services.now();
                if let Some(word) = published_word(published, binding_base, address, size, tick) {
                    bus.finish_published_read(services, address, size)?;
                    services.refresh_deadlines(bus)?;
                    services.sync_proxy(bus)?;
                    return Ok((word, true));
                }
            }
            let result = bus.access(services, core, pc, address, size, value)?;
            services.refresh_deadlines(bus)?;
            services.sync_proxy(bus)?;
            Ok((result, false))
        })
    }

    pub(super) fn fire_due(&mut self, side: &mut dyn Side) -> Result<(), String> {
        self.with_services(side, |services, bus| {
            services.sync_time()?;
            services.fire_due(bus)?;
            services.refresh_deadlines(bus)?;
            services.sync_proxy(bus)?;
            Ok(())
        })
    }

    pub(super) fn proxy_token(&self) -> u64 {
        self.proxy
    }

    /// The board entry this domain wants queued next, as a time and token.
    pub(super) fn queued_proxy(&self) -> Option<(u64, u64)> {
        self.proxy_at.map(|at| (at, self.proxy))
    }

    /// Edit one device's concrete model at the domain's current time.
    pub(super) fn with_device_inputs<T: fujimod_emulator_devices::Device, R>(
        &mut self,
        device: usize,
        f: impl FnOnce(&mut T, u64) -> Result<R, String>,
    ) -> Result<R, String> {
        let now = self.timeline.now();
        f(self.bus.device_mut::<T>(device)?, now)
    }

    /// Observe one device's concrete model.
    pub(super) fn with_device<T: fujimod_emulator_devices::Device, R>(
        &self,
        device: usize,
        f: impl FnOnce(&T) -> R,
    ) -> Result<R, String> {
        Ok(f(self.bus.device::<T>(device)?))
    }

    pub(super) fn project_read(
        &mut self,
        address: u64,
        size: u8,
        at: u64,
    ) -> Option<super::bus::ProjectedRead> {
        self.bus.project_read(address, size, at, &self.deadlines)
    }

    pub(super) fn remember_quiet_reads(&mut self, source: usize, reads: u64) {
        self.bus.remember_quiet_reads(source, reads);
    }

    /// Requeue the board's proxy entry unconditionally.
    pub(super) fn synchronize_proxy(&mut self, side: &mut dyn Proxy) -> Result<(), String> {
        side.cancel_proxy();
        self.proxy_at = None;
        synchronize_proxy(side, &self.timeline, &mut self.proxy, &mut self.proxy_at)
    }

    /// The board popped the live proxy entry.
    pub(super) fn proxy_fired(&mut self) {
        self.proxy_at = None;
    }

    fn with_services<T>(
        &mut self,
        side: &mut dyn Side,
        f: impl FnOnce(&mut DomainServices<'_, '_>, &mut Bus) -> Result<T, String>,
    ) -> Result<T, String> {
        let Self {
            bus,
            timeline,
            deadlines,
            generations,
            pending,
            proxy,
            proxy_at,
            ..
        } = self;
        let mut services = DomainServices {
            side,
            timeline,
            deadlines,
            generations,
            pending,
            proxy,
            proxy_at,
            failure: None,
        };
        let failure = f(&mut services, bus)?;
        match services.failure.take() {
            Some(error) => Err(error),
            None => Ok(failure),
        }
    }
}

/// Point the board's proxy target at the domain's next queued event.
///
/// Nothing changes while the live entry already fires at that time. A later
/// entry left behind by an earlier one is skipped by its stale token; an
/// earlier one is removed so it cannot end a run before anything is due.
fn synchronize_proxy(
    side: &mut dyn Proxy,
    domain: &Timeline,
    proxy: &mut u64,
    proxy_at: &mut Option<u64>,
) -> Result<(), String> {
    let at = domain.next_event().map(|event| event.at);
    if at == *proxy_at && at.is_some() {
        return Ok(());
    }
    if proxy_at.is_some_and(|live| at.is_none_or(|at| at > live)) {
        side.cancel_proxy();
    }
    *proxy = proxy.wrapping_add(1);
    if *proxy == 0 {
        *proxy = 1;
    }
    *proxy_at = at;
    if let Some(at) = at {
        side.schedule_proxy(at, *proxy)?;
    }
    Ok(())
}

/// The published value for one access, from descriptors relative to the
/// binding base.
fn published_word(
    reads: &[FastMmioRead],
    binding_base: u64,
    address: u64,
    size: u8,
    tick: u64,
) -> Option<u64> {
    let offset = address.checked_sub(binding_base)?;
    let first = reads.partition_point(|read| read.register_offset < offset);
    reads[first..]
        .iter()
        .take_while(|read| read.register_offset == offset)
        .find_map(|read| read.published_at(offset, u32::from(size), Some(tick)))
}

/// Schedule each changed device deadline in the domain's own queue, replacing
/// its previous entry through a fresh generation.
fn schedule_deadlines(
    timeline: &mut Timeline,
    deadlines: &mut [Option<u64>],
    generations: &mut [u64],
    bus: &mut Bus,
) -> Result<(), String> {
    let now = timeline.now();
    for (id, at) in bus.changed_deadlines(now) {
        if at == deadlines[id] {
            continue;
        }
        generations[id] = generations[id]
            .checked_add(1)
            .ok_or("domain deadline generation exhausted")?;
        if std::mem::replace(&mut deadlines[id], at).is_some() {
            timeline.cancel_target(Target::DeviceDeadline(id));
        }
        if let Some(at) = at {
            timeline.schedule(Target::DeviceDeadline(id), at, generations[id])?;
        }
    }
    Ok(())
}

struct DomainServices<'a, 'b> {
    side: &'a mut dyn Side,
    timeline: &'b mut Timeline,
    deadlines: &'b mut [Option<u64>],
    generations: &'b mut [u64],
    pending: &'b mut Vec<PendingEffect>,
    proxy: &'b mut u64,
    proxy_at: &'b mut Option<u64>,
    /// A host operation that cannot return an error to its device callback.
    failure: Option<String>,
}

impl DomainServices<'_, '_> {
    fn sync_time(&mut self) -> Result<(), String> {
        let clock = self.side.board_clock();
        self.timeline.move_to(clock.now, clock.phase)
    }

    fn fire_due(&mut self, bus: &mut Bus) -> Result<(), String> {
        let mut count = 0u32;
        while let Some(event) = self.timeline.pop_due() {
            count += 1;
            if count > 1_000_000 {
                return Err("domain events fail to advance time".into());
            }
            let (device, token) = match event.target {
                Target::DeviceEvent(device) => (device, Some(event.token)),
                Target::DeviceDeadline(device) => {
                    if self.generations.get(device) != Some(&event.token) {
                        continue;
                    }
                    self.deadlines[device] = None;
                    (device, None)
                }
                _ => return Err("domain queue holds a non-domain target".into()),
            };
            bus.event(self, device, token)?;
            self.refresh_deadlines(bus)?;
        }
        Ok(())
    }

    fn refresh_deadlines(&mut self, bus: &mut Bus) -> Result<(), String> {
        schedule_deadlines(self.timeline, self.deadlines, self.generations, bus)
    }

    fn sync_proxy(&mut self, _bus: &mut Bus) -> Result<(), String> {
        synchronize_proxy(self.side, self.timeline, self.proxy, self.proxy_at)
    }
}

impl Host for DomainServices<'_, '_> {
    fn now(&self) -> u64 {
        self.timeline.now()
    }

    fn request_pause(&mut self) -> Result<(), String> {
        self.side.host().request_pause()
    }

    fn power_off(&mut self) -> Result<(), String> {
        self.side.host().power_off()
    }

    fn compute_workers(&self) -> usize {
        self.side.compute_workers()
    }

    fn host_scene(&self) -> Option<fujimod_emulator_devices::HostSceneSlot> {
        self.side.host_scene()
    }

    fn schedule(&mut self, device: usize, at: u64, token: u64) {
        if let Err(error) = self
            .timeline
            .schedule(Target::DeviceEvent(device), at, token)
        {
            self.failure = Some(error);
        }
    }

    fn set_irq(&mut self, line: u32, level: bool) {
        self.pending.push(PendingEffect::Irq { line, level });
    }

    fn pulse_irq(&mut self, line: u32) {
        self.pending.push(PendingEffect::Pulse { line });
    }

    fn raise_irq(&mut self, cpu: usize, line: u32) -> Result<(), String> {
        self.side.raise_irq(cpu, line)
    }

    fn set_core_irq(&mut self, cpu: usize, line: u32, level: bool) -> Result<(), String> {
        self.side.set_core_irq(cpu, line, level)
    }

    fn reset_core(&mut self, cpu: usize, asserted: bool) -> Result<(), String> {
        self.pending.push(PendingEffect::Reset {
            core: cpu,
            asserted,
        });
        Ok(())
    }

    fn select_memory(&mut self, decoder: usize, choice: usize) -> Result<(), String> {
        self.side.host().select_memory(decoder, choice)
    }

    fn ram_read(&self, address: u64, out: &mut [u8]) -> Result<(), String> {
        self.side.ram_read(address, out)
    }

    fn ram_write(&mut self, address: u64, bytes: &[u8]) -> Result<(), String> {
        self.side.host().ram_write(address, bytes)
    }

    fn scanout(
        &mut self,
        frame: fujimod_emulator_devices::graphics::scanout::Frame,
    ) -> Result<(), String> {
        self.side.host().scanout(frame)
    }

    fn output_status(&mut self, output: usize, state: Value) -> Result<(), String> {
        self.side.host().output_status(output, state)
    }

    fn record(&mut self, record: Record) {
        self.side.host().record(record)
    }

    fn log(&mut self, line: &str) {
        self.side.host().log(line)
    }

    fn console(&mut self, line: &str) {
        self.side.host().console(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::bus::Mode;
    #[cfg(not(target_os = "emscripten"))]
    use fujimod_emulator_cpu::domain::DomainService;
    use fujimod_emulator_devices::bus::FastReadWord;
    use fujimod_emulator_devices::graph::DeviceGraph;
    use fujimod_emulator_devices::{Cx, Device};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct Deadline(u64);
    impl Device for Deadline {
        fn name(&self) -> &'static str {
            "deadline"
        }
        fn read(&mut self, _: &mut Cx<'_>, _: u64, _: u8) -> u64 {
            0
        }
        fn write(&mut self, _: &mut Cx<'_>, _: u64, _: u8, _: u64) {}
        fn next_deadline(&self, now: u64) -> Option<u64> {
            (self.0 > now).then_some(self.0)
        }
        fn checkpoint(&self) -> Result<fujimod_emulator_devices::checkpoint::Checkpoint, String> {
            fujimod_emulator_devices::checkpoint::Checkpoint::encode("deadline", &self.0)
        }
        fn validate_checkpoint(
            &self,
            state: &fujimod_emulator_devices::checkpoint::Checkpoint,
        ) -> Result<(), String> {
            state.decode::<u64>("deadline").map(|_| ())
        }
        fn restore_checkpoint(
            &mut self,
            state: &fujimod_emulator_devices::checkpoint::Checkpoint,
        ) -> Result<(), String> {
            self.0 = state.decode::<u64>("deadline")?;
            Ok(())
        }
    }

    fn board_clock() -> Timeline {
        Timeline::new_at(Ratio::new(1, 1).unwrap(), 2, 0).unwrap()
    }

    fn domain_at(at: u64) -> Domain {
        let mut graph = DeviceGraph::new();
        graph
            .register(0x1000, 0x10, Box::new(Deadline(at)))
            .unwrap();
        graph.assign_domain(0x1000, 0x10, "m4").unwrap();
        let buses = Bus::from_graph(Mode::Strict, graph).unwrap();
        let (_shared, seed, slots) = seed("m4", buses).unwrap();
        assert_eq!(slots.len(), 1);
        Domain::new(seed.unwrap(), 1, 0, Ratio::new(1, 1).unwrap()).unwrap()
    }

    #[test]
    fn exporting_a_domain_preserves_deadlines_and_payloads() {
        use fujimod_emulator_devices::state::export;
        struct Payload;
        impl Device for Payload {
            fn name(&self) -> &'static str {
                "payload"
            }
            fn read(&mut self, _: &mut Cx<'_>, _: u64, _: u8) -> u64 {
                panic!("export read")
            }
            fn write(&mut self, _: &mut Cx<'_>, _: u64, _: u8, _: u64) {
                panic!("export write")
            }
            fn save(&self) -> Value {
                panic!("large legacy allocation")
            }
            fn export_state(&self, sink: &mut dyn export::Sink) -> Result<Value, String> {
                export::bytes(sink, &[45; 512])
            }
            fn next_deadline(&self, _: u64) -> Option<u64> {
                Some(50)
            }
        }
        let mut graph = DeviceGraph::new();
        graph.register(0x1000, 0x10, Box::new(Payload)).unwrap();
        graph.assign_domain(0x1000, 0x10, "m4").unwrap();
        let (_, seed, _) = seed("m4", Bus::from_graph(Mode::Strict, graph).unwrap()).unwrap();
        let domain = Domain::new(seed.unwrap(), 1, 0, Ratio::new(1, 1).unwrap()).unwrap();
        let service = Service::Inline(Box::new(domain));
        let before = service.runtime_state();
        let mut sink = fujimod_emulator_devices::test_host::state_export::Memory::default();
        let exported = service.export_state(&mut sink).unwrap();
        assert_eq!(sink.0, vec![45; 512]);
        assert_eq!(
            sink.expand(exported)["bus"]["devices"][0]["state"],
            serde_json::json!(vec![45; 512])
        );
        assert_eq!(service.runtime_state(), before);
    }

    #[test]
    fn a_domain_queues_its_deadline_on_its_own_clock_and_proxies_it() {
        let mut domain = domain_at(50);
        let event = domain.timeline.next_event().unwrap();
        assert_eq!((event.at, event.target), (50, Target::DeviceDeadline(0)));
        let mut board = board_clock();
        domain.synchronize_proxy(&mut board).unwrap();
        let event = board.next_event().unwrap();
        assert_eq!((event.at, event.target), (50, Target::DomainEvent));
        assert_eq!(event.token, domain.proxy_token());
        // Guest time passes on the domain's own queue, and a host input at the
        // board's position replaces the proxied deadline.
        domain.timeline.move_to(50, 0).unwrap();
        board.move_to(50, 0).unwrap();
        assert_eq!(
            domain.timeline.pop_due().unwrap().target,
            Target::DeviceDeadline(0)
        );
        domain.bus_mut().device_mut::<Deadline>(0).unwrap().0 = 80;
        domain.bus_mut().inputs_changed(0).unwrap();
        domain.reschedule(&mut board).unwrap();
        let event = board.next_event().unwrap();
        assert_eq!((event.at, event.target), (80, Target::DomainEvent));
        assert_eq!(event.token, domain.proxy_token());
    }

    #[test]
    fn cross_domain_links_drive_wakes_in_both_directions() {
        struct Sink;
        impl Device for Sink {
            fn name(&self) -> &'static str {
                "sink"
            }
            fn read(&mut self, _: &mut Cx<'_>, _: u64, _: u8) -> u64 {
                0
            }
            fn write(&mut self, _: &mut Cx<'_>, _: u64, _: u8, _: u64) {}
        }
        let mut graph = DeviceGraph::new();
        let source = graph.register(0x1000, 0x10, Box::new(Sink)).unwrap();
        let shared = graph.register(0x2000, 0x10, Box::new(Sink)).unwrap();
        let dependent = graph.register(0x1010, 0x10, Box::new(Sink)).unwrap();
        graph.assign_domain(0x1000, 0x10, "m4").unwrap();
        graph.assign_domain(0x1010, 0x10, "m4").unwrap();
        graph.depend_on(dependent, vec![shared]).unwrap();
        graph.depend_on(shared, vec![source]).unwrap();
        let buses = Bus::from_graph(Mode::Strict, graph).unwrap();
        let (mut shared_bus, seed, _slots) = seed("m4", buses).unwrap();
        let mut domain = Domain::new(seed.unwrap(), 1, 0, Ratio::new(1, 1).unwrap()).unwrap();
        assert_eq!(domain.inbound_dependents(0), [1]);
        assert_eq!(domain.outbound_dependents(source), [0]);
        // A shared source records a wake for the relay instead of requiring
        // the domain device to be on the same bus.
        shared_bus.inputs_changed(0).unwrap();
        assert_eq!(shared_bus.take_external_wakes(), [0]);
        domain.bus_mut().inputs_changed(source).unwrap();
        assert_eq!(domain.take_external_wakes(), [source]);
        assert!(domain.owns(0x1010, 4));
        assert!(!domain.owns(0x2000, 4));
    }

    #[test]
    fn non_due_cross_domain_cycle_does_not_requeue_external_wakes() {
        struct Idle;
        impl Device for Idle {
            fn name(&self) -> &'static str {
                "idle"
            }
            fn read(&mut self, _: &mut Cx<'_>, _: u64, _: u8) -> u64 {
                0
            }
            fn write(&mut self, _: &mut Cx<'_>, _: u64, _: u8, _: u64) {}
        }
        let mut graph = DeviceGraph::new();
        let a = graph.register(0x2000, 0x10, Box::new(Idle)).unwrap();
        let b = graph.register(0x1000, 0x10, Box::new(Idle)).unwrap();
        graph.assign_domain(0x1000, 0x10, "m4").unwrap();
        graph.depend_on(b, vec![a]).unwrap();
        graph.depend_on(a, vec![b]).unwrap();
        let buses = Bus::from_graph(Mode::Strict, graph).unwrap();
        let (mut shared_bus, seed, _slots) = seed("m4", buses).unwrap();
        let mut domain = Domain::new(seed.unwrap(), 1, 0, Ratio::new(1, 1).unwrap()).unwrap();
        // Clear initial registration wakes.
        shared_bus.take_external_wakes();
        domain.take_external_wakes();
        // Touching the shared device emits one wake to the domain; waking the
        // non-due domain dependent must not bounce an external wake back.
        shared_bus.inputs_changed(0).unwrap();
        assert_eq!(shared_bus.take_external_wakes(), [0]);
        let mut side = probe_side(0);
        domain.wake_inbound(&mut side, 0).unwrap();
        assert!(domain.take_external_wakes().is_empty());
    }

    #[test]
    fn cyclic_domain_dependencies_settle_and_relay_later_changes() {
        // A serial controller and its DMA engine can depend on each other
        // across the board/domain boundary. A quiet dependency notification
        // must not become a fresh change to send back to its source.
        struct Peer {
            input: Arc<AtomicU32>,
            output: Arc<AtomicU32>,
            seen: u32,
            queries: Arc<AtomicU32>,
            advances: Arc<AtomicU32>,
        }
        impl Device for Peer {
            fn name(&self) -> &'static str {
                "domain-cycle-peer"
            }
            fn read(&mut self, _: &mut Cx<'_>, _: u64, _: u8) -> u64 {
                self.output.load(Ordering::Relaxed).into()
            }
            fn write(&mut self, _: &mut Cx<'_>, _: u64, _: u8, value: u64) {
                self.output.store(value as u32, Ordering::Relaxed);
            }
            fn next_deadline(&self, now: u64) -> Option<u64> {
                self.queries.fetch_add(1, Ordering::Relaxed);
                (self.input.load(Ordering::Relaxed) != self.seen).then_some(now)
            }
            fn advance(&mut self, _: &mut Cx<'_>) {
                let input = self.input.load(Ordering::Relaxed);
                if input != self.seen {
                    self.seen = input;
                    self.output.store(input, Ordering::Relaxed);
                    self.advances.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        let ports = [Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0))];
        let queries = Arc::new(AtomicU32::new(0));
        let advances = Arc::new(AtomicU32::new(0));
        let mut graph = DeviceGraph::new();
        let ids = [0, 1].map(|n| {
            graph
                .register(
                    0x1000 + n as u64 * 0x1000,
                    4,
                    Box::new(Peer {
                        input: ports[1 - n].clone(),
                        output: ports[n].clone(),
                        seen: 0,
                        queries: queries.clone(),
                        advances: advances.clone(),
                    }),
                )
                .unwrap()
        });
        graph.assign_domain(0x2000, 4, "m4").unwrap();
        graph.depend_on(ids[0], vec![ids[1]]).unwrap();
        graph.depend_on(ids[1], vec![ids[0]]).unwrap();
        let (shared, seed, slots) =
            seed("m4", Bus::from_graph(Mode::Strict, graph).unwrap()).unwrap();
        let cpu = fujimod_emulator_cpu_unicorn::Library::linked()
            .unwrap()
            .open(fujimod_emulator_cpu::Model::CortexM4, 1 << 20)
            .unwrap();
        let mut board = crate::board::Board::new(
            vec![Box::new(cpu)],
            shared,
            Ratio::new(1, 1).unwrap(),
            None,
            vec![true],
            crate::board::memory::Memory::new(Vec::new(), Vec::new()).unwrap(),
        )
        .unwrap();
        board.attach_domain(seed.unwrap(), slots, 0).unwrap();
        for value in 1..=2 {
            queries.store(0, Ordering::Relaxed);
            let mut state = board.state.borrow_mut();
            state
                .with_host(&board.cpus, |bus, host| {
                    bus.access(host, 0, 0, 0x1000, 4, Some(value)).map(|_| ())
                })
                .unwrap();
            state.relay_domain_links(&board.cpus).unwrap();
            assert_eq!(ports[0].load(Ordering::Relaxed), value as u32);
            assert_eq!(ports[1].load(Ordering::Relaxed), value as u32);
            assert_eq!(advances.load(Ordering::Relaxed), 2 * value as u32);
            assert!(
                queries.load(Ordering::Relaxed) < 64,
                "quiet cycle did not settle"
            );
            assert!(state.bus.take_external_wakes().is_empty());
            assert!(
                state
                    .domain
                    .as_mut()
                    .unwrap()
                    .take_external_wakes()
                    .is_empty()
            );
        }
    }

    #[test]
    fn checkpoint_restore_returns_the_domain_to_its_saved_clock_and_devices() {
        let mut domain = domain_at(50);
        let mut board = board_clock();
        domain.synchronize_proxy(&mut board).unwrap();
        let saved = domain.checkpoint(None).unwrap();
        let before = domain.state();
        domain.validate_checkpoint(&saved).unwrap();
        domain.timeline.move_to(10, 0).unwrap();
        domain.bus_mut().device_mut::<Deadline>(0).unwrap().0 = 90;
        domain.bus_mut().inputs_changed(0).unwrap();
        domain.reschedule(&mut board).unwrap();
        assert_ne!(domain.state(), before);
        let mut restored_board = board_clock();
        domain
            .restore_checkpoint(&saved, &mut restored_board)
            .unwrap();
        assert_eq!(domain.state(), before);
        assert_eq!(
            restored_board.next_event().unwrap().target,
            Target::DomainEvent
        );
        assert_eq!(restored_board.next_event().unwrap().at, 50);
        assert_eq!(domain.timeline.now(), 0);
    }

    #[test]
    fn portable_domain_checkpoint_refuses_invalid_layout_and_scheduler_state() {
        let domain = domain_at(50);
        let before = domain.state();
        let saved = domain.checkpoint(None).unwrap();
        let encoded = saved.export().unwrap();
        assert!(domain.import_checkpoint(&encoded).is_ok());
        for malformed in [
            encoded.clone().with_children(Vec::new()),
            encoded.clone().with_blobs(vec![Arc::from([0u8])]),
        ] {
            assert_eq!(
                domain.import_checkpoint(&malformed).err().as_deref(),
                Some("domain snapshot has an unexpected layout")
            );
        }

        let mut wrong_clock = saved.clone();
        wrong_clock.timeline = Timeline::new(Ratio::new(2, 1).unwrap(), 0).unwrap().save();
        assert_eq!(
            domain
                .import_checkpoint(&wrong_clock.export().unwrap())
                .err()
                .as_deref(),
            Some("domain snapshot clock ratio differs")
        );

        for (target, error) in [
            (
                Target::DeviceEvent(1),
                "timeline snapshot targets an absent device/processor",
            ),
            (
                Target::DomainEvent,
                "domain snapshot queue contains a board proxy",
            ),
        ] {
            let mut bad_event = saved.clone();
            let mut timeline = Timeline::restore(&bad_event.timeline).unwrap();
            timeline.schedule(target, 51, 0).unwrap();
            bad_event.timeline = timeline.save();
            assert_eq!(
                domain
                    .import_checkpoint(&bad_event.export().unwrap())
                    .err()
                    .as_deref(),
                Some(error)
            );
        }
        assert_eq!(domain.state(), before);
    }

    #[test]
    fn portable_domain_checkpoint_refuses_undelivered_effects() {
        let mut domain = domain_at(50);
        domain.pending.push(PendingEffect::Pause);
        let point = domain.checkpoint(None).unwrap();
        assert_eq!(
            point.export().err().as_deref(),
            Some("portable snapshots cannot carry undelivered domain effects")
        );
    }

    #[test]
    fn threaded_domain_checkpoint_refuses_unapplied_worker_reports() {
        use fujimod_emulator_cpu::domain::DomainReport;

        let domain = domain_at(50);
        for report in [
            DomainReport {
                effects: vec![Box::new(PendingEffect::Pause)],
                ..DomainReport::default()
            },
            DomainReport {
                wakes: vec![0],
                ..DomainReport::default()
            },
            DomainReport {
                written: vec![(0x1000, 4)],
                ..DomainReport::default()
            },
        ] {
            let (sender, _) = std::sync::mpsc::channel();
            let mut remote = Remote::new(RemoteMeta::of(&domain), Box::new(Threaded(sender)));
            remote.absorb_report(report);
            let service = Service::Thread(Box::new(remote));
            assert_eq!(
                service.checkpoint(None).err().as_deref(),
                Some("device domain checkpoint requires delivered worker effects")
            );
        }
    }

    struct FastDevice(Arc<AtomicU32>);
    impl Device for FastDevice {
        fn name(&self) -> &'static str {
            "fast"
        }
        fn read(&mut self, _: &mut Cx<'_>, _: u64, _: u8) -> u64 {
            u64::from(self.0.load(Ordering::Acquire))
        }
        fn write(&mut self, _: &mut Cx<'_>, _: u64, _: u8, _: u64) {}
        fn fast_reads(&self, _: u64, _: u64) -> Vec<FastReadWord> {
            vec![
                FastReadWord::atomic_u32(0x08, self.0.clone()),
                FastReadWord::clocked_u32(0x10, Arc::new(|_| Some((9, u64::MAX)))),
            ]
        }
    }

    fn fast_graph(domain: bool) -> DeviceGraph {
        let mut graph = DeviceGraph::new();
        graph
            .register(
                0x1000,
                0x1000,
                Box::new(FastDevice(Arc::new(AtomicU32::new(7)))),
            )
            .unwrap();
        if domain {
            graph.assign_domain(0x1000, 0x1000, "m4").unwrap();
        }
        graph
    }

    #[test]
    fn a_domain_window_registers_the_same_fast_paths_as_a_shared_window() {
        let shared = Bus::from_graph(Mode::Strict, fast_graph(false))
            .unwrap()
            .shared;
        let (shared_empty, seed, _) = seed(
            "m4",
            Bus::from_graph(Mode::Strict, fast_graph(true)).unwrap(),
        )
        .unwrap();
        let domain = Domain::new(seed.unwrap(), 1, 0, Ratio::new(1, 1).unwrap()).unwrap();
        assert_eq!(shared_empty.len(), 0);

        let shared_reads = super::super::bus_fast_reads(&shared, None, 0x1000, 0x1000);
        let service = Service::inline(domain);
        let domain_reads =
            super::super::bus_fast_reads(&shared_empty, Some(&service), 0x1000, 0x1000);
        assert_eq!(shared_reads.len(), 2);
        assert_eq!(domain_reads.len(), 2);
        let shared_plan = super::super::fast_path_plan(shared_reads, true);
        let domain_plan = super::super::fast_path_plan(domain_reads, true);
        assert_eq!(shared_plan.all.len(), domain_plan.all.len());
        assert_eq!(shared_plan.engine.len(), 1);
        assert_eq!(domain_plan.engine.len(), 1);
        assert_eq!(shared_plan.published.len(), 1);
        assert_eq!(domain_plan.published.len(), 1);
        for (shared, domain) in shared_plan.engine.iter().zip(&domain_plan.engine) {
            assert_eq!(shared.register_offset, domain.register_offset);
            assert_eq!(shared.read(0x08, 4), Some(7));
            assert_eq!(domain.read(0x08, 4), Some(7));
        }
        for (shared, domain) in shared_plan.published.iter().zip(&domain_plan.published) {
            assert_eq!(shared.register_offset, domain.register_offset);
            assert_eq!(shared.published_at(0x10, 4, Some(3)), Some(9));
            assert_eq!(domain.published_at(0x10, 4, Some(3)), Some(9));
        }
        assert_eq!(domain_plan.all.len(), 2);
        assert!(service.owns_range(0x1000, 0x1000));
    }

    #[test]
    fn the_domain_and_its_bus_move_to_the_processor_thread() {
        fn assert_send<T: Send>() {}
        assert_send::<Bus>();
        assert_send::<Domain>();
        assert_send::<Checkpoint>();
    }

    /// A board side that records what the domain asks of it.
    struct ProbeSide {
        host: fujimod_emulator_devices::test_host::TestHost,
        clock: fujimod_emulator_cpu::Clock,
    }
    impl Proxy for ProbeSide {
        fn cancel_proxy(&mut self) {}
        fn schedule_proxy(&mut self, _at: u64, _token: u64) -> Result<(), String> {
            Ok(())
        }
    }
    impl Side for ProbeSide {
        fn host(&mut self) -> &mut dyn Host {
            &mut self.host
        }
        fn compute_workers(&self) -> usize {
            0
        }
        fn ram_read(&self, address: u64, out: &mut [u8]) -> Result<(), String> {
            Host::ram_read(&self.host, address, out)
        }
        fn board_clock(&self) -> fujimod_emulator_cpu::Clock {
            self.clock
        }
        fn raise_irq(&mut self, core: usize, line: u32) -> Result<(), String> {
            Host::raise_irq(&mut self.host, core, line)
        }
        fn set_core_irq(&mut self, core: usize, line: u32, level: bool) -> Result<(), String> {
            Host::set_core_irq(&mut self.host, core, line, level)
        }
    }

    /// A device that records the thread that serviced it.
    struct Marker {
        seen: Arc<std::sync::Mutex<Option<std::thread::ThreadId>>>,
        irq: u32,
        value: u64,
    }
    impl Device for Marker {
        fn name(&self) -> &'static str {
            "marker"
        }
        fn read(&mut self, cx: &mut Cx<'_>, _: u64, _: u8) -> u64 {
            *self.seen.lock().unwrap() = Some(std::thread::current().id());
            cx.set_irq(self.irq, true);
            self.value
        }
        fn write(&mut self, cx: &mut Cx<'_>, _: u64, _: u8, _: u64) {
            *self.seen.lock().unwrap() = Some(std::thread::current().id());
            cx.set_irq(self.irq, false);
        }
    }

    enum Call {
        Request(
            messages::Request,
            std::sync::mpsc::Sender<Result<Box<dyn Any + Send>, String>>,
        ),
        Notice(messages::Notice),
        Report(std::sync::mpsc::Sender<fujimod_emulator_cpu::domain::DomainReport>),
    }

    /// The owner's channel to a domain serviced by another thread.
    struct Threaded(std::sync::mpsc::Sender<Call>);
    impl Channel for Threaded {
        fn request(&self, request: Box<dyn Any + Send>) -> Result<Box<dyn Any + Send>, String> {
            let request = *request
                .downcast::<messages::Request>()
                .map_err(|_| "unexpected device domain request")?;
            let (reply, response) = std::sync::mpsc::channel();
            self.0
                .send(Call::Request(request, reply))
                .map_err(|_| "device domain thread is gone")?;
            let reply = response
                .recv()
                .map_err(|_| "device domain thread is gone")??;
            Ok(reply)
        }
        fn notice(&self, notice: Box<dyn Any + Send>) -> Result<(), String> {
            let notice = *notice
                .downcast::<messages::Notice>()
                .map_err(|_| "unexpected device domain notice")?;
            self.0
                .send(Call::Notice(notice))
                .map_err(|_| "device domain thread is gone".into())
        }
        fn report(&self) -> Option<fujimod_emulator_cpu::domain::DomainReport> {
            let (report, response) = std::sync::mpsc::channel();
            self.0.send(Call::Report(report)).ok()?;
            response.recv().ok()
        }
    }

    fn marker_domain(seen: Arc<std::sync::Mutex<Option<std::thread::ThreadId>>>) -> Domain {
        let mut graph = DeviceGraph::new();
        graph
            .register(
                0x1000,
                0x10,
                Box::new(Marker {
                    seen,
                    irq: 7,
                    value: 0x1234,
                }),
            )
            .unwrap();
        graph.assign_domain(0x1000, 0x10, "m4").unwrap();
        let buses = Bus::from_graph(Mode::Strict, graph).unwrap();
        let (_shared, seed, _slots) = seed("m4", buses).unwrap();
        Domain::new(seed.unwrap(), 1, 0, Ratio::new(1, 1).unwrap()).unwrap()
    }

    fn probe_side(now: u64) -> ProbeSide {
        ProbeSide {
            host: fujimod_emulator_devices::test_host::TestHost::new(),
            clock: fujimod_emulator_cpu::Clock {
                now,
                phase: 0,
                ratio: Ratio::new(1, 1).unwrap(),
            },
        }
    }

    #[cfg(not(target_os = "emscripten"))]
    #[test]
    fn a_domain_on_its_processor_thread_serves_accesses_and_reports_effects() {
        let seen = Arc::new(std::sync::Mutex::new(None));
        let domain = marker_domain(seen.clone());
        let memory = crate::board::memory::Memory::new(
            vec![(
                0,
                fujimod_emulator_cpu::memory::Backing::aligned_zeros(0x4000, 0x4000).unwrap(),
            )],
            vec![crate::board::memory::BusMapping::ram(0, 0x4000)],
        )
        .unwrap();
        let ram = worker::SharedRam::view(&memory, Default::default());
        let meta = RemoteMeta::of(&domain);
        let clock = fujimod_emulator_cpu::Clock {
            now: 10,
            phase: 0,
            ratio: Ratio::new(1, 1).unwrap(),
        };
        let (calls, requests) = std::sync::mpsc::channel();
        let worker_thread = std::thread::spawn(move || {
            let mut service = worker::WorkerDomain::new(domain, ram, &[], clock, None);
            while let Ok(call) = requests.recv() {
                match call {
                    Call::Request(request, reply) => {
                        let _ = reply.send(service.request(Box::new(request)));
                    }
                    Call::Notice(notice) => {
                        let _ = service.notice(Box::new(notice));
                    }
                    Call::Report(report) => {
                        let _ = reply_send(&report, service.report());
                    }
                }
            }
        });
        let id = worker_thread.thread().id();
        let mut service = Service::Thread(Box::new(Remote::new(meta, Box::new(Threaded(calls)))));
        let mut side = probe_side(10);
        let (value, published) = service
            .access(&mut side, 1, 0x1000, 0x1000, 4, None, &[], 0x1000, false)
            .unwrap();
        assert_eq!((value, published), (0x1234, false));
        // The device ran on the domain's thread, not on this one.
        assert_eq!(*seen.lock().unwrap(), Some(id));
        assert_ne!(id, std::thread::current().id());
        // The line it raised crosses as one pending board effect. The board's
        // relay absorbs the thread's report, then applies its effects.
        assert!(service.take_external_wakes().is_empty());
        assert_eq!(
            service.take_pending(),
            vec![PendingEffect::Irq {
                line: 7,
                level: true
            }]
        );
        service
            .access(&mut side, 1, 0x1000, 0x1000, 4, Some(0), &[], 0x1000, false)
            .unwrap();
        assert!(service.take_external_wakes().is_empty());
        assert_eq!(
            service.take_pending(),
            vec![PendingEffect::Irq {
                line: 7,
                level: false
            }]
        );
        assert!(service.owns(0x1000, 4));
        assert!(!service.owns(0x2000, 4));
        // Board-side input edits run where the devices are.
        let edited = service
            .with_device_inputs::<Marker, u64>(0, |marker, now| {
                marker.value = 0x5678;
                Ok(now + marker.value)
            })
            .unwrap();
        assert_eq!(edited, 10 + 0x5678);
        assert_eq!(
            service.with_device::<Marker, u64>(0, |marker| marker.value),
            Ok(0x5678)
        );
    }

    fn reply_send(
        reply: &std::sync::mpsc::Sender<fujimod_emulator_cpu::domain::DomainReport>,
        report: fujimod_emulator_cpu::domain::DomainReport,
    ) -> Result<(), std::sync::mpsc::SendError<fujimod_emulator_cpu::domain::DomainReport>> {
        reply.send(report)
    }
}
