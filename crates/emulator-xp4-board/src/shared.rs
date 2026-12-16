//! XP4 on the shared board: the caller's execution graph (processors, RAM,
//! memory windows and maps), a GICv2 at the processors' configuration base,
//! and every device the definition selects.
use super::{Definition, definition::TimerLayout, device_build, devices::Connected, memory};
use fujimod_catalog_configuration::{RunCpuBackend, RunEngine};
use fujimod_emulator::board::{
    InterruptMap, InterruptRegisters, armv7a,
    bus::{Bus, Mode},
    decoder, factory,
};
use fujimod_emulator_devices::{Cx, Device, checkpoint::Checkpoint};
use fujimod_emulator_ip_arm::gicv2;
use fujimod_emulator_xp4_io::interval_timers::IntervalTimers;
use fujimod_emulator_xp4_storage::storage::SerialFlashController;
use fujimod_emulator_xpp::timer::{self as xpp_timer, TickTimers};

/// GIC lines the XP4 board wires.
const GIC_LINES: usize = 512;
/// Performance-counter cycles per board tick of each application core.
const CYCLES_PER_TICK: u64 = 64;
/// Register window of the XP4 interval timer.
const TIMER_WINDOW: u64 = 0x50;

/// Owned SPI peers to attach by controller base, separate from serializable board inputs.
pub type OwnedSpiInputs = Vec<(u64, Box<dyn fujimod_emulator_xp4_io::spi::Input>)>;

/// Build the XP4 board as a shared session. `graph` holds the processors
/// and memory the run selected, its instruction rate per core; the
/// definition's devices join it on the board bus. `record` is the
/// definition the session reports.
pub fn build(
    graph: factory::Graph,
    definition: Definition,
    storage_image: Option<Vec<u8>>,
    card_files: Vec<(String, Vec<u8>)>,
    card_media: Vec<(usize, fujimod_emulator_devices::parts::sd_card::Card)>,
    mode: Mode,
    engine: RunEngine,
    record: serde_json::Value,
    device_space: DeviceSpace,
) -> Result<(fujimod_emulator_session::Session, Inputs), String> {
    build_with_spi_inputs(
        graph,
        definition,
        storage_image,
        card_files,
        card_media,
        mode,
        engine,
        record,
        device_space,
        Vec::new(),
    )
}

/// Build a session with caller-owned SPI peers. A peer's base must not also
/// be declared by the definition. The ordinary SPI and DMA paths own it.
pub fn build_with_spi_inputs(
    graph: factory::Graph,
    definition: Definition,
    storage_image: Option<Vec<u8>>,
    card_files: Vec<(String, Vec<u8>)>,
    card_media: Vec<(usize, fujimod_emulator_devices::parts::sd_card::Card)>,
    mode: Mode,
    engine: RunEngine,
    record: serde_json::Value,
    device_space: DeviceSpace,
    spi_inputs: OwnedSpiInputs,
) -> Result<(fujimod_emulator_session::Session, Inputs), String> {
    build_at_epoch(
        graph,
        definition,
        storage_image,
        card_files,
        card_media,
        mode,
        engine,
        record,
        device_space,
        spi_inputs,
        None,
    )
}

