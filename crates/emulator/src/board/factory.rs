//! Checked construction and memory ownership for every execution backend.
use super::{Board, InterruptMap, bus::Bus, domain::DomainAttachment, set, windows::WindowTicks};
use fujimod_catalog_configuration::{RunCpuBackend, RunEngine};
use fujimod_emulator_cpu::{Cpu, Model, Register, memory::Backing, timeline::Ratio};
use fujimod_emulator_cpu_unicorn::Library;
use fujimod_emulator_cpu_unicorn::aprofile::{CoherenceDomain, CoherenceOptions};
use std::num::NonZeroU64;
use std::ptr::NonNull;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Processor {
    pub model: Model,
    #[serde(default)]
    pub cpu_backend: RunCpuBackend,
    pub registers: Vec<(Register, u64)>,
    pub released: bool,
    #[serde(default)]
    pub parked_until_sgi: bool,
    pub mprofile: Option<super::mprofile::Config>,
    pub rprofile: Option<fujimod_emulator_cpu_unicorn::rprofile::core::Options>,
}
impl Processor {
    fn uses_unicorn(&self, engine: RunEngine) -> bool {
        self.cpu_backend == RunCpuBackend::Unicorn
            && (engine == RunEngine::Unicorn || self.model != Model::ArmV8A)
    }

