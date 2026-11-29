//! A device domain serviced beside the shared board bus.
use super::Services;
use super::bus::{Bus, BusLink, DeviceSlot, GraphBuses};
use fujimod_emulator_cpu::FastMmioRead;
use fujimod_emulator_cpu::timeline::{Ratio, Target, Timeline};
use fujimod_emulator_devices::{Host, Record};
use serde_json::Value;
use std::collections::BTreeMap;

/// A board effect a domain recorded for the next board synchronization.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PendingEffect {
    Irq { line: u32, level: bool },
    Pulse { line: u32 },
    Reset { core: usize, asserted: bool },
}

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
        board: &mut Services<'_>,
        device: usize,
    ) -> Result<(), String> {
        self.with_services(board, |services, bus| {
            services.sync_time()?;
            services.fire_due(bus)?;
            bus.inputs_changed(device)?;
            services.refresh_deadlines(bus)?;
            services.sync_proxy(bus)?;
            Ok(())
        })
    }

    pub(super) fn set_scene(
        &mut self,
        board: &mut Services<'_>,
        scene: &Value,
    ) -> Result<(), String> {
        self.with_services(board, |services, bus| {
            services.sync_time()?;
            services.fire_due(bus)?;
            bus.set_scene(scene)?;
            services.refresh_deadlines(bus)?;
            services.sync_proxy(bus)?;
            Ok(())
        })
    }

    /// Re-queue the domain's changed deadlines and proxy them to the board.
    pub(super) fn reschedule(&mut self, board: &mut Timeline) -> Result<(), String> {
        schedule_deadlines(
            &mut self.timeline,
            &mut self.deadlines,
            &mut self.generations,
            &mut self.bus,
        )?;
        self.synchronize_proxy(board)
    }

    pub(super) fn finish(&mut self) -> Result<(), String> {
        self.bus.finish()
    }

    /// Skip the unpowered interval: its events cannot run.
    pub(super) fn advance_unpowered(
        &mut self,
        board: &mut Timeline,
        at: u64,
    ) -> Result<(), String> {
        self.timeline.advance_unpowered(at)?;
        self.deadlines.fill(None);
        self.pending.clear();
        self.bus.take_external_wakes();
        self.synchronize_proxy(board)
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

    pub(super) fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        self.bus.validate_checkpoint(&saved.bus)?;
        if saved.deadlines.len() != self.deadlines.len()
            || saved.generations.len() != self.generations.len()
        {
            return Err("domain deadline geometry differs".into());
        }
        Timeline::restore(&saved.timeline)?.validate_targets(self.bus.len(), 0)?;
        Ok(())
    }

    pub(super) fn restore_checkpoint(
        &mut self,
        saved: &Checkpoint,
        board: &mut Timeline,
    ) -> Result<(), String> {
        self.validate_checkpoint(saved)?;
        self.bus.restore_checkpoint(&saved.bus)?;
        self.timeline = Timeline::restore(&saved.timeline)?;
        self.deadlines.clone_from(&saved.deadlines);
        self.generations.clone_from(&saved.generations);
        self.pending.clone_from(&saved.pending);
        self.proxy = saved.proxy;
        self.proxy_at = None;
        board.cancel_target(Target::DomainEvent);
        if let Some(event) = self.timeline.next_event() {
            board.schedule(Target::DomainEvent, event.at, self.proxy)?;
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
        board: &mut Services<'_>,
        source: usize,
    ) -> Result<(), String> {
        let dependents = self.inbound_dependents(source).to_vec();
        self.with_services(board, |services, bus| {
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
        board: &mut Services<'_>,
        device: usize,
        id: u64,
        result: &[u8],
    ) -> Result<(), String> {
        self.with_services(board, |services, bus| {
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
        board: &mut Services<'_>,
        core: usize,
        pc: u64,
        address: u64,
        size: u8,
        value: Option<u64>,
        published: &[FastMmioRead],
        binding_base: u64,
        published_enabled: bool,
    ) -> Result<(u64, bool), String> {
        self.with_services(board, |services, bus| {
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

    pub(super) fn fire_due(&mut self, board: &mut Services<'_>) -> Result<(), String> {
        self.with_services(board, |services, bus| {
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
    pub(super) fn synchronize_proxy(&mut self, board: &mut Timeline) -> Result<(), String> {
        board.cancel_target(Target::DomainEvent);
        self.proxy_at = None;
        synchronize_proxy(board, &self.timeline, &mut self.proxy, &mut self.proxy_at)
    }

    /// The board popped the live proxy entry.
    pub(super) fn proxy_fired(&mut self) {
        self.proxy_at = None;
    }

    fn with_services<T>(
        &mut self,
        board: &mut Services<'_>,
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
            board,
            timeline,
            deadlines,
            generations,
            pending,
            proxy,
            proxy_at,
        };
        f(&mut services, bus)
    }
}

/// Point the board's proxy target at the domain's next queued event.
///
/// Nothing changes while the live entry already fires at that time. A later
/// entry left behind by an earlier one is skipped by its stale token; an
/// earlier one is removed so it cannot end a run before anything is due.
fn synchronize_proxy(
    board: &mut Timeline,
    domain: &Timeline,
    proxy: &mut u64,
    proxy_at: &mut Option<u64>,
) -> Result<(), String> {
    let at = domain.next_event().map(|event| event.at);
    if at == *proxy_at && at.is_some() {
        return Ok(());
    }
    if proxy_at.is_some_and(|live| at.is_none_or(|at| at > live)) {
        board.cancel_target(Target::DomainEvent);
    }
    *proxy = proxy.wrapping_add(1);
    if *proxy == 0 {
        *proxy = 1;
    }
    *proxy_at = at;
    if let Some(at) = at {
        board.schedule(Target::DomainEvent, at, *proxy)?;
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
    board: &'a mut Services<'b>,
    timeline: &'a mut Timeline,
    deadlines: &'a mut [Option<u64>],
    generations: &'a mut [u64],
    pending: &'a mut Vec<PendingEffect>,
    proxy: &'a mut u64,
    proxy_at: &'a mut Option<u64>,
}

impl DomainServices<'_, '_> {
    fn sync_time(&mut self) -> Result<(), String> {
        self.timeline
            .move_to(self.board.timeline.now(), self.board.timeline.phase())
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
        synchronize_proxy(
            self.board.timeline,
            self.timeline,
            self.proxy,
            self.proxy_at,
        )
    }
}

impl Host for DomainServices<'_, '_> {
    fn now(&self) -> u64 {
        self.timeline.now()
    }

    fn request_pause(&mut self) -> Result<(), String> {
        self.board.request_pause()
    }

    fn power_off(&mut self) -> Result<(), String> {
        self.board.power_off()
    }

    fn compute_workers(&self) -> usize {
        self.board.compute_workers()
    }

    fn schedule(&mut self, device: usize, at: u64, token: u64) {
        if let Err(error) = self
            .timeline
            .schedule(Target::DeviceEvent(device), at, token)
        {
            self.board.remember(Err(error));
        }
    }

    fn set_irq(&mut self, line: u32, level: bool) {
        self.pending.push(PendingEffect::Irq { line, level });
    }

    fn pulse_irq(&mut self, line: u32) {
        self.pending.push(PendingEffect::Pulse { line });
    }

    fn raise_irq(&mut self, cpu: usize, line: u32) -> Result<(), String> {
        self.board.raise_irq(cpu, line)
    }

    fn set_core_irq(&mut self, cpu: usize, line: u32, level: bool) -> Result<(), String> {
        self.board.set_core_irq(cpu, line, level)
    }

    fn reset_core(&mut self, cpu: usize, asserted: bool) -> Result<(), String> {
        self.pending.push(PendingEffect::Reset {
            core: cpu,
            asserted,
        });
        Ok(())
    }

    fn select_memory(&mut self, decoder: usize, choice: usize) -> Result<(), String> {
        self.board.select_memory(decoder, choice)
    }

    fn ram_read(&self, address: u64, out: &mut [u8]) -> Result<(), String> {
        self.board.ram_read(address, out)
    }

    fn ram_write(&mut self, address: u64, bytes: &[u8]) -> Result<(), String> {
        self.board.ram_write(address, bytes)
    }

    fn scanout(
        &mut self,
        frame: fujimod_emulator_devices::graphics::scanout::Frame,
    ) -> Result<(), String> {
        self.board.scanout(frame)
    }

    fn output_status(&mut self, output: usize, state: Value) -> Result<(), String> {
        self.board.output_status(output, state)
    }

    fn record(&mut self, record: Record) {
        self.board.record(record)
    }

    fn log(&mut self, line: &str) {
        self.board.log(line)
    }

    fn console(&mut self, line: &str) {
        self.board.console(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::bus::Mode;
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
        let domain_reads =
            super::super::bus_fast_reads(&shared_empty, Some(&domain), 0x1000, 0x1000);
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
        assert!(domain.owns_range(0x1000, 0x1000));
    }
}