/// Recreate the same application board at an existing session timeline boundary.
pub fn build_at_epoch(
    mut graph: factory::Graph,
    mut definition: Definition,
    storage_image: Option<Vec<u8>>,
    card_files: Vec<(String, Vec<u8>)>,
    card_media: Vec<(usize, fujimod_emulator_devices::parts::sd_card::Card)>,
    mode: Mode,
    engine: RunEngine,
    record: serde_json::Value,
    device_space: DeviceSpace,
    spi_inputs: OwnedSpiInputs,
    epoch: Option<(u64, Vec<u64>)>,
) -> Result<(fujimod_emulator_session::Session, Inputs), String> {
    let cores = graph.processors.len();
    if cores != definition.cores || !(1..=4).contains(&cores) {
        return Err("XP4 processor wiring differs from its definition".into());
    }
    let cbar = definition
        .cbar
        .ok_or("XP4 requires an explicit configuration base")?;
    let gic_initial = definition.gic_initial.take();
    let parallel_windows = definition.parallel_windows;
    let memory = memory::allocate(
        std::mem::take(&mut definition.memory_regions),
        definition.ram_size,
    )?;
    let timer: Option<(u64, u64, Box<dyn Device>)> =
        match (definition.timer_base, definition.timer_layout.take()) {
            (Some(base), Some(TimerLayout::Xp4)) => {
                if definition
                    .timer_routes
                    .iter()
                    .any(|&(channel, _)| channel >= 8)
                {
                    return Err("Invalid XP4 interval-timer route".into());
                }
                let base = u64::from(base);
                let model = IntervalTimers::new(&definition.timer_routes);
                Some((
                    base,
                    TIMER_WINDOW,
                    Box::new(Timers {
                        base,
                        model,
                        scheduled: None,
                    }),
                ))
            }
            (Some(base), Some(TimerLayout::Xpp)) => {
                let base = u64::from(base);
                let model = TickTimers::new(&definition.timer_routes)?;
                Some((
                    base,
                    u64::from(xpp_timer::WINDOW),
                    Box::new(Timers {
                        base,
                        model,
                        scheduled: None,
                    }),
                ))
            }
            (None, None) => None,
            _ => {
                return Err(
                    "the XP4 board needs an interval timer with its window and layout".into(),
                );
            }
        };
    let cache_sizes = definition.cache_sizes;
    let bus_dram = definition
        .bus_dram_limit
        .map(|limit| (definition.ram_size as u64, limit));
    let coherence = definition.coherent_ranges.take();
    let low_alias = definition
        .xpp_boot
        .as_ref()
        .and_then(|boot| boot.low_alias.map(|rom| (rom, boot.options.decoder)));
    let dram_alias = definition.dram_alias;
    let ram_size = definition.ram_size;
    let cores = definition.cores;
    let dials = definition
        .countdown_dials
        .iter()
        .map(|dial| (dial.name.clone(), DialRoute::Countdown(dial.channel)))
        .chain(
            definition
                .adc_dials
                .iter()
                .enumerate()
                .map(|(index, dial)| (dial.name.clone(), DialRoute::Adc(index))),
        )
        .collect();
    let built = device_build::build(
        definition,
        &memory,
        storage_image,
        card_files,
        card_media,
        spi_inputs,
    )?;
    // Serial-flash execution is served by the controller's execute-in-place
    // pages, so the views the old engine mapped are not needed here.
    // The XP4 physical map is the identity on every core: each device
    // window, the timer and the GIC's distributor and CPU interface.
    let mut windows = built
        .devices
        .as_ref()
        .map(|devices| devices.guard_windows())
        .unwrap_or_default();
    let mut fixed = vec![(u64::from(cbar) + 0x1000, u64::from(cbar) + 0x3000)];
    if let Some((base, size, _)) = &timer {
        fixed.push((*base, base + size));
    }
    // A memory region a device window covers is that device's (the input
    // buffer SRAM behind the imaging model); any other overlap with memory,
    // the GIC or the interval timer refuses.
    graph.ram.retain(|ram| {
        let end = ram.base + ram.size as u64;
        !windows.iter().any(|&(lo, hi)| lo <= ram.base && end <= hi)
    });
    // Every remaining memory window is on the physical bus, for host and DMA access.
    graph.dma_mappings = graph
        .ram
        .iter()
        .map(|ram| fujimod_emulator::board::memory::BusMapping::ram(ram.base, ram.size))
        .collect();
    if let Some((rom, decoder_index)) = low_alias {
        let size = graph
            .ram
            .iter()
            .find(|region| region.base == rom)
            .ok_or("XPP low alias has no ROM backing")?
            .size;
        if size == 0 || size > ram_size || decoder_index != graph.decoders.len() {
            return Err("Invalid XPP low alias decoder".into());
        }
        if graph
            .mappings
            .iter()
            .filter(|map| map.address == 0 && map.physical == 0 && map.size == ram_size)
            .count()
            != cores
            || graph
                .dma_mappings
                .iter()
                .filter(|map| map.address == 0 && map.physical == 0 && map.size == ram_size)
                .count()
                != 1
        {
            return Err("XPP low alias requires one full DRAM mapping per processor".into());
        }
        graph
            .mappings
            .retain(|map| !(map.address == 0 && map.physical == 0 && map.size == ram_size));
        let mut initial = Vec::new();
        let mut remapped = Vec::new();
        for core in 0..cores {
            initial.push(factory::MemoryMap {
                core,
                address: 0,
                physical: rom,
                size,
                permissions: 5,
            });
            remapped.push(factory::MemoryMap {
                core,
                address: 0,
                physical: 0,
                size,
                permissions: 7,
            });
            if size < ram_size {
                graph.mappings.push(factory::MemoryMap {
                    core,
                    address: size as u64,
                    physical: size as u64,
                    size: ram_size - size,
                    permissions: 7,
                });
            }
        }
        graph.mappings.extend(initial.iter().cloned());
        graph
            .dma_mappings
            .retain(|map| !(map.address == 0 && map.physical == 0 && map.size == ram_size));
        let rom_bus = fujimod_emulator::board::memory::BusMapping {
            address: 0,
            physical: rom,
            size,
            permissions: 1,
        };
        let ram_bus = fujimod_emulator::board::memory::BusMapping {
            address: 0,
            physical: 0,
            size,
            permissions: 3,
        };
        graph.dma_mappings.push(rom_bus);
        if size < ram_size {
            graph
                .dma_mappings
                .push(fujimod_emulator::board::memory::BusMapping::ram(
                    size as u64,
                    ram_size - size,
                ));
        }
        graph.decoders.push(decoder::Decoder {
            initial: 0,
            choices: vec![
                decoder::Choice {
                    processors: initial,
                    dma: vec![rom_bus],
                },
                decoder::Choice {
                    processors: remapped,
                    dma: vec![ram_bus],
                },
            ],
        });
    }
    if let Some(alias) = dram_alias {
        let end = alias
            .checked_add(ram_size as u64)
            .ok_or("XPP DRAM alias exceeds the physical address space")?;
        if alias < ram_size as u64
            || bus_dram.is_some()
            || graph
                .ram
                .iter()
                .any(|ram| alias < ram.base + ram.size as u64 && ram.base < end)
            || windows
                .iter()
                .chain(fixed.iter())
                .any(|&(lo, hi)| alias < hi && lo < end)
        {
            return Err("XPP DRAM alias overlaps another memory or device window".into());
        }
        for core in 0..cores {
            graph.mappings.push(factory::MemoryMap {
                core,
                address: alias,
                physical: 0,
                size: ram_size,
                permissions: 7,
            });
        }
        graph
            .dma_mappings
            .push(fujimod_emulator::board::memory::BusMapping {
                address: alias,
                physical: 0,
                size: ram_size,
                permissions: 3,
            });
    }
    let memory_ranges = graph
        .ram
        .iter()
        .map(|ram| (ram.base, ram.base + ram.size as u64));
    let taken: Vec<(u64, u64)> = memory_ranges.chain(fixed.iter().copied()).collect();
    if let Some((lo, hi, a, b)) = windows.iter().find_map(|&(lo, hi)| {
        taken
            .iter()
            .find(|&&(a, b)| lo < b && a < hi)
            .map(|&(a, b)| (lo, hi, a, b))
    }) {
        return Err(format!(
            "Overlapping XP4 device window {lo:#x}..{hi:#x} and memory or interrupt controller {a:#x}..{b:#x}"
        ));
    }
    windows.extend(fixed);
    // DRAM the bus masters address above the processors' DRAM space, where
    // the physical map holds no device or memory. No processor maps it. One
    // backing holds every span; it sits above the bus limit, so it does not
    // alias the on-chip memories that share these bus addresses.
    let bus_spans = match bus_dram {
        Some((start, limit)) => {
            let occupied: Vec<(u64, u64)> = graph
                .ram
                .iter()
                .map(|ram| (ram.base, ram.base + ram.size as u64))
                .chain(windows.iter().copied())
                .collect();
            let spans = bus_dram_spans(start, limit, &occupied)?;
            let mut physical = limit;
            for &(address, end) in &spans {
                let size =
                    usize::try_from(end - address).map_err(|_| "XP4 bus DRAM exceeds the host")?;
                graph
                    .dma_mappings
                    .push(fujimod_emulator::board::memory::BusMapping {
                        address,
                        physical,
                        size,
                        permissions: 3,
                    });
                physical += size as u64;
            }
            if physical > limit {
                let size = usize::try_from(physical - limit)
                    .map_err(|_| "XP4 bus DRAM exceeds the host")?;
                graph.ram.push(factory::Ram { base: limit, size });
            }
            spans
        }
        None => Vec::new(),
    };
    if device_space == DeviceSpace::Undeclared && mode == Mode::Discovery {
        // Every page outside memory and the declared windows is hardware the
        // discovery bus has yet to learn.
        let mut used: Vec<(u64, u64)> = graph
            .ram
            .iter()
            .map(|ram| (ram.base, ram.base + ram.size as u64))
            .chain(windows.iter().copied())
            .chain(bus_spans.iter().copied())
            // Processor and bus aliases of memory, such as the XPP DRAM alias.
            .chain(
                graph
                    .mappings
                    .iter()
                    .map(|map| (map.address, map.address + map.size as u64)),
            )
            .chain(
                graph
                    .dma_mappings
                    .iter()
                    .map(|map| (map.address, map.address + map.size as u64)),
            )
            .map(|(lo, hi)| (lo & !0xfff, (hi + 0xfff) & !0xfff))
            .collect();
        used.sort_unstable();
        let mut next = 0u64;
        let mut gaps = Vec::new();
        for (lo, hi) in used.into_iter().chain([(1 << 32, 1 << 32)]) {
            if next < lo {
                gaps.push((next, lo));
            }
            next = next.max(hi);
        }
        windows.extend(gaps);
    }
    for core in 0..cores {
        for &(lo, hi) in &windows {
            let size =
                usize::try_from(hi - lo).map_err(|_| "XP4 device window exceeds the host")?;
            graph.peripherals.push(factory::Peripheral {
                core,
                address: lo,
                physical: lo,
                size,
            });
        }
    }
    let (mut devices, mut nodes, card_contacts) = match built.devices {
        Some(mut devices) => {
            let mut contacts = devices.take_card_contacts();
            let (graph, names) = devices.into_graph()?;
            let contacts = names
                .iter()
                .filter_map(|(name, id)| contacts.remove(id).map(|contact| (name.clone(), contact)))
                .collect();
            (graph, names, contacts)
        }
        None => Default::default(),
    };
    if let Some((base, size, timers)) = timer {
        let name = timers.name();
        let id = devices.register(base, size, timers)?;
        nodes.insert(name.into(), id);
    }
    // The session's GPIO bank, which pin inputs address by this name.
    if let Some(&gpio) = nodes.get("masked-gpio") {
        nodes.insert("gpio".into(), gpio);
    }
    let mut gic = gicv2::Gic::new(cores, GIC_LINES);
    if let Some(initial) = gic_initial {
        initial.apply(&mut gic, cores)?;
    }
    let interrupts = InterruptMap {
        gic: Box::new(gic),
        cores,
        registers: InterruptRegisters::GicV2 {
            distributor: u64::from(cbar) + 0x1000,
            cpu_interface: u64::from(cbar) + 0x2000,
        },
    };
    let mut factory_options = factory::Options::new(engine).with_coherent_ranges(coherence);
    if let Some((tick, instructions)) = epoch {
        factory_options = factory_options.with_epoch(tick, instructions);
    }
    if let Some(ticks) = parallel_windows
        && graph.supports_parallel_windows()
    {
        factory_options = factory_options.with_parallel_windows(ticks)?;
    }
    let mut board = graph.build(
        factory_options,
        Bus::from_graph(mode, devices)?.shared,
        Some(interrupts),
    )?;
    for core in 0..cores {
        board.configure_armv7a(
            core,
            armv7a::Config {
                mpidr: 0x8000_0000 | core as u32,
                configuration_base: cbar,
                cycles_per_tick: CYCLES_PER_TICK,
                cache_sizes,
            },
        )?;
    }
    let session = fujimod_emulator_session::Session {
        definition: record,
        board,
        controls: None,
        contact_driver: None,
        initial_positions: Default::default(),
        resources: fujimod_emulator_exr2_resources::Resources::default(),
        nodes,
        contacts: card_contacts,
        power_cycle: None,
        window_action: None,
        recording_frames: Default::default(),
    };
    Ok((
        session,
        Inputs {
            dials,
            aperture_ring: built.aperture_ring,
        },
    ))
}