    /// Smallest page the processor backend maps.
    pub fn mapping_granule(&self) -> u64 {
        if self.model == Model::ArmV8A {
            0x4000
        } else {
            0x1000
        }
    }
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ram {
    pub base: u64,
    pub size: usize,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryMap {
    pub core: usize,
    pub address: u64,
    pub physical: u64,
    pub size: usize,
    pub permissions: u32,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Peripheral {
    pub core: usize,
    pub address: u64,
    pub physical: u64,
    pub size: usize,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Graph {
    pub processors: Vec<Processor>,
    pub ram: Vec<Ram>,
    pub dma_mappings: Vec<super::memory::BusMapping>,
    pub decoders: Vec<super::decoder::Decoder>,
    pub mappings: Vec<MemoryMap>,
    pub peripherals: Vec<Peripheral>,
    pub instructions_per_tick: Ratio,
}
/// Host code cache per processor. An X70 walkthrough keeps about 63 MiB of
/// translated code in use. At 64 MiB the cache still filled and flushed, while
/// 128 MiB holds that working set about twice over. On native hosts this buffer
/// is a reservation whose pages are committed only as code is generated.
pub const TRANSLATION_CACHE_BYTES: u32 = 128 << 20;

/// An alternate AArch64 engine for EL3 startup when the requested engine starts at EL1.
pub fn aarch64_el3_bootstrap(engine: RunEngine) -> Option<RunEngine> {
    match engine {
        RunEngine::Hypervisor => Some(RunEngine::Unicorn),
        RunEngine::Unicorn => None,
    }
}

/// Explicit execution choices for one board, retained by its run definition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ExecutionOptions {
    pub unicorn_workers: bool,
    pub poll_loops: bool,
}
impl Default for ExecutionOptions {
    fn default() -> Self {
        Self {
            unicorn_workers: false,
            poll_loops: true,
        }
    }
}

pub struct Options {
    pub engine: RunEngine,
    translation_cache_size_bytes: Option<u32>,
    epoch: Option<(u64, Vec<u64>)>,
    ram_fill: Option<u8>,
    coherence: Option<CoherenceOptions>,
    execution_options: ExecutionOptions,
    mprofile_domain_worker: bool,
    parallel_window_ticks: Option<WindowTicks>,
    dynarmic_a64: bool,
}

impl Options {
    pub fn new(engine: RunEngine) -> Self {
        Self {
            engine,
            translation_cache_size_bytes: None,
            epoch: None,
            ram_fill: None,
            coherence: None,
            execution_options: ExecutionOptions::default(),
            mprofile_domain_worker: false,
            parallel_window_ticks: None,
            dynarmic_a64: false,
        }
    }

    /// Use the A64 engine for fixed Interactive windows.
    pub fn with_dynarmic_a64(mut self) -> Result<Self, String> {
        if !dynarmic_a64_available() {
            return Err(
                "Dynarmic A64 requires an ARM64 Linux or macOS build with A64 support".into(),
            );
        }
        if self.parallel_window_ticks.is_none()
            || self.engine != RunEngine::Unicorn
            || self.coherence.is_some()
        {
            return Err("Dynarmic A64 requires fixed windows with coherent RAM".into());
        }
        self.dynarmic_a64 = true;
        Ok(self)
    }

    /// Initialize declared physical memory before boot images are loaded.
    pub fn with_ram_fill(mut self, byte: u8) -> Self {
        self.ram_fill = Some(byte);
        self
    }

    /// Model writeback and invalidation over the declared device-visible RAM.
    pub fn with_coherent_ranges(mut self, coherence: Option<CoherenceOptions>) -> Self {
        self.coherence = coherence;
        self
    }

    /// Start fresh devices and processors on a continuing virtual timeline.
    pub fn with_epoch(mut self, tick: u64, previous_instructions: Vec<u64>) -> Self {
        self.epoch = Some((tick, previous_instructions));
        self
    }

    /// Set a smaller cache for focused tests.
    pub fn with_translation_cache_size_bytes(mut self, bytes: u32) -> Self {
        self.translation_cache_size_bytes = Some(bytes);
        self
    }

    /// Provision thread-owned processors for fixed Interactive windows.
    pub fn with_parallel_windows(self, ticks: u64) -> Result<Self, String> {
        self.with_parallel_window_widths(ticks, ticks)
    }

    /// Allow a wider window when at most one A-profile core is runnable, no
    /// software interrupt is live, and no core is held for a startup SGI.
    pub fn with_parallel_window_widths(self, ticks: u64, parked: u64) -> Result<Self, String> {
        self.with_parallel_window_timing(ticks, parked, NonZeroU64::MIN)
    }

    /// Also set the native progress scale for the wider parked-peer windows.
    pub fn with_parallel_window_timing(
        mut self,
        ticks: u64,
        parked: u64,
        parked_native_time_scale: NonZeroU64,
    ) -> Result<Self, String> {
        if ticks == 0 {
            return Err("parallel window width must be positive".into());
        }
        if parked < ticks {
            return Err("parked window width must cover the standard window".into());
        }
        self.parallel_window_ticks = Some(WindowTicks {
            standard: ticks,
            parked,
            parked_native_time_scale,
            #[cfg(not(target_os = "emscripten"))]
            overlap_settlement: false,
        });
        Ok(self)
    }

    /// Permit eligible native workers to start before the previous window settles.
    #[cfg(not(target_os = "emscripten"))]
    pub fn with_overlapping_settlement(mut self, enabled: bool) -> Self {
        if let Some(windows) = &mut self.parallel_window_ticks {
            windows.overlap_settlement = enabled;
        }
        self
    }

    /// Select explicit worker and instruction-proven polling choices.
    pub fn with_execution_options(mut self, options: ExecutionOptions) -> Self {
        self.execution_options = options;
        self
    }

    /// Run a Unicorn XP5 board's cores on worker threads in concurrent windows.
    pub fn with_unicorn_workers(mut self, on: bool) -> Self {
        self.execution_options.unicorn_workers = on;
        self
    }

    /// Construct the M-profile processor on a thread that can own its devices.
    pub fn with_mprofile_domain_worker(mut self, on: bool) -> Self {
        self.mprofile_domain_worker = on;
        self
    }
}

/// Browser code cache per processor. Emscripten serves it from Wasm heap that
/// is committed when allocated and never returned, and a phone tab is killed
/// once its memory passes a limit far below a desktop's. Before the 128 MiB
/// native size the browser ran with 16 MiB per processor; two X70 processors at
/// 128 MiB grew the tab by 224 MiB and iPhone Safari killed it after boot.
const BROWSER_TRANSLATION_CACHE_BYTES: u32 = 32 << 20;
const BROWSER_TRANSLATION_CACHE_HEADROOM_BYTES: u64 = 64 << 20;

/// Refuse construction when the remaining Emscripten heap cannot hold every
/// processor's browser cache plus headroom.
pub fn browser_translation_cache_size_bytes(
    remaining_heap_bytes: u64,
    processors: usize,
) -> Result<u32, String> {
    if processors == 0 {
        return Err("browser translation cache sizing requires a processor".into());
    }
    let required = u64::from(BROWSER_TRANSLATION_CACHE_BYTES)
        .checked_mul(processors as u64)
        .and_then(|total| total.checked_add(BROWSER_TRANSLATION_CACHE_HEADROOM_BYTES))
        .ok_or("browser translation cache size overflows")?;
    if remaining_heap_bytes < required {
        return Err(format!(
            "browser heap cannot fit the 32 MiB translation cache for each of {processors} processors plus 64 MiB of headroom"
        ));
    }
    Ok(BROWSER_TRANSLATION_CACHE_BYTES)
}

pub fn translation_cache_size_bytes(processors: usize) -> Result<u32, String> {
    if processors == 0 {
        return Ok(TRANSLATION_CACHE_BYTES);
    }
    #[cfg(target_os = "emscripten")]
    {
        browser_translation_cache_size_bytes(
            fujimod_emulator_cpu_unicorn::remaining_heap_bytes()?,
            processors,
        )
    }
    #[cfg(not(target_os = "emscripten"))]
    {
        let _ = processors;
        Ok(TRANSLATION_CACHE_BYTES)
    }
}
/// Reject configurations whose selected engine cannot run the requested processors.
pub fn validate_engine(
    engine: RunEngine,
    models: impl IntoIterator<Item = Model>,
) -> Result<(), String> {
    if engine == RunEngine::Hypervisor
        && models
            .into_iter()
            .any(|model| !matches!(model, Model::ArmV8A | Model::CortexM4))
    {
        return Err("Hypervisor boards support AArch64 cores and Cortex-M4 companions".into());
    }
    Ok(())
}

pub(super) struct Engines {
    #[cfg(any(
        all(target_arch = "x86_64", target_os = "linux", feature = "dynarmic"),
        all(
            target_arch = "aarch64",
            any(
                all(target_os = "linux", feature = "dynarmic"),
                all(target_os = "macos", feature = "dynarmic-a64")
            )
        )
    ))]
    a64_cluster: Option<fujimod_emulator_cpu_dynarmic::a64::Cluster>,
    unicorn: Option<Library>,
    #[cfg(not(target_os = "emscripten"))]
    unicorn_workers: bool,
    #[cfg(feature = "dynarmic")]
    sole_code_translator: bool,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    hypervisor: Option<fujimod_emulator_cpu_hvf::Vm>,
}