/// Build the XP4 board from its definition alone: its cores start from
/// `initial_registers`, DRAM from address 0 and each declared memory region
/// are mapped identically on every core, and each core runs the definition's
/// instruction rate. A discovery definition builds a discovery-mode bus.
pub fn from_definition(
    definition: Definition,
    storage_image: Option<Vec<u8>>,
    card_files: Vec<(String, Vec<u8>)>,
    card_media: Vec<(usize, fujimod_emulator_devices::parts::sd_card::Card)>,
    engine: RunEngine,
) -> Result<(fujimod_emulator_session::Session, Inputs), String> {
    from_definition_with_spi_inputs(
        definition,
        storage_image,
        card_files,
        card_media,
        engine,
        Vec::new(),
    )
}

/// Build a bare-definition session with caller-owned SPI peers.
pub fn from_definition_with_spi_inputs(
    definition: Definition,
    storage_image: Option<Vec<u8>>,
    card_files: Vec<(String, Vec<u8>)>,
    card_media: Vec<(usize, fujimod_emulator_devices::parts::sd_card::Card)>,
    engine: RunEngine,
    spi_inputs: OwnedSpiInputs,
) -> Result<(fujimod_emulator_session::Session, Inputs), String> {
    let cores = definition.cores;
    if definition.initial_registers.len() > cores {
        return Err("XP4 initial registers name more cores than the definition".into());
    }
    let mut memory = vec![(0, definition.ram_size, 7)];
    memory.extend(
        definition
            .memory_regions
            .iter()
            .map(|r| (r.base, r.size, r.permissions)),
    );
    let cpu_backend = definition.cpu_backend.unwrap_or_else(|| {
        if factory::dynarmic_available()
            && engine == RunEngine::Unicorn
            && !definition.discovery
            && definition.coherent_ranges.is_none()
        {
            RunCpuBackend::Dynarmic
        } else {
            RunCpuBackend::Unicorn
        }
    });
    let graph = factory::Graph {
        processors: (0..cores)
            .map(|core| factory::Processor {
                cpu_backend,
                model: fujimod_emulator_cpu::Model::CortexA7,
                registers: definition
                    .initial_registers
                    .get(core)
                    .cloned()
                    .unwrap_or_default(),
                released: true,
                parked_until_sgi: false,
                mprofile: None,
                rprofile: None,
            })
            .collect(),
        ram: memory
            .iter()
            .map(|&(base, size, _)| factory::Ram { base, size })
            .collect(),
        dma_mappings: Vec::new(),
        decoders: Vec::new(),
        mappings: (0..cores)
            .flat_map(|core| {
                memory
                    .iter()
                    .map(move |&(address, size, permissions)| factory::MemoryMap {
                        core,
                        address,
                        physical: address,
                        size,
                        permissions,
                    })
            })
            .collect(),
        peripherals: Vec::new(),
        instructions_per_tick: fujimod_emulator_cpu::timeline::Ratio::new(
            definition.instructions_per_tick.0,
            definition.instructions_per_tick.1,
        )?,
    };
    let mode = if definition.discovery {
        Mode::Discovery
    } else {
        Mode::Strict
    };
    let record =
        serde_json::json!({"cores": cores, "ram_size": definition.ram_size, "mode": mode.name()});
    build_with_spi_inputs(
        graph,
        definition,
        storage_image,
        card_files,
        card_media,
        mode,
        engine,
        record,
        DeviceSpace::Undeclared,
        spi_inputs,
    )
}