/// Whether the M-profile companion runs on its own native worker thread.
///
/// Only the Unicorn engine can use it. Under the Hypervisor engine the AArch64
/// cores are native VMs driven from the owner thread, so moving the M-profile
/// core to a worker turns every cohort handoff into a thread hop while the
/// owner can no longer do useful work in the same window: measured on an Apple
/// Silicon host, the worker arrangement took 139.7k interactive windows against
/// 31.7k inlined, with a 641 us mean window instead of 184 us.
///
/// On the Unicorn engine workers are opt-in, through
/// [`Options::with_unicorn_workers`]. Their
/// concurrent cohort windows let cores drift up to a whole window apart, so a
/// lagging core reads devices at a peer's time: on xt5-431 the M4 is never
/// released. Concurrency is also not a measured win yet: below four hardware
/// threads the workers thrash their futexes. Serialized slices stay the default
/// until a measurement shows otherwise.
fn unicorn_workers(graph: &Graph, options: &Options) -> bool {
    let one_m4_companion = graph
        .processors
        .iter()
        .filter(|p| p.model == Model::CortexM4)
        .count()
        == 1
        && graph.processors.iter().any(|p| p.model == Model::ArmV8A);
    if !one_m4_companion || options.engine != RunEngine::Unicorn {
        return false;
    }
    options.execution_options.unicorn_workers
}
impl Engines {
    fn new(
        graph: &Graph,
        options: &Options,
        _ram: &super::memory::Memory,
        _shared_memory: &fujimod_emulator_cpu_unicorn::memory::SharedMemory,
    ) -> Result<Self, String> {
        validate_engine(
            options.engine,
            graph.processors.iter().map(|processor| processor.model),
        )?;
        if options.parallel_window_ticks.is_some() && !graph.supports_parallel_windows() {
            return Err(
                "fixed windows require native AArch64 or Dynarmic Cortex-M processors".into(),
            );
        }
        let need_uc = graph
            .processors
            .iter()
            .any(|p| p.uses_unicorn(options.engine));
        let need_hvf = graph
            .processors
            .iter()
            .any(|p| matches!(options.engine, RunEngine::Hypervisor) && p.model == Model::ArmV8A);
        let unicorn = if need_uc {
            Some(Library::linked()?)
        } else {
            None
        };
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        let hypervisor = if need_hvf {
            Some(fujimod_emulator_cpu_hvf::Vm::with_shared_state(
                _ram.code_tracker.clone(),
                _shared_memory.exclusive_domain(),
            )?)
        } else {
            None
        };
        #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
        if need_hvf {
            return Err("Hypervisor engine requires macOS ARM64".into());
        }
        Ok(Self {
            #[cfg(any(
                all(target_arch = "x86_64", target_os = "linux", feature = "dynarmic"),
                all(
                    target_arch = "aarch64",
                    any(
                        all(target_os = "linux", feature = "dynarmic"),
                        all(target_os = "macos", feature = "dynarmic-a64")
                    )
                )
            ))]
            a64_cluster: options.dynarmic_a64.then(|| {
                fujimod_emulator_cpu_dynarmic::a64::Cluster::new(_shared_memory.exclusive_domain())
            }),
            unicorn,
            #[cfg(not(target_os = "emscripten"))]
            unicorn_workers: unicorn_workers(graph, options),
            #[cfg(feature = "dynarmic")]
            sole_code_translator: need_hvf
                && graph
                    .processors
                    .iter()
                    .filter(|p| p.model == Model::CortexM4)
                    .count()
                    == 1,
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            hypervisor,
        })
    }
    fn cpu(
        &self,
        (core_index, processor): (usize, &Processor),
        options: &Options,
        translation_cache_size_bytes: u32,
        memory: &fujimod_emulator_cpu_unicorn::memory::Memory,
        coherence: Option<&CoherenceDomain>,
        ram: &super::memory::Memory,
        _owns_domain: bool,
    ) -> Result<Box<dyn Cpu>, String> {
        let model = processor.model;
        #[cfg(any(
            all(target_arch = "x86_64", target_os = "linux", feature = "dynarmic"),
            all(
                target_arch = "aarch64",
                any(
                    all(target_os = "linux", feature = "dynarmic"),
                    all(target_os = "macos", feature = "dynarmic-a64")
                )
            )
        ))]
        if let Some(cluster) = self.a64_cluster.as_ref().filter(|_| model == Model::ArmV8A) {
            let cluster = cluster.clone();
            let tracker = ram.code_tracker.clone();
            return Ok(Box::new(
                fujimod_emulator_cpu_unicorn::worker::spawn_external_window_aprofile(
                    core_index,
                    memory.shared(),
                    move |pins, pause| {
                        Ok(Box::new(
                            fujimod_emulator_cpu_dynarmic::a64::Core::in_cluster(
                                tracker, pins, pause, cluster,
                            )?,
                        ))
                    },
                )?,
            ));
        }
        if processor.cpu_backend == RunCpuBackend::Dynarmic {
            #[cfg(all(
                feature = "dynarmic",
                any(target_arch = "aarch64", target_arch = "x86_64"),
                any(target_os = "linux", target_os = "macos", target_os = "windows")
            ))]
            {
                use fujimod_emulator_cpu_dynarmic::{Core, RProfileConfig};
                let code_tracker = ram.code_tracker.clone();
                if let Some(config) = &processor.rprofile {
                    if config
                        .data_cache
                        .as_ref()
                        .is_some_and(|cache| !cache.checked.is_empty())
                    {
                        return Err(
                            "Dynarmic cannot model declared Cortex-R data-cache coherence checks"
                                .into(),
                        );
                    }
                    let core = Core::new_rprofile(
                        RProfileConfig {
                            core_index,
                            tcm: config.tcm,
                            high_vectors: config.high_vectors,
                            cp14_identity: config.cp14_identity,
                        },
                        code_tracker,
                    )?;
                    if let Some(cache) = &config.data_cache {
                        core.set_cache_ids([cache.geometry().ccsidr(), 0, 0]);
                    }
                    let monitors = memory.shared().exclusive_domain();
                    let owner = monitors
                        .lock()
                        .map_err(|_| "exclusive monitors poisoned")?
                        .register(4)?;
                    core.set_armv7a_exclusive_context(monitors, owner);
                    core.set_armv7a_owner_exclusives(true)?;
                    return Ok(Box::new(core));
                }
                if options.parallel_window_ticks.is_some() {
                    let tracker = ram.code_tracker.clone();
                    let domain = memory.shared().exclusive_domain();
                    let sole_code_translator = self.sole_code_translator;
                    if model == Model::CortexA7 {
                        let unreported_writes = !ram.all_code_writers_report;
                        return Ok(Box::new(
                            fujimod_emulator_cpu_unicorn::worker::spawn_external_window_aprofile_for_model(
                                core_index,
                                Model::CortexA7,
                                memory.shared(),
                                move |pins, pause| {
                                    let cpu = fujimod_emulator_cpu_dynarmic::Core::new_with_code_tracker(
                                        model, tracker,
                                    )?;
                                    if unreported_writes {
                                        cpu.enable_unreported_writes();
                                    }
                                    cpu.enable_parallel_ram(domain, false);
                                    cpu.enable_window_worker(pins, pause);
                                    Ok(Box::new(cpu))
                                },
                            )?,
                        ));
                    }
                    return Ok(Box::new(
                        fujimod_emulator_cpu_unicorn::worker::spawn_mprofile_backend(
                            core_index,
                            move || {
                                let cpu =
                                    fujimod_emulator_cpu_dynarmic::Core::new_with_code_tracker(
                                        model, tracker,
                                    )?;
                                cpu.enable_parallel_ram(domain, sole_code_translator);
                                Ok(Box::new(cpu))
                            },
                        )?,
                    ));
                }
                let tracker = ram.code_tracker.clone();
                let unreported_writes = !ram.all_code_writers_report;
                if _owns_domain
                    && model == Model::CortexM4
                    && options.engine == RunEngine::Hypervisor
                {
                    // The board moves its device domain onto this thread once
                    // the M4 exists there, so both are built on one worker.
                    // The tracker is shared, so this stays a reporting writer.
                    return Ok(Box::new(
                        fujimod_emulator_cpu_unicorn::worker::spawn_mprofile_backend(
                            core_index,
                            move || {
                                let cpu =
                                    fujimod_emulator_cpu_dynarmic::Core::new_with_code_tracker(
                                        Model::CortexM4,
                                        tracker,
                                    )?;
                                if unreported_writes {
                                    cpu.enable_unreported_writes();
                                }
                                Ok(Box::new(cpu))
                            },
                        )?,
                    ));
                }
                let cpu =
                    fujimod_emulator_cpu_dynarmic::Core::new_with_code_tracker(model, tracker)?;
                if unreported_writes {
                    cpu.enable_unreported_writes();
                }
                return Ok(Box::new(cpu));
            }
            #[cfg(not(all(
                feature = "dynarmic",
                any(target_arch = "aarch64", target_arch = "x86_64"),
                any(target_os = "linux", target_os = "macos", target_os = "windows")
            )))]
            {
                let _ = core_index;
                return Err(dynarmic_unavailable());
            }
        }
        if model == Model::ArmV8A && matches!(options.engine, RunEngine::Hypervisor) {
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            return Ok(Box::new(
                self.hypervisor
                    .as_ref()
                    .ok_or("Hypervisor engine was not constructed")?
                    .cpu(model)?,
            ));
            #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
            return Err("Hypervisor engine requires macOS ARM64".into());
        }
        #[cfg(not(target_os = "emscripten"))]
        if options.parallel_window_ticks.is_some() {
            return Ok(Box::new(
                fujimod_emulator_cpu_unicorn::worker::spawn_window_aprofile(
                    core_index,
                    translation_cache_size_bytes,
                    memory.shared(),
                    ram.code_tracker.clone(),
                )?,
            ));
        }
        #[cfg(not(target_os = "emscripten"))]
        if self.unicorn_workers {
            use fujimod_emulator_cpu_unicorn::worker;
            match model {
                Model::CortexM4 => {
                    return Ok(Box::new(worker::spawn_mprofile(
                        core_index,
                        translation_cache_size_bytes,
                        true,
                    )?));
                }
                Model::ArmV8A => {
                    return Ok(Box::new(worker::spawn_board_aprofile(
                        core_index,
                        translation_cache_size_bytes,
                        memory.shared(),
                    )?));
                }
                _ => {}
            }
        }
        let raw = self
            .unicorn
            .as_ref()
            .ok_or("Unicorn engine was not constructed")?
            .open(model, translation_cache_size_bytes)?;
        let raw = raw.with_code_tracker(ram.code_tracker.clone())?;
        // Cortex-A7 cores run on the counted A-profile backend in ARM state.
        // FUJIMOD_A7_PER_INSTRUCTION keeps the per-instruction ARMv7-A path,
        // for comparing the two.
        if model == Model::ArmV8A
            || model == Model::CortexA7 && std::env::var_os("FUJIMOD_A7_PER_INSTRUCTION").is_none()
        {
            let core = fujimod_emulator_cpu_unicorn::aprofile::Core::new(raw, memory.clone())?;
            // AArch64 exclusives use the board monitor, so the scheduler can
            // end a slice after a store-exclusive succeeds.
            let core = if model == Model::ArmV8A {
                core.with_board_exclusives(true)?
            } else {
                core
            };
            if let Some(domain) = coherence {
                core.set_coherence(Some(domain))?;
            }
            return Ok(Box::new(core));
        }
        if let Some(config) = processor.rprofile.clone() {
            Ok(Box::new(
                fujimod_emulator_cpu_unicorn::rprofile::core::Core::new(
                    raw,
                    config,
                    fujimod_emulator_cpu_unicorn::rprofile::core::Wiring {
                        memory: memory.clone(),
                    },
                )?,
            ))
        } else {
            Ok(Box::new(raw))
        }
    }
}
#[cfg(not(all(
    feature = "dynarmic",
    any(target_arch = "aarch64", target_arch = "x86_64"),
    any(target_os = "linux", target_os = "macos", target_os = "windows")
)))]
fn dynarmic_unavailable() -> String {
    "cpu_backend=dynarmic requires the Cargo dynarmic feature on x86-64 or ARM64 Linux, macOS, or Windows"
        .into()
}