/// The whole pages of `[start, limit)` outside every `occupied` range, in
/// address order.
fn bus_dram_spans(
    start: u64,
    limit: u64,
    occupied: &[(u64, u64)],
) -> Result<Vec<(u64, u64)>, String> {
    if limit <= start || !start.is_multiple_of(0x1000) || !limit.is_multiple_of(0x1000) {
        return Err(format!(
            "XP4 bus DRAM limit {limit:#x} must be page-aligned and above the DRAM size {start:#x}"
        ));
    }
    let mut taken: Vec<(u64, u64)> = occupied
        .iter()
        .filter(|&&(lo, hi)| lo < limit && start < hi)
        .map(|&(lo, hi)| (lo & !0xfff, hi.saturating_add(0xfff) & !0xfff))
        .collect();
    taken.sort_unstable();
    let mut spans = Vec::new();
    let mut next = start;
    for (lo, hi) in taken.into_iter().chain([(limit, limit)]) {
        if next < lo.min(limit) {
            spans.push((next, lo.min(limit)));
        }
        next = next.max(hi);
    }
    Ok(spans)
}

/// Whether the board's processor blocks are declared. A bare definition
/// declares only its devices, so in discovery every other address is
/// undeclared hardware; a catalog board maps only its blocks.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DeviceSpace {
    Declared,
    Undeclared,
}