/// Whether this build can construct a native Dynarmic processor.
pub const fn dynarmic_available() -> bool {
    cfg!(all(
        feature = "dynarmic",
        any(target_arch = "aarch64", target_arch = "x86_64"),
        any(
            target_os = "linux",
            target_os = "macos",
            target_os = "windows"
        )
    ))
}

/// Linux builds with Dynarmic include A64 system execution, as do macOS ARM64
/// builds with dynarmic-a64.
pub const fn dynarmic_a64_available() -> bool {
    cfg!(any(
        all(
            target_arch = "x86_64",
            target_os = "linux",
            feature = "dynarmic"
        ),
        all(
            target_arch = "aarch64",
            any(
                all(target_os = "linux", feature = "dynarmic"),
                all(target_os = "macos", feature = "dynarmic-a64")
            )
        )
    ))
}

/// Whether processors of these models, each on its backend, can run in fixed
/// windows on this host.
pub fn windows_supported(processors: impl IntoIterator<Item = (Model, RunCpuBackend)>) -> bool {
    cfg!(all(
        not(target_os = "emscripten"),
        any(target_arch = "aarch64", target_arch = "x86_64")
    )) && processors.into_iter().all(|(model, backend)| match model {
        Model::ArmV8A => true,
        Model::CortexA7 | Model::CortexM4 => backend == RunCpuBackend::Dynarmic,
        _ => false,
    })
}