/// A timer register model: the XP4 interval timer or the X-Processor Pro
/// tick timer. Each channel pulses its routed line.
trait TimerModel: Clone + serde::Serialize + serde::de::DeserializeOwned + Send + 'static {
    const NAME: &'static str;
    fn access(
        &mut self,
        now: u64,
        offset: u32,
        size: u32,
        write: bool,
        value: u32,
    ) -> Result<u32, String>;
    fn count_expiry(&self, _offset: u64, _size: u8) -> Option<Option<u64>> {
        None
    }
    fn read_count(&self, _offset: u64, _size: u8, _now: u64) -> Option<u64> {
        None
    }
    fn tick(&mut self, now: u64) -> Vec<usize>;
    fn next_event_tick(&self, now: u64) -> Option<u64>;
    fn save(&self) -> serde_json::Value;
    fn restore(&mut self, value: &serde_json::Value) -> Result<(), String>;
}
fn interval_count_channel(offset: u64, size: u8) -> Option<usize> {
    (size == 4 && (0x10..0x50).contains(&offset) && offset.is_multiple_of(8))
        .then(|| ((offset - 0x10) / 8) as usize)
}
impl TimerModel for IntervalTimers {
    const NAME: &'static str = "xp4-interval-timers";
    fn access(
        &mut self,
        now: u64,
        offset: u32,
        size: u32,
        write: bool,
        value: u32,
    ) -> Result<u32, String> {
        IntervalTimers::access(self, now, offset, size, write, value)
    }
    fn count_expiry(&self, offset: u64, size: u8) -> Option<Option<u64>> {
        IntervalTimers::count_expiry(self, interval_count_channel(offset, size)?)
    }
    fn read_count(&self, offset: u64, size: u8, now: u64) -> Option<u64> {
        self.count_at(interval_count_channel(offset, size)?, now)
            .map(u64::from)
    }
    fn tick(&mut self, now: u64) -> Vec<usize> {
        IntervalTimers::tick(self, now)
    }
    fn next_event_tick(&self, now: u64) -> Option<u64> {
        IntervalTimers::next_event_tick(self, now)
    }
    fn save(&self) -> serde_json::Value {
        IntervalTimers::save(self)
    }
    fn restore(&mut self, value: &serde_json::Value) -> Result<(), String> {
        IntervalTimers::restore(self, value)
    }
}
impl TimerModel for TickTimers {
    const NAME: &'static str = "xpp-tick-timers";
    fn access(
        &mut self,
        now: u64,
        offset: u32,
        size: u32,
        write: bool,
        value: u32,
    ) -> Result<u32, String> {
        TickTimers::access(self, now, offset, size, write, value)
    }
    fn tick(&mut self, now: u64) -> Vec<usize> {
        TickTimers::tick(self, now)
    }
    fn next_event_tick(&self, now: u64) -> Option<u64> {
        TickTimers::next_event_tick(self, now)
    }
    fn save(&self) -> serde_json::Value {
        TickTimers::save(self)
    }
    fn restore(&mut self, value: &serde_json::Value) -> Result<(), String> {
        TickTimers::restore(self, value)
    }
}