impl Graph {
    /// Whether the declared processors can run in fixed windows on this host.
    pub fn supports_parallel_windows(&self) -> bool {
        windows_supported(
            self.processors
                .iter()
                .map(|processor| (processor.model, processor.cpu_backend)),
        )
    }

    fn coherence_domain(&self, options: &Options) -> Result<Option<CoherenceDomain>, String> {
        let Some(config) = &options.coherence else {
            return Ok(None);
        };
        if std::env::var_os("FUJIMOD_A7_PER_INSTRUCTION").is_some()
            || self
                .processors
                .iter()
                .any(|p| p.model != Model::CortexA7 || !p.uses_unicorn(options.engine))
        {
            return Err("coherent ranges require counted Unicorn Cortex-A7 processors".into());
        }
        let domain = CoherenceDomain::new(config)?;
        for &(begin, end) in &config.ranges {
            for core in 0..self.processors.len() {
                let mut views = self.mappings.iter().filter(|map| map.core == core);
                if views.clone().any(|map| {
                    map.address != map.physical
                        && begin < map.physical + map.size as u64
                        && map.physical < end
                }) || !views.any(|map| {
                    map.address == map.physical
                        && map.address <= begin
                        && end <= map.address + map.size as u64
                        && map.permissions & 3 == 3
                }) {
                    return Err("coherent ranges require identity-mapped writable RAM".into());
                }
            }
        }
        Ok(Some(domain))
    }

    pub(super) fn validate_memory_map(
        &self,
        a: &MemoryMap,
        spans: &[(u64, u64)],
    ) -> Result<(), String> {
        let grain = self
            .processors
            .get(a.core)
            .map_or(0x4000, Processor::mapping_granule);
        if a.core >= self.processors.len()
            || a.size == 0
            || !a.address.is_multiple_of(grain)
            || !a.physical.is_multiple_of(grain)
            || !a.size.is_multiple_of(grain as usize)
            || a.permissions & !7 != 0
        {
            return Err("invalid RAM mapping".into());
        }
        let end = a
            .physical
            .checked_add(a.size as u64)
            .ok_or("RAM mapping overflow")?;
        a.address
            .checked_add(a.size as u64)
            .ok_or("RAM mapping address overflow")?;
        if self.processors[a.core].model == Model::CortexR5F
            && (end > 1 << 32 || a.address + a.size as u64 > 1 << 32)
        {
            return Err("R-profile memory mapping exceeds 32 bits".into());
        }
        if !spans.iter().any(|&(lo, hi)| a.physical >= lo && end <= hi) {
            return Err("RAM mapping has no physical backing".into());
        }
        Ok(())
    }
    pub fn validate(&self) -> Result<(), String> {
        let dynarmic = || {
            self.processors
                .iter()
                .filter(|processor| processor.cpu_backend == RunCpuBackend::Dynarmic)
        };
        if dynarmic().any(|processor| {
            !matches!(
                processor.model,
                Model::CortexA7 | Model::CortexR5F | Model::CortexM4
            )
        }) {
            return Err(
                "cpu_backend=dynarmic requires a Cortex-A7, Cortex-R5F, or Cortex-M4 processor"
                    .into(),
            );
        }
        #[cfg(not(all(
            feature = "dynarmic",
            any(target_arch = "aarch64", target_arch = "x86_64"),
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )))]
        if dynarmic().next().is_some() {
            return Err(dynarmic_unavailable());
        }
        if self.processors.is_empty() || !self.processors.iter().any(|p| p.released) {
            return Err("board has no released processor".into());
        }
        if self
            .processors
            .iter()
            .any(|p| (p.model == Model::CortexM4) != p.mprofile.is_some())
        {
            return Err("M-profile processor/controller configuration must match".into());
        }
        if self
            .processors
            .iter()
            .any(|p| (p.model == Model::CortexR5F) != p.rprofile.is_some())
        {
            return Err("R-profile processor/backend configuration must match".into());
        }
        let mut spans = vec![];
        for r in &self.ram {
            let end = r
                .base
                .checked_add(r.size as u64)
                .ok_or("RAM range overflow")?;
            if r.size == 0 || r.base % 0x1000 != 0 || r.size % 0x1000 != 0 {
                return Err("invalid physical RAM geometry".into());
            }
            spans.push((r.base, end));
        }
        spans.sort();
        if spans.windows(2).any(|p| p[0].1 > p[1].0) {
            return Err("overlapping physical RAM".into());
        }
        super::memory::validate_mappings(&self.dma_mappings, &spans)?;
        for a in &self.mappings {
            self.validate_memory_map(a, &spans)?;
        }
        for (i, p) in self.peripherals.iter().enumerate() {
            if p.core >= self.processors.len() || p.size == 0 {
                return Err("invalid peripheral mapping".into());
            }
            let end = p
                .address
                .checked_add(p.size as u64)
                .ok_or("peripheral map overflow")?;
            p.physical
                .checked_add(p.size as u64)
                .ok_or("peripheral physical range overflow")?;
            if self
                .mappings
                .iter()
                .filter(|m| m.core == p.core)
                .any(|m| p.address < m.address + m.size as u64 && end > m.address)
            {
                return Err(format!(
                    "peripheral mapping overlaps RAM: core {} address {:#x} size {:#x} (physical {:#x})",
                    p.core, p.address, p.size, p.physical
                ));
            }
            if self.peripherals[..i].iter().any(|q| {
                q.core == p.core && q.address < end && p.address < q.address + q.size as u64
            }) {
                return Err("overlapping peripheral mappings".into());
            }
            if self.dma_mappings.iter().any(|m| {
                p.physical < m.address + m.size as u64 && m.address < p.physical + p.size as u64
            }) {
                return Err("peripheral physical range overlaps RAM".into());
            }
        }
        for (i, a) in self.mappings.iter().enumerate() {
            if self.mappings[..i].iter().any(|b| {
                a.core == b.core
                    && a.address < b.address + b.size as u64
                    && b.address < a.address + a.size as u64
            }) {
                return Err("overlapping processor RAM mappings".into());
            }
        }
        self.validate_decoders(&spans)?;
        Ok(())
    }
    /// Native engines map peripheral pages; byte windows still dispatch through
    /// the bus, which refuses every hole outside a declared device window.
    fn peripheral_pages(&self) -> Result<Vec<Peripheral>, String> {
        let mut pages = Vec::<Peripheral>::new();
        for p in &self.peripherals {
            let grain = self.processors[p.core].mapping_granule();
            let address = p.address & !(grain - 1);
            let end = (p.address + p.size as u64)
                .checked_add(grain - 1)
                .ok_or("MMIO page envelope overflow")?
                & !(grain - 1);
            let physical = p
                .physical
                .checked_sub(p.address - address)
                .ok_or("MMIO page identity underflow")?;
            if self
                .mappings
                .iter()
                .any(|m| m.core == p.core && m.address < end && address < m.address + m.size as u64)
            {
                return Err("MMIO page envelope overlaps RAM".into());
            }
            pages.push(Peripheral {
                core: p.core,
                address,
                physical,
                size: (end - address) as usize,
            });
        }
        pages.sort_by_key(|p| (p.core, p.address));
        let mut merged = Vec::<Peripheral>::new();
        for p in pages {
            if let Some(last) = merged.last_mut()
                && last.core == p.core
                && p.address <= last.address + last.size as u64
            {
                let offset = p.address - last.address;
                if last.physical.checked_add(offset) == Some(p.physical) {
                    last.size = last.size.max(
                        (offset as usize)
                            .checked_add(p.size)
                            .ok_or("MMIO page size overflow")?,
                    );
                } else if p.address < last.address + last.size as u64 {
                    return Err("MMIO page has conflicting physical identities".into());
                } else {
                    merged.push(p);
                }
            } else {
                merged.push(p);
            }
        }
        Ok(merged)
    }
    pub fn build(
        self,
        options: Options,
        bus: Bus,
        interrupts: Option<InterruptMap>,
    ) -> Result<Board, String> {
        self.build_with_domain(options, bus, interrupts, None)
    }
    /// Build the board with its split device domain attached before any
    /// MMIO page is mapped, so domain windows receive the same published and
    /// engine fast reads as one shared bus would.
    pub fn build_with_domain(
        self,
        options: Options,
        bus: Bus,
        interrupts: Option<InterruptMap>,
        domain: Option<DomainAttachment>,
    ) -> Result<Board, String> {
        self.validate()?;
        if options.execution_options.unicorn_workers && !unicorn_workers(&self, &options) {
            return Err(
                "Unicorn workers require the Unicorn engine and an A-profile/M4 graph".into(),
            );
        }
        let peripheral_pages = self.peripheral_pages()?;
        let coherence = self.coherence_domain(&options)?;
        // Keep small boards on contiguous maps. The sum of physical regions
        // can exceed usize even though each individual region fits wasm32.
        let constrained = cfg!(target_os = "emscripten")
            && self.ram.iter().map(|r| r.size as u64).sum::<u64>() >= 1 << 30;
        // Validate maps before creating a process-wide native VM.
        let mut ram = super::memory::Memory::new(
            self.ram
                .iter()
                .map(|r| {
                    // Switchable decoder views require contiguous remapping.
                    if constrained
                        && r.size >= 16 << 20
                        && !self
                            .decoders
                            .iter()
                            .flat_map(|d| &d.choices)
                            .flat_map(|c| &c.processors)
                            .any(|a| a.physical >= r.base && a.physical < r.base + r.size as u64)
                    {
                        return Ok((
                            r.base,
                            Backing::paged(r.size, options.ram_fill.unwrap_or(0))?,
                        ));
                    }
                    let backing = Backing::aligned_zeros(r.size, 0x4000)?;
                    if let Some(byte) = options.ram_fill {
                        // The backing is exclusively owned and not yet mapped by a CPU.
                        unsafe { std::ptr::write_bytes(backing.as_ptr(), byte, r.size) };
                    }
                    Ok((r.base, backing))
                })
                .collect::<Result<Vec<_>, String>>()?,
            self.dma_mappings.clone(),
        )?
        .with_coherence(coherence.clone());
        let unicorn_processors = self
            .processors
            .iter()
            .filter(|processor| processor.uses_unicorn(options.engine))
            .count();
        let translation_cache_size_bytes = match options.translation_cache_size_bytes {
            Some(bytes) => bytes,
            None => translation_cache_size_bytes(unicorn_processors)?,
        };
        let shared_memory = fujimod_emulator_cpu_unicorn::memory::SharedMemory::default();
        let engines = Engines::new(&self, &options, &ram, &shared_memory)?;
        ram.checkpoint_all_pages = options.dynarmic_a64
            || self
                .processors
                .iter()
                .any(|p| p.cpu_backend == RunCpuBackend::Dynarmic && p.model == Model::CortexA7);
        ram.all_code_writers_report = true;
        ram.window_dma_tracking =
            options.parallel_window_ticks.is_some() && options.engine == RunEngine::Unicorn;
        #[cfg(not(target_os = "emscripten"))]
        {
            // Worker cohorts retain their existing code coherence. They
            // cannot share a thread-affine tracker with the M4.
            ram.all_code_writers_report &=
                !engines.unicorn_workers || options.parallel_window_ticks.is_some();
        }
        let memory = shared_memory.processor();
        let domain_core = domain
            .as_ref()
            .filter(|_| {
                options.mprofile_domain_worker && self.decoders.is_empty() && coherence.is_none()
            })
            .map(|attachment| attachment.core);
        let cpus = self
            .processors
            .iter()
            .enumerate()
            .map(|(core, p)| {
                engines.cpu(
                    (core, p),
                    &options,
                    translation_cache_size_bytes,
                    &memory,
                    coherence.as_ref(),
                    &ram,
                    domain_core == Some(core),
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        for (core, cpu) in cpus.iter().enumerate() {
            let mut pager = super::memory::Pager::default();
            for a in self.mappings.iter().filter(|a| a.core == core) {
                let (base, b) = ram
                    .regions()
                    .iter()
                    .find(|(base, b)| {
                        a.physical >= *base && a.physical + a.size as u64 <= *base + b.len() as u64
                    })
                    .ok_or("RAM mapping backing disappeared")?;
                if b.is_paged() {
                    pager.add(a.clone(), *base, b.clone());
                    continue;
                }
                let pointer = unsafe { b.as_ptr().add((a.physical - base) as usize) };
                unsafe {
                    cpu.map_physical(
                        a.address,
                        a.physical,
                        a.size,
                        a.permissions,
                        NonNull::new(pointer).ok_or("null RAM mapping")?,
                    )
                    .map_err(|error| {
                        format!("CPU{core} RAM {:#x}+{:#x}: {error}", a.address, a.size)
                    })?;
                }
            }
            if !pager.is_empty() {
                // The pager retains the same immutable allocations as the bus
                // for the lifetime of the installed processor mappings.
                unsafe { cpu.install_ram_pager(std::rc::Rc::new(pager))? };
            }
            for &(r, value) in &self.processors[core].registers {
                set(&**cpu, r, value)
                    .map_err(|error| format!("CPU{core} initialize {r:?}={value:#x}: {error}"))?;
            }
        }
        let released = self.processors.iter().map(|p| p.released).collect();
        let (start_tick, previous_instructions) = match options.epoch {
            Some((tick, counts)) => (tick, Some(counts)),
            None => (0, None),
        };
        #[cfg(not(target_os = "emscripten"))]
        let (interrupts, shared_gic) = match (options.parallel_window_ticks, interrupts) {
            (Some(_), Some(map)) => {
                let pins = cpus
                    .iter()
                    .take(map.cores)
                    .map(|cpu| {
                        cpu.interrupt_pins()
                            .ok_or("windowed GIC needs atomic processor pins")
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let gic = super::interrupts::shared::SharedGic::new(map.gic, pins, map.registers);
                (
                    Some(InterruptMap {
                        gic: Box::new(gic.clone()),
                        ..map
                    }),
                    Some(gic),
                )
            }
            (_, interrupts) => (interrupts, None),
        };
        let mut board = Board::new_at(
            cpus,
            bus,
            self.instructions_per_tick,
            interrupts,
            released,
            ram,
            start_tick,
            previous_instructions,
            options.parallel_window_ticks,
        )?;
        board.set_poll_loops(options.execution_options.poll_loops)?;
        {
            let mut state = board.state.borrow_mut();
            for (core, processor) in self.processors.iter().enumerate() {
                if processor.released && processor.parked_until_sgi {
                    state.parked_until_sgi[core] = true;
                    state.waiting[core] = true;
                }
            }
        }
        if let Some(attachment) = domain {
            board.attach_domain(attachment.seed, attachment.slots, attachment.core)?;
        }
        #[cfg(not(target_os = "emscripten"))]
        if board.parallel_window_ticks.is_some() {
            board
                .window_services
                .install_processor_memory(shared_memory);
            if options.engine == RunEngine::Unicorn
                && let Some(events) =
                    fujimod_emulator_cpu::events::WindowEvents::new(board.cpus.len())
            {
                let events = std::sync::Arc::new(events);
                for (core, cpu) in board.cpus.iter().enumerate() {
                    if matches!(cpu.model(), Model::ArmV8A | Model::CortexA7) {
                        cpu.set_window_events(events.clone(), core)?;
                    }
                }
                board.state.borrow_mut().window_events = Some(events);
            }
        }
        #[cfg(not(target_os = "emscripten"))]
        if let Some(gic) = shared_gic {
            board.state.borrow_mut().gic_guest_accessed = Some(gic.guest_accessed());
            gic.set_owner_wakeup(board.run_wakeup.clone());
            for (core, cpu) in board.cpus.iter().enumerate() {
                if cpu.model() == Model::ArmV8A
                    && let Some(port) = gic.register_port(core)
                {
                    cpu.set_interrupt_register_port(port)?;
                }
            }
            board.window_services.install_gic(gic);
        }
        board.translation_cache_size_bytes = translation_cache_size_bytes;
        board.state.borrow_mut().decoders = super::decoder::Decoders::new(self.decoders);
        board.mappings = self.mappings.clone();
        for (core, p) in self.processors.iter().enumerate() {
            if let Some(config) = p.mprofile {
                let views = self
                    .mappings
                    .iter()
                    .filter(|m| m.core == core)
                    .map(|m| super::mprofile::MemoryView {
                        address: m.address,
                        physical: m.physical,
                        size: m.size,
                    })
                    .collect();
                board.configure_mprofile(core, config, views)?;
            }
        }
        for p in peripheral_pages {
            board
                .map_mmio(p.core, p.address, p.size, p.physical)
                .map_err(|error| {
                    format!("CPU{} MMIO {:#x}+{:#x}: {error}", p.core, p.address, p.size)
                })?;
        }
        board.map_interrupts()?;
        board.adopt_domain_thread()?;
        board.retained_engines = Some(engines);
        board
            .state
            .borrow()
            .memory
            .track_from_fill(&board.cpus, options.ram_fill.unwrap_or(0));
        Ok(board)
    }
}

#[cfg(test)]
mod translation_cache_tests {
    use super::browser_translation_cache_size_bytes;

    #[test]
    fn browser_cache_is_fixed_and_refuses_a_full_heap() {
        let mib: u64 = 1 << 20;
        assert_eq!(
            browser_translation_cache_size_bytes(1024 * mib, 2).unwrap(),
            32 << 20
        );
        assert_eq!(
            browser_translation_cache_size_bytes((64 + 32 + 32) * mib, 2).unwrap(),
            32 << 20
        );
        assert!(
            browser_translation_cache_size_bytes((64 + 63) * mib, 2)
                .unwrap_err()
                .contains("32 MiB")
        );
        assert!(browser_translation_cache_size_bytes((64 + 64) * mib, 0).is_err());
    }
}

#[cfg(test)]
mod peripheral_page_tests {
    use super::*;
    fn graph() -> Graph {
        Graph {
            processors: vec![Processor {
                cpu_backend: Default::default(),
                model: Model::ArmV8A,
                registers: vec![],
                released: true,
                parked_until_sgi: false,
                mprofile: None,
                rprofile: None,
            }],
            ram: vec![Ram {
                base: 0x10000,
                size: 0x4000,
            }],
            mappings: vec![MemoryMap {
                core: 0,
                address: 0x10000,
                physical: 0x10000,
                size: 0x4000,
                permissions: 7,
            }],
            dma_mappings: vec![],
            decoders: vec![],
            instructions_per_tick: Ratio::new(1, 1).unwrap(),
            peripherals: vec![
                Peripheral {
                    core: 0,
                    address: 0x20004,
                    physical: 0x20004,
                    size: 4,
                },
                Peripheral {
                    core: 0,
                    address: 0x20100,
                    physical: 0x20100,
                    size: 4,
                },
            ],
        }
    }
    #[test]
    fn sparse_registers_share_a_native_page() {
        let pages = graph().peripheral_pages().unwrap();
        assert_eq!(pages.len(), 1);
        assert_eq!(
            (pages[0].address, pages[0].physical, pages[0].size),
            (0x20000, 0x20000, 0x4000)
        );
    }
    #[test]
    fn conflicting_page_identities_and_ram_overlap_refuse() {
        let mut graph = graph();
        graph.peripherals[1].physical = 0x30100;
        assert!(
            graph
                .peripheral_pages()
                .err()
                .unwrap()
                .contains("conflicting")
        );
        graph.peripherals[1].address = 0x10004;
        graph.peripherals[1].physical = 0x10004;
        assert!(
            graph
                .peripheral_pages()
                .err()
                .unwrap()
                .contains("overlaps RAM")
        );
    }
    #[test]
    fn adjacent_pages_can_have_different_physical_identities() {
        let mut graph = graph();
        graph.peripherals[1].address = 0x24000;
        graph.peripherals[1].physical = 0x30000;
        assert_eq!(graph.peripheral_pages().unwrap().len(), 2);
    }
}

#[cfg(test)]
mod execution_options_tests {
    use super::*;

    #[test]
    fn explicit_execution_options_are_independent_and_legacy_defaults_are_stable() {
        let defaults = ExecutionOptions::default();
        assert_eq!(defaults, serde_json::from_str("{}").unwrap());
        assert!(!defaults.unicorn_workers);
        assert!(defaults.poll_loops);
        let first = Options::new(RunEngine::Unicorn).with_execution_options(ExecutionOptions {
            unicorn_workers: true,
            poll_loops: false,
        });
        let second = Options::new(RunEngine::Unicorn);
        assert!(first.execution_options.unicorn_workers);
        assert!(!first.execution_options.poll_loops);
        assert_eq!(second.execution_options, defaults);
        let graph = Graph {
            processors: [Model::ArmV8A, Model::CortexM4]
                .into_iter()
                .map(|model| Processor {
                    cpu_backend: Default::default(),
                    model,
                    registers: vec![],
                    released: true,
                    parked_until_sgi: false,
                    mprofile: None,
                    rprofile: None,
                })
                .collect(),
            ram: vec![],
            dma_mappings: vec![],
            decoders: vec![],
            mappings: vec![],
            peripherals: vec![],
            instructions_per_tick: Ratio::new(1, 1).unwrap(),
        };
        assert!(unicorn_workers(&graph, &first));
        assert!(!unicorn_workers(&graph, &second));
        assert!(!unicorn_workers(
            &graph,
            &Options::new(RunEngine::Hypervisor).with_execution_options(first.execution_options)
        ));
        let restored: ExecutionOptions =
            serde_json::from_value(serde_json::to_value(first.execution_options).unwrap()).unwrap();
        assert_eq!(restored, first.execution_options);
        assert!(serde_json::from_str::<ExecutionOptions>(r#"{"poll_loops": 0}"#).is_err());
        assert!(serde_json::from_str::<ExecutionOptions>(r#"{"unknown": false}"#).is_err());
    }
}