struct Timers<M> {
    base: u64,
    model: M,
    // Earliest pending event; later expiries wait for it to re-arm.
    scheduled: Option<u64>,
}
impl<M: TimerModel> Timers<M> {
    fn schedule(&mut self, cx: &mut Cx<'_>) {
        let now = cx.now();
        if self.scheduled.is_some_and(|at| at <= now) {
            self.scheduled = None;
        }
        if let Some(t) = self.model.next_event_tick(now)
            && self.scheduled.is_none_or(|at| t < at)
        {
            cx.schedule(t, 0);
            self.scheduled = Some(t);
        }
    }
    fn access(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, write: bool, value: u64) -> u64 {
        self.advance(cx);
        let result = self.model.access(
            cx.now(),
            (address - self.base) as u32,
            size.into(),
            write,
            value as u32,
        );
        if write {
            self.schedule(cx);
        }
        result.map(u64::from).unwrap_or_else(|error| {
            cx.fail(error);
            0
        })
    }
}
impl<M: TimerModel> Device for Timers<M> {
    fn name(&self) -> &'static str {
        M::NAME
    }
    fn future_deadline_is_stable(&self) -> bool {
        true
    }
    fn projected_value_until(
        &self,
        address: u64,
        size: u8,
    ) -> Option<fujimod_emulator_devices::bus::ReadValidity> {
        let countdown_expiry = self
            .model
            .count_expiry(address.checked_sub(self.base)?, size)?;
        Some(fujimod_emulator_devices::bus::ReadValidity {
            before: self.scheduled?.min(countdown_expiry.unwrap_or(u64::MAX)),
            countdown_expiry,
        })
    }
    fn read_without_advance(&self, address: u64, size: u8, now: u64) -> Option<u64> {
        if self.scheduled.is_none_or(|expiry| now >= expiry) {
            return None;
        }
        self.model
            .read_count(address.checked_sub(self.base)?, size, now)
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        self.access(cx, address, size, false, 0)
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        self.access(cx, address, size, true, value);
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        if self.scheduled.is_some_and(|at| cx.now() < at) {
            return;
        }
        for irq in self.model.tick(cx.now()) {
            cx.pulse_irq(irq as u32);
        }
        self.schedule(cx);
    }
    fn event(&mut self, cx: &mut Cx<'_>, _: u64) {
        self.advance(cx);
    }
    fn next_deadline(&self, now: u64) -> Option<u64> {
        self.model.next_event_tick(now)
    }
    fn save(&self) -> serde_json::Value {
        self.model.save()
    }
    fn restore(&mut self, value: &serde_json::Value) -> Result<(), String> {
        self.scheduled = None;
        self.model.restore(value)
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode(self.name(), &(&self.model, self.scheduled))
    }
    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        if !saved.children().is_empty() || !saved.blobs().is_empty() {
            return Err("Timer checkpoint has unexpected parts".into());
        }
        let (model, _): (M, Option<u64>) = saved.decode(self.name())?;
        self.model.clone().restore(&model.save())
    }
    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        self.validate_checkpoint(saved)?;
        (self.model, self.scheduled) = saved.decode(self.name())?;
        Ok(())
    }
    fn fingerprint(&self) -> Result<serde_json::Value, String> {
        Ok(self.checkpoint()?.state())
    }
}

/// The node of the board's serial-flash controller.
fn serial_flash(session: &fujimod_emulator_session::Session) -> Result<usize, String> {
    session
        .node("xp4-serial-flash")
        .map_err(|_| "Board has no XP4 NOR".to_string())
}

pub fn spi_node_name(base: u64) -> &'static str {
    fujimod_emulator_xp4_io::spi::Spi::device_name(base)
}

/// Attach the body-declared supply to the serial controller's peer before execution.
pub fn attach_power_supply(
    session: &mut fujimod_emulator_session::Session,
    name: String,
    controller: u64,
    wiring: fujimod_emulator_devices::power_supply::SerialHold,
    retained: Option<&[u8]>,
) -> Result<(), String> {
    let node = session.node(spi_node_name(controller))?;
    let supply = session
        .board
        .edit_device::<Connected<fujimod_emulator_xp4_io::spi::Spi>, _>(node, |spi| {
            spi.0
                .lock()
                .map_err(|_| "XP4 SPI lock poisoned")?
                .connect_supply(wiring, retained)
        })?;
    session.resources.register_power_supply(name, supply)
}

/// Completed NOR contents, without controller or processor state.
pub fn nor_medium(session: &fujimod_emulator_session::Session) -> Result<Vec<u8>, String> {
    session
        .board
        .with_device::<Connected<SerialFlashController>, _>(serial_flash(session)?, |flash| {
            flash
                .0
                .lock()
                .map_err(|_| "NOR controller lock poisoned")?
                .nor_medium()
        })?
}

/// Move a declared input word of the XP4 serial part that owns it mid-run, as
/// a user moves a switch (X-T3 5.11: power-peer word 0, bit 10 is the power
/// switch); a word no serial part declares refuses.
pub fn set_power_input(
    session: &mut fujimod_emulator_session::Session,
    register: u8,
    value: u16,
) -> Result<(), String> {
    let mut spis: Vec<usize> = session
        .nodes
        .iter()
        .filter(|(name, _)| name.starts_with("xp4-spi"))
        .map(|(_, &id)| id)
        .collect();
    spis.sort_unstable();
    spis.dedup();
    for node in spis {
        let moved = session
            .board
            .with_device_inputs::<Connected<fujimod_emulator_xp4_io::spi::Spi>, _>(
                node,
                |spi, _| {
                    spi.0
                        .lock()
                        .map_err(|_| "XP4 SPI lock poisoned")?
                        .set_input(register, value)
                },
            )?;
        if moved {
            return Ok(());
        }
    }
    Err(format!("No XP4 serial part declares input word {register}"))
}

/// Snapshot the 16-byte battery-backed profile header (registers 48..=55) from
/// the XP4 power controller so a cold power cycle preserves the active NOR
/// settings journal pointer.
pub fn power_profile_header(
    session: &fujimod_emulator_session::Session,
) -> Result<Option<[u8; 16]>, String> {
    let mut spis: Vec<usize> = session
        .nodes
        .iter()
        .filter(|(name, _)| name.starts_with("xp4-spi"))
        .map(|(_, &id)| id)
        .collect();
    spis.sort_unstable();
    spis.dedup();
    for node in spis {
        let header = session
            .board
            .with_device::<Connected<fujimod_emulator_xp4_io::spi::Spi>, _>(node, |spi| {
                Ok::<_, String>(
                    spi.0
                        .lock()
                        .map_err(|_| "XP4 SPI lock poisoned")?
                        .retained_profile_header(),
                )
            })??;
        if header.is_some() {
            return Ok(header);
        }
    }
    Ok(None)
}

/// Reset NOR program observation, refusing unsettled commands.
pub fn reset_nor_program_coverage(
    session: &mut fujimod_emulator_session::Session,
) -> Result<(), String> {
    let node = serial_flash(session)?;
    session
        .board
        .edit_device::<Connected<SerialFlashController>, _>(node, |flash| {
            flash
                .0
                .lock()
                .map_err(|_| "NOR controller lock poisoned")?
                .reset_nor_program_coverage()
        })
}

/// A copy of the medium in the `host`th SD card slot, in node order.
pub fn card_medium(
    session: &fujimod_emulator_session::Session,
    host: usize,
) -> Result<fujimod_emulator_devices::parts::sd_card::Card, String> {
    let mut nodes: Vec<(&String, &usize)> = session.nodes.iter().collect();
    nodes.sort_by_key(|&(_, id)| *id);
    nodes.dedup_by_key(|(_, id)| **id);
    nodes
        .into_iter()
        .filter_map(|(name, _)| session.card_medium(name).ok())
        .nth(host)
        .ok_or_else(|| "No SD card slot with that index".into())
}

/// External XP4 inputs the shared session's generic inputs do not name: the
/// command dials, the lens aperture ring, the USB cable with its condition
/// strap and the DWC3 host transactions, single ADC channels, GPIO pins and
/// the touch panel.
pub struct Inputs {
    /// Where each named command dial's edges go.
    dials: std::collections::BTreeMap<String, DialRoute>,
    aperture_ring: Option<fujimod_emulator_xp4_io::lens_link::LensLink>,
}

/// The model that takes a command dial's edges.
#[derive(Clone, Copy)]
enum DialRoute {
    /// Count inputs of a countdown-timer channel.
    Countdown(usize),
    /// Two ADC channels: the index among the ADC's wired dials.
    Adc(usize),
}

type Dwc3 = Connected<fujimod_emulator_ip::usb::dwc3::Dwc3>;
type Session = fujimod_emulator_session::Session;

impl Inputs {
    /// Move the mounted lens's aperture ring (0 for Auto, 1 and above for manual stops).
    pub fn set_lens_aperture_ring(&self, ring: u16) -> Result<(), String> {
        self.aperture_ring
            .as_ref()
            .ok_or("Board has no XP4 lens link")?
            .set_aperture_ring(ring)
    }

    /// Queue `edges` detent edges on a named command dial.
    pub fn turn_dial(&self, session: &mut Session, name: &str, edges: i32) -> Result<(), String> {
        match *self
            .dials
            .get(name)
            .ok_or_else(|| format!("No XP4 command dial named {name}"))?
        {
            DialRoute::Countdown(channel) => turn_countdown_dial(session, channel, edges),
            DialRoute::Adc(index) => turn_adc_dial(session, index, edges),
        }
    }
    /// Set one external ADC channel (XP4 ADC or X-Processor Pro converter).
    pub fn set_adc_input(
        &self,
        session: &mut Session,
        channel: usize,
        sample: u16,
    ) -> Result<(), String> {
        use fujimod_emulator_devices::capability::AnalogInputs;
        let node = session
            .node("xp4-adc")
            .or_else(|_| session.node("xpp-adc"))
            .map_err(|_| "XP4 ADC inputs are not wired")?;
        session
            .board
            .edit_capability::<dyn AnalogInputs, _>(node, |adc| adc.set_sample(channel, sample))
    }
    /// Drive one external GPIO pin.
    pub fn set_gpio_input(
        &self,
        session: &mut Session,
        port: usize,
        pin: usize,
        high: bool,
    ) -> Result<(), String> {
        use fujimod_emulator_ip::socionext::gpio::Gpio;
        let node = session.node("gpio")?;
        session
            .board
            .with_device_inputs::<Gpio, _>(node, |gpio, _| gpio.set_input(port, pin, high))
    }
    /// Plug or unplug the USB cable: the condition strap the stock USB task
    /// reads and the DWC3 data lines change together.
    pub fn set_usb_connected(&self, session: &mut Session, connected: bool) -> Result<(), String> {
        use fujimod_emulator_xp4_io::usb_condition::UsbCondition;
        if let Ok(node) = session.node("xp4-usb-condition") {
            session
                .board
                .with_device_inputs::<UsbCondition, _>(node, |strap, _| {
                    strap
                        .presence()
                        .store(connected, std::sync::atomic::Ordering::SeqCst);
                    Ok(())
                })?;
        }
        self.with_usb(session, |usb, now| usb.link(now, connected))
    }
    pub fn usb_bus_reset(&self, session: &mut Session) -> Result<(), String> {
        self.with_usb(session, |usb, now| usb.bus_reset(now))
    }
    /// Queue one host transaction on a DWC3 physical endpoint; returns its id.
    pub fn usb_transaction(
        &self,
        session: &mut Session,
        endpoint: usize,
        setup: bool,
        out: Option<Vec<u8>>,
    ) -> Result<u64, String> {
        self.with_usb(session, |usb, now| {
            usb.transaction(now, endpoint, setup, out)
        })
    }
    pub fn usb_reply(
        &self,
        session: &Session,
        id: u64,
    ) -> Result<Option<fujimod_emulator_ip::usb::dwc3::Reply>, String> {
        let node = session.node("dwc3").map_err(|_| "DWC3 is not wired")?;
        session
            .board
            .with_device::<Dwc3, _>(node, |usb| usb.0.lock().unwrap().reply(id).cloned())
    }
    pub fn usb_consume_reply(&self, session: &mut Session, id: u64) -> Result<(), String> {
        self.with_usb(session, |usb, _| usb.consume_reply(id))
    }
    fn with_usb<R>(
        &self,
        session: &mut Session,
        f: impl FnOnce(&mut fujimod_emulator_ip::usb::dwc3::Dwc3, u64) -> Result<R, String>,
    ) -> Result<R, String> {
        let node = session.node("dwc3").map_err(|_| "DWC3 is not wired")?;
        session
            .board
            .with_device_inputs::<Dwc3, _>(node, |usb, now| f(&mut usb.0.lock().unwrap(), now))
    }
}

/// Queue `edges` detent edges on the command dial wired to a countdown-timer
/// channel.
pub fn turn_countdown_dial(
    session: &mut Session,
    channel: usize,
    edges: i32,
) -> Result<(), String> {
    use fujimod_emulator_xp4_io::countdown_timers::CountdownTimers;
    let node = session.node("xp4-countdown-timers")?;
    session
        .board
        .with_device_inputs::<CountdownTimers, _>(node, |timers, now| {
            timers
                .dial_input(channel)
                .ok_or("Unwired XP4 countdown dial")?
                .queue_edges(now, edges)
        })
}

/// Queue `edges` quadrature edges on the `index`th command dial wired to ADC channels.
pub fn turn_adc_dial(session: &mut Session, index: usize, edges: i32) -> Result<(), String> {
    use fujimod_emulator_xp4_io::adc::Adc;
    let node = session.node("xp4-adc")?;
    session
        .board
        .with_device_inputs::<Connected<Adc>, _>(node, |adc, now| {
            adc.0
                .lock()
                .map_err(|_| "XP4 ADC lock poisoned")?
                .dial_input(index)
                .ok_or("Unwired XP4 ADC dial")?
                .queue_edges(now, edges)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::{TestHost, write};

    /// The X-T4's DRAM above its 0xf0000000 processor space reaches the bus
    /// around the flash window, the device pages and the on-chip memories;
    /// partly covered pages stay with the device.
    #[test]
    fn bus_dram_spans_skip_every_device_and_memory_page() {
        let occupied = [
            (0, 0xf000_0000),
            (0xf000_0000, 0xf800_0000),
            (0xfa00_0010, 0xfa00_0020),
            (0xff50_0000, 0xff50_5000),
            (0xffff_1000, 0xffff_3000),
            (0x1_2000_0000, 0x1_3000_0000),
        ];
        let spans = bus_dram_spans(0xf000_0000, 0x1_0000_0000, &occupied).unwrap();
        assert_eq!(
            spans,
            [
                (0xf800_0000, 0xfa00_0000),
                (0xfa00_1000, 0xff50_0000),
                (0xff50_5000, 0xffff_1000),
                (0xffff_3000, 0x1_0000_0000),
            ]
        );
        assert!(
            spans
                .iter()
                .any(|&(lo, hi)| lo <= 0xfc1f_6000 && 0xfdac_2000 <= hi)
        );
        assert_eq!(bus_dram_spans(0x1000, 0x8000, &[(0, 0x10000)]).unwrap(), []);
        for (start, limit) in [(0x2000, 0x2000), (0x2000, 0x1000), (0x2000, 0x3004)] {
            assert!(bus_dram_spans(start, limit, &[]).is_err());
        }
    }

    #[test]
    fn interval_count_read_without_advance_preserves_state_until_expiry() {
        let mut timers = Timers {
            base: 0x1000,
            model: IntervalTimers::new(&[(0, 48)]),
            scheduled: None,
        };
        let mut host = TestHost::new();
        let base = timers.base;
        let count = base + 0x10;
        assert_eq!(timers.read_without_advance(count, 4, 0), None);
        write(&mut timers, &mut host, count, 9);
        write(&mut timers, &mut host, base + 0x14, 9);
        write(&mut timers, &mut host, base, 0x10001);
        let expiry = timers.scheduled.unwrap();
        let validity = timers.projected_value_until(count, 4).unwrap();
        assert_eq!(validity.before, expiry);
        assert_eq!(validity.countdown_expiry, Some(expiry));
        assert!(timers.projected_value_until(count + 4, 4).is_none());
        let before = timers.checkpoint().unwrap().state();
        for (now, value) in [(0, 9), (3, 6), (expiry - 1, 0)] {
            host.now = now;
            assert_eq!(timers.read_without_advance(count, 4, now), Some(value));
            assert_eq!(timers.read(&mut host.cx(), count, 4), value);
            assert_eq!(timers.checkpoint().unwrap().state(), before);
        }
        assert_eq!(timers.read_without_advance(count + 4, 4, 0), None);
        assert_eq!(timers.read_without_advance(count, 2, 0), None);
        assert_eq!(timers.read_without_advance(count, 4, expiry), None);
        assert_eq!(timers.read_without_advance(base - 4, 4, 0), None);
    }
}
