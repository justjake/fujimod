//! The XP5 bring-up run: open a session from explicit inputs, drive it in slices and record
//! the outcome in the run directory.
use super::{RunFacts, Startup};
use crate::host::{parse_gpio, parse_number, parse_stub, parse_timed_poke};
use crate::mod_loader;
use fujimod_catalog_resolution::ResolvedConfiguration;
use fujimod_emulator::board::Board;
use fujimod_emulator_cpu::ExecutionPolicy;
use fujimod_emulator_devices::graphics::scanout::Frame;
use fujimod_emulator_session::Session;
use fujimod_emulator_xp5_board::keys::Key;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// Write one little-endian word for --poke: a physical address first, else CPU0's virtual view.
fn poke_word(
    board: &fujimod_emulator::board::Board,
    address: u64,
    value: u32,
) -> Result<(), String> {
    let bytes = value.to_le_bytes();
    board
        .write_physical(address, &bytes)
        .or_else(|_| board.write_memory(0, address, &bytes))
        .map_err(|error| format!("poke {address:#x}: {error}"))
}

fn shared_boot_summary(
    state: &Value,
    board: &fujimod_emulator::board::Board,
    policy: ExecutionPolicy,
) -> Value {
    let pcs = state["released"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(core, _)| {
            let (pc, lr, x0_name, x0) = if core == 4 {
                (
                    fujimod_emulator_cpu::Register::Arm32(fujimod_emulator_cpu::arm::Register::R(
                        15,
                    )),
                    fujimod_emulator_cpu::Register::Arm32(fujimod_emulator_cpu::arm::Register::R(
                        14,
                    )),
                    "r0",
                    fujimod_emulator_cpu::Register::Arm32(fujimod_emulator_cpu::arm::Register::R(
                        0,
                    )),
                )
            } else {
                (
                    fujimod_emulator_cpu::Register::Pc,
                    fujimod_emulator_cpu::Register::X(30),
                    "x0",
                    fujimod_emulator_cpu::Register::X(0),
                )
            };
            let mut summary = serde_json::Map::new();
            summary.insert("cpu".into(), json!(core));
            for (name, register) in [("pc", pc), ("lr", lr), (x0_name, x0)] {
                let (key, value) = match board.read_register(core, register) {
                    Ok(value) => (name.to_owned(), json!(format!("{value:#x}"))),
                    Err(error) => (format!("{name}_error"), json!(error)),
                };
                summary.insert(key, value);
            }
            Value::Object(summary)
        })
        .collect::<Vec<_>>();
    json!({
        "execution_policy": policy.name(),
        "execution_mode": state["execution_mode"],
        "counts_as_boot": state["counts_as_boot"],
        "now": state["timeline"]["now"],
        "instructions": state["instructions"],
        "serviced_mmio_trap_callbacks_by_core": board.mmio_trap_callback_counts(),
        "loops_by_core": board
            .loop_statistics()
            .unwrap_or_else(|error| json!({"error": error})),
        "interactive_window_count": board.interactive_window_count(),
        "mean_interactive_window_host_duration_ns":
            board.mean_interactive_window_host_duration_ns(),
        "released": state["released"],
        "waiting": state["waiting"],
        "pcs": pcs,
        "discovery_callee_stubs": state["discovery_callee_stubs"],
        "unmodeled": state["bus"]["unmodeled"],
        "frontier": state["bus"]["frontier"],
    })
}

/// One host transaction a caller's USB client asks the run to perform.
#[derive(Debug)]
pub enum UsbRequest {
    /// Setup packet (its length field is filled in) and OUT data stage.
    ControlOut {
        setup: [u8; 8],
        data: Vec<u8>,
    },
    ControlIn {
        setup: [u8; 8],
        length: usize,
    },
    BulkOut {
        endpoint: u8,
        data: Vec<u8>,
    },
    /// Read up to `length` bytes; a short packet ends the transfer.
    BulkIn {
        endpoint: u8,
        length: usize,
    },
}

/// The bytes an IN request read, or the byte count an OUT request sent (as an
/// empty vector of that length is not useful, OUT replies carry no bytes).
pub type UsbReply = Result<Vec<u8>, String>;

/// A caller-owned USB client (such as an ff80 session on another thread).
/// After the scripted enumeration the run serves its requests, one at a time,
/// until the client drops its sender. Guest time advances only while a
/// request waits on the device.
pub type UsbClient = std::sync::mpsc::Receiver<(UsbRequest, std::sync::mpsc::Sender<UsbReply>)>;

/// One XP5 boot: the run configuration plus the caller's input files.
pub struct Run {
    pub configuration: ResolvedConfiguration,
    pub load_snapshot: Option<PathBuf>,
    /// Reuse the checkpoint at the end of the EL3 stages when configured.
    pub handover_cache: Option<super::HandoverCache>,
    pub save_snapshot: Option<PathBuf>,
    /// A complete saved linear flash image, restored before the first instruction.
    pub flash_image: Option<PathBuf>,
    /// The original update file.
    pub update: crate::FirmwareFile,
    pub manifest: Option<PathBuf>,
    pub watch_pcs: Option<String>,
    /// Physical ranges `ADDR:LEN[,ADDR:LEN...]` whose writes are logged to stderr.
    pub watch_writes: Option<String>,
    /// Processor address ranges `ADDR:LEN[,ADDR:LEN...]` whose loads are logged to stderr.
    pub watch_reads: Option<String>,
    pub pc_trace: Option<crate::TraceOutput>,
    pub screenshot: Option<PathBuf>,
    pub dump: Option<String>,
    pub hash: Option<String>,
    /// The boot ROM, for a configuration that starts from it.
    pub boot_rom: Option<crate::FirmwareFile>,
    /// Cards by SD slot (1, and 2 on a body with a second slot). A ROM or SD start takes its
    /// startup card from slot 1 and loads an image read-only; the loader start inserts each card
    /// and writes an image's changed sectors back at the end of the run.
    pub cards: std::collections::BTreeMap<u8, crate::media::CardInsert>,
    /// Scripted key presses: `t=SECONDS:KEY;...` (a leading `-` on KEY releases it).
    pub keys: Option<String>,
    pub gpio: Option<String>,
    /// External ADC changes: `(milliseconds after start, channel, sample)`.
    pub adcs: Vec<(u64, u8, u16)>,
    /// Plug an HDMI sink into the body's HDMI connector this many guest milliseconds after start.
    pub hdmi_connect_at_ms: Option<u64>,
    /// Plug a USB cable from a data host into the body's USB port this many guest milliseconds
    /// after start.
    pub usb_connect_at_ms: Option<u64>,
    /// Enumerate the USB port as a host does, this many guest milliseconds after start.
    pub usb_enumerate_at_ms: Option<u64>,
    /// Served right after the scripted enumeration.
    pub usb_client: Option<UsbClient>,
    pub pokes: Vec<String>,
    pub press: Option<String>,
    /// Timed dial and switch positions: `CONTROL=POSITION[@MS][,...]`.
    pub settings: Option<String>,
    /// Named camera settings of the user profile the loader start boots with.
    pub camera_settings: std::collections::BTreeMap<String, String>,
    /// Route unmodeled register accesses to the bus instead of stopping.
    pub discovery: bool,
    /// Discovery callee stubs: `NAME@ADDRESS=VALUE`.
    pub stubs: Vec<String>,
    /// Guest-memory patch file.
    pub patch_file: Option<PathBuf>,
    /// Built mod manifests.
    pub mods: Vec<String>,
    /// Scene file replacing the configuration's scene.
    pub scene: Option<PathBuf>,
    /// What the camera sees from its start: its picture, brightness and focus. Empty: the
    /// flat stand-in, at the reference brightness, in focus everywhere.
    pub scene_start: Vec<fujimod_emulator_session::SceneChange>,
    /// Changes to what the camera sees at guest milliseconds after the start.
    pub scene_changes: Vec<(u64, fujimod_emulator_session::SceneChange)>,
    /// Instructions per scheduler turn, replacing the configuration's.
    pub quantum: Option<usize>,
    /// Stop after this much guest time.
    pub seconds: Option<Duration>,
    /// Optional additional instructions across all processors.
    pub instruction_limit: Option<u64>,
    /// Stop after this much host time, whatever the guest budgets have reached.
    /// A start that hands over from Unicorn counts its EL3 stages against it.
    pub wall_seconds: Option<Duration>,
    /// Save and reuse the board a Hypervisor start reaches after its EL3 stages.
    /// `None` runs those stages every time.
    pub handover_cache: Option<super::HandoverCache>,
    pub status_every: Duration,
    pub execution_policy: ExecutionPolicy,
    /// Directory for the run's records (display frames, board state, dumps).
    pub output: PathBuf,
}

impl Run {
    /// A boot of `update` with no caller inputs, recording into `output`.
    pub fn new(
        configuration: ResolvedConfiguration,
        update: impl Into<crate::FirmwareFile>,
        execution_policy: ExecutionPolicy,
        output: PathBuf,
    ) -> Self {
        Self {
            configuration,
            load_snapshot: None,
            handover_cache: None,
            save_snapshot: None,
            flash_image: None,
            update: update.into(),
            manifest: None,
            watch_pcs: None,
            watch_writes: None,
            watch_reads: None,
            pc_trace: None,
            screenshot: None,
            dump: None,
            hash: None,
            boot_rom: None,
            cards: Default::default(),
            keys: None,
            gpio: None,
            adcs: Vec::new(),
            hdmi_connect_at_ms: None,
            usb_connect_at_ms: None,
            usb_enumerate_at_ms: None,
            usb_client: None,
            pokes: Vec::new(),
            press: None,
            settings: None,
            camera_settings: std::collections::BTreeMap::new(),
            discovery: false,
            stubs: Vec::new(),
            patch_file: None,
            mods: Vec::new(),
            scene: None,
            scene_start: Vec::new(),
            scene_changes: Vec::new(),
            quantum: None,
            seconds: None,
            instruction_limit: None,
            wall_seconds: None,
            handover_cache: None,
            status_every: Duration::from_secs(30),
            execution_policy,
            output,
        }
    }
}

/// The scheduler quantum of an Interactive XP5 run, or `None` to keep the
/// configuration's. One processor's turn is one slice: a short slice costs a
/// wakeup per switch but keeps the timeline tight, while a long one lets a
/// spinning processor run far past its peers before they are serviced.
/// Measured on xt5-431 and x100vi-131 (Linux, Unicorn, 100 ms guest time):
/// 500-1000 entries per slice is about 700 ms of host time, 5000 about
/// 800-950 ms. The configuration's 1000 is the measured optimum, so
/// Interactive keeps it and Exact, whose quantum is not a scheduling knob,
/// is left to the configuration.
///
/// Re-calibrated at 1000, 10,000, 25,000 and 50,000 on both bodies (Linux,
/// Unicorn, 2 s guest time, one run each): only 1000 leaves the board state
/// byte-identical to the accepted build. Every larger slice moves a processor
/// past a peer's interrupt deadline, so the M-core's NVIC deadline, the timer
/// generations, the per-core instruction totals and the final `waiting` set
/// all change; the display frames happen to stay equal, so the state is the
/// check that matters. Host time does not improve either (xt5-431 53.7 s at
/// 1000 vs 50.1/49.5/51.5 s at 10k/25k/50k; x100vi-131 76.1 s at 1000 vs
/// 94.4/106.4/131.1 s), so 1000 stays.
fn interactive_quantum(policy: ExecutionPolicy) -> Option<usize> {
    matches!(policy, ExecutionPolicy::Interactive).then_some(INTERACTIVE_QUANTUM)
}

/// Instructions per scheduler slice in Interactive mode, measured on both
/// XP5 bodies (see `interactive_quantum`).
const INTERACTIVE_QUANTUM: usize = 1000;

/// Host-time cadence of status lines, so a slow run is visibly alive.
const WALL_STATUS_EVERY: Duration = Duration::from_secs(10);

/// ADC actions are external levels, independent of the named control panel.
struct AdcSchedule {
    events: VecDeque<(u64, u64, u8, u16)>,
}

impl AdcSchedule {
    fn new(mut actions: Vec<(u64, u8, u16)>, start: u64, ticks_per_second: u64) -> Self {
        actions.sort_by_key(|action| action.0);
        Self {
            events: actions
                .into_iter()
                .map(|(at_ms, channel, sample)| {
                    let at = start.saturating_add(crate::host::duration_ticks(
                        Duration::from_millis(at_ms),
                        ticks_per_second,
                    ));
                    (at, at_ms, channel, sample)
                })
                .collect(),
        }
    }

    fn next_tick(&self) -> Option<u64> {
        self.events.front().map(|event| event.0)
    }

    fn advance(
        &mut self,
        now: u64,
        mut apply: impl FnMut(u8, u16) -> Result<(), String>,
    ) -> Result<(), String> {
        while let Some(&(at, at_ms, channel, sample)) = self.events.front() {
            if at > now {
                break;
            }
            apply(channel, sample)?;
            self.events.pop_front();
            eprintln!("FUJIMOD XP5 adc: {channel}={sample} at {at_ms} ms (tick {now})");
        }
        Ok(())
    }
}

/// The stopped state of one prepared XP5 run, driven by a native frontend.
pub struct RunHost {
    configuration: ResolvedConfiguration,
    configuration_id: String,
    firmware: String,
    policy: ExecutionPolicy,
    session: Session,
    inputs: fujimod_emulator_xp5_board::session::Inputs,
    latest_inputs: Option<fujimod_emulator_xp5_board::power_cycle::LatestInputs>,
    outputs: crate::output::Outputs,
    ticks_per_second: u64,
    quantum: usize,
    run_directory: PathBuf,
    start: u64,
    next_status: u64,
    status_every: Duration,
    next_wall_status: Instant,
    slice: u64,
    patches: crate::patch::Schedule,
    fujimod: Option<mod_loader::Loaded>,
    interrupted: Arc<AtomicBool>,
    limits: crate::host::Limits,
    save_snapshot: Option<PathBuf>,
    screenshot: Option<PathBuf>,
    pc_trace: Option<(
        crate::TraceOutput,
        fujimod_emulator::board::observation::PcTrace,
    )>,
    dumps: Vec<(u64, usize)>,
    hashes: Vec<(u64, u64)>,
    card_write_back: Vec<super::loader_card::WriteBack>,
    timed_gpio: VecDeque<(u64, u64, (u8, u8, bool))>,
    timed_adcs: AdcSchedule,
    hdmi_connect_at: Option<u64>,
    usb_connect_at: Option<u64>,
    usb_enumerate_at: Option<u64>,
    usb_client: Option<UsbClient>,
    timed_pokes: VecDeque<(u64, u64, (u64, u32))>,
    timed_pictures: VecDeque<(u64, u64, fujimod_emulator_session::SceneChange)>,
    watch_pcs: Vec<u64>,
    watch_writes: Vec<(u64, u64)>,
    watch_reads: Vec<(u64, u64)>,
    watch_after: Option<(u64, u64)>,
    frames: Vec<Frame>,
    latest_frame: Option<Frame>,
    rec_observer: Option<crate::xp5_rec::Observer>,
    phase: super::phase::PhaseRecorder,
}

impl RunHost {
    /// Open and prepare every input of an XP5 run without executing the guest.
    pub fn open(run: Run) -> Result<Self, String> {
        let wall_start = Instant::now();
        let Run {
            mut configuration,
            load_snapshot,
            handover_cache,
            save_snapshot,
            flash_image,
            update,
            manifest,
            watch_pcs,
            watch_writes,
            watch_reads,
            pc_trace,
            screenshot,
            dump,
            hash,
            boot_rom: rom_path,
            cards,
            keys: key_script,
            gpio: gpio_spec,
            adcs,
            hdmi_connect_at_ms,
            usb_connect_at_ms,
            usb_enumerate_at_ms,
            usb_client,
            pokes,
            press,
            settings,
            camera_settings,
            discovery,
            stubs,
            patch_file,
            mods: mod_specs,
            scene,
            scene_start,
            scene_changes,
            quantum: quantum_override,
            seconds: limit,
            instruction_limit,
            wall_seconds,
            handover_cache,
            status_every,
            execution_policy: policy,
            output: run_directory,
        } = run;
        let deadline = wall_seconds.and_then(|wall| wall_start.checked_add(wall));
        let mode = if discovery {
            fujimod_emulator::board::bus::Mode::Discovery
        } else {
            fujimod_emulator::board::bus::Mode::Strict
        };
        let callee_stubs = stubs
            .iter()
            .map(|stub| parse_stub(stub))
            .collect::<Result<Vec<_>, _>>()?;
        let configuration_id = configuration.configuration.id.clone();
        let mut watch_pcs = watch_pcs
            .as_deref()
            .unwrap_or_default()
            .split(',')
            .filter(|item| !item.trim().is_empty())
            .map(|item| parse_number(item.trim()))
            .collect::<Result<Vec<_>, _>>()?;
        watch_pcs.sort_unstable();
        watch_pcs.dedup();
        let watch_writes = parse_ranges(
            "--watch-writes",
            &watch_writes.unwrap_or_default().replace(',', ";"),
        )?;
        let watch_reads = parse_ranges(
            "--watch-reads",
            &watch_reads.unwrap_or_default().replace(',', ";"),
        )?;
        let dumps = parse_dumps(dump.as_deref().unwrap_or_default())?;
        let hashes = parse_ranges("--hash", hash.as_deref().unwrap_or_default())?;
        let patches = crate::patch::Schedule::from_path(
            patch_file.as_deref(),
            &[0..0x8000_0000, 0xfa20_0000..0xfa30_0000],
        )?;
        let keys = crate::host::parse_keys(key_script.as_deref(), press.as_deref())?
            .into_iter()
            .map(|edge| Ok((edge.delay, Key::parse(&edge.name)?, edge.pressed)))
            .collect::<Result<Vec<_>, String>>()?;
        let settings = crate::host::parse_settings(settings.as_deref().unwrap_or_default())?;
        let mut gpio = Vec::new();
        let mut timed_gpio = Vec::new();
        for item in gpio_spec
            .as_deref()
            .unwrap_or_default()
            .split(',')
            .filter(|item| !item.trim().is_empty())
        {
            match item.trim().split_once('@') {
                Some((level, at)) => {
                    let at_ms: u64 = at.trim().parse().map_err(|_| {
                        format!("--gpio {item}: the time after @ is whole milliseconds")
                    })?;
                    timed_gpio.push((at_ms, parse_gpio(level)?));
                }
                None => gpio.push(parse_gpio(item.trim())?),
            }
        }
        timed_gpio.sort_by_key(|(at_ms, _)| *at_ms);
        let watch_after_ms = match std::env::var("XT5_WATCH_AFTER_MS") {
            Ok(value) => Some(
                value
                    .trim()
                    .parse::<u64>()
                    .map_err(|_| "XT5_WATCH_AFTER_MS needs whole milliseconds".to_string())?,
            )
            .filter(|ms| *ms > 0),
            Err(_) => None,
        };
        let mut timed_pokes = Vec::new();
        let mut untimed_pokes = Vec::new();
        for spec in &pokes {
            match parse_timed_poke(spec)? {
                (Some(at_ms), address, value) => timed_pokes.push((at_ms, (address, value))),
                (None, address, value) => untimed_pokes.push((address, value)),
            }
        }
        timed_pokes.sort_by_key(|(at_ms, _)| *at_ms);
        let mut request = Startup {
            update,
            manifest,
            boot_rom: rom_path,
            cards,
            scene,
            output: Some(run_directory.clone()),
            mode,
            execution_policy: policy,
            execution_options: Default::default(),
            quantum: quantum_override.or_else(|| interactive_quantum(policy)),
            camera_settings,
            flash_seeds: flash_image.into_iter().map(|path| (0, path)).collect(),
            handover: None,
        };
        let snapshot = load_snapshot
            .as_deref()
            .map(crate::SnapshotFile::read)
            .transpose()?;
        if let Some(snapshot) = &snapshot {
            request.execution_policy = snapshot.execution_policy()?;
        }
        if let Some(snapshot) = &snapshot
            && configuration
                .configuration
                .preset
                .as_ref()
                .is_none_or(|preset| preset.factory_options.cpu_backend.is_none())
        {
            configuration.override_cpu_backend(snapshot.cpu_backend()?)?;
        }
        // A Hypervisor start that enters at EL3 runs those stages on Unicorn first.
        let (camera, origin) = if snapshot.is_none() && super::handover::needed(&configuration) {
            let (camera, origin) =
                super::handover::open(&configuration, request, deadline, handover_cache.as_ref())?;
            (camera, Some(origin))
        } else {
            (
                crate::open(configuration.clone(), crate::StartupInputs::Xp5(request))?,
                None,
            )
        };
        let crate::Camera {
            mut session,
            ticks_per_second,
            quantum,
            xp5: Some(facts),
            ..
        } = camera
        else {
            return Err("XP5 startup returned another processor generation".into());
        };
        let RunFacts {
            firmware,
            state,
            inputs,
            latest_inputs,
            outputs,
            card_write_back,
        } = facts;
        let inputs = inputs.ok_or("XP5 camera has no physical input handle")?;
        for change in &scene_start {
            session.change_scene(change)?;
        }
        if let Some(snapshot) = snapshot {
            snapshot.restore(&mut session)?;
        }
        session
            .board
            .install_discovery_callee_stubs(&callee_stubs)?;
        session.board.set_execution_policy(policy)?;
        if watch_after_ms.is_none() {
            session.board.watch_pcs(&watch_pcs)?;
            session.board.watch_writes(&watch_writes)?;
            session.board.watch_reads(&watch_reads)?;
        }
        let trace = pc_trace
            .as_ref()
            .map(|output| output.begin(&session))
            .transpose()?;
        let fujimod = if mod_specs.is_empty() {
            None
        } else {
            let target = mod_loader::Target {
                id: &firmware.id,
                sha256: &firmware.source_sha256,
                model: fujimod_emulator_cpu::Model::ArmV8A,
            };
            let mut loaded = mod_loader::prepare(target, &mod_specs, |address, word| {
                firmware.expect_word(address, word, "mod patch site")
            })?;
            let mut excluded = firmware
                .regions
                .iter()
                .map(|region| (region.address, region.bytes.len() as u64))
                .collect::<Vec<_>>();
            for preload in &state.preload {
                excluded.push((preload.address, super::manifest::preload_length(preload)?));
            }
            let stubbed: Vec<u64> = callee_stubs.iter().map(|stub| stub.address).collect();
            loaded.place(
                &mod_loader::BoardMachine(&session.board),
                &excluded,
                &stubbed,
            )?;
            Some(loaded)
        };
        for (port, pin, high) in gpio {
            inputs.gpio(&mut session, usize::from(port), usize::from(pin), high)?;
        }
        for (address, value) in untimed_pokes {
            poke_word(&session.board, address, value)?;
        }
        // A handed-over run counts its guest time and budgets from power-on.
        let start = origin
            .as_ref()
            .map_or_else(|| session.board.now(), |(tick, _)| *tick);
        let mut phase = super::phase::PhaseRecorder::open(
            &run_directory,
            wall_start,
            start,
            ticks_per_second,
            &configuration_id,
            &firmware.id,
            policy.name(),
            session.definition["engine"].clone(),
        )?;
        phase.record("guest_start", &session.board, None)?;
        for (delay, key, pressed) in keys {
            let delay_ticks = crate::host::duration_ticks(delay, ticks_per_second);
            inputs.key(
                &mut session,
                start.saturating_add(delay_ticks),
                key,
                pressed,
            )?;
        }
        let millisecond_tick = |ms: u64| {
            start.saturating_add(crate::host::duration_ticks(
                std::time::Duration::from_millis(ms),
                ticks_per_second,
            ))
        };
        for change in settings {
            inputs.set_position(
                &mut session,
                millisecond_tick(change.at_ms),
                &change.control,
                &change.position,
            )?;
            eprintln!(
                "FUJIMOD XP5 set: {}={} at {} ms",
                change.control, change.position, change.at_ms
            );
        }
        let timed_gpio = timed_gpio
            .into_iter()
            .map(|(at_ms, level)| (millisecond_tick(at_ms), at_ms, level))
            .collect();
        let timed_adcs = AdcSchedule::new(adcs, start, ticks_per_second);
        let timed_pokes = timed_pokes
            .into_iter()
            .map(|(at_ms, write)| (millisecond_tick(at_ms), at_ms, write))
            .collect();
        let mut pictures = scene_changes;
        pictures.sort_by_key(|(at_ms, _)| *at_ms);
        let timed_pictures = pictures
            .into_iter()
            .map(|(at_ms, picture)| (millisecond_tick(at_ms), at_ms, picture))
            .collect();
        if hdmi_connect_at_ms.is_some() && !inputs.has_hdmi_transmitter() {
            return Err("--hdmi-connect-at requires a board with an HDMI transmitter".into());
        }
        let hdmi_connect_at = hdmi_connect_at_ms.map(millisecond_tick);
        if usb_enumerate_at_ms.is_some()
            && usb_connect_at_ms.is_none_or(|at| Some(at) > usb_enumerate_at_ms)
        {
            return Err("usb_enumerate needs a usb cable plugged in at or before it".into());
        }
        if usb_client.is_some() && usb_enumerate_at_ms.is_none() {
            return Err("a USB client needs a usb_enumerate action".into());
        }
        let usb_connect_at = usb_connect_at_ms.map(millisecond_tick);
        let usb_enumerate_at = usb_enumerate_at_ms.map(millisecond_tick);
        let watch_after = watch_after_ms.map(|ms| (millisecond_tick(ms), ms));
        let interrupted = Arc::new(AtomicBool::new(false));
        let signal = interrupted.clone();
        ctrlc::set_handler(move || signal.store(true, Ordering::Release))
            .map_err(|error| error.to_string())?;
        let limits = match &origin {
            // A handed-over run's host deadline counts from the start of the
            // run, its EL3 stages included.
            Some((tick, counts)) => crate::host::Limits {
                wall: deadline,
                ..crate::host::Limits::from_boundary(
                    *tick,
                    counts,
                    instruction_limit,
                    limit,
                    ticks_per_second,
                )?
            },
            None => crate::host::Limits::new(&session, instruction_limit, limit, ticks_per_second)?
                .with_wall(wall_seconds),
        };
        let rec_observer = (!discovery && configuration.reference.rec_readiness.is_some())
            .then(crate::xp5_rec::Observer::default);
        eprintln!(
            "FUJIMOD XP5 session configuration={configuration_id} firmware={} policy={} quantum={quantum} run={}",
            firmware.id,
            policy.name(),
            run_directory.display()
        );
        Ok(Self {
            configuration,
            configuration_id,
            firmware: firmware.id.clone(),
            policy,
            session,
            inputs,
            latest_inputs,
            outputs,
            ticks_per_second,
            quantum,
            run_directory: run_directory.clone(),
            start,
            next_status: start
                .saturating_add(crate::host::duration_ticks(status_every, ticks_per_second)),
            status_every,
            next_wall_status: Instant::now() + WALL_STATUS_EVERY,
            slice: (ticks_per_second
                / if policy == ExecutionPolicy::Interactive {
                    100
                } else {
                    1_000
                })
            .clamp(1, 100_000_000),
            patches,
            fujimod,
            interrupted,
            limits,
            save_snapshot,
            screenshot,
            pc_trace: pc_trace.zip(trace),
            dumps,
            hashes,
            card_write_back,
            timed_gpio,
            timed_adcs,
            hdmi_connect_at,
            usb_connect_at,
            usb_enumerate_at,
            usb_client,
            timed_pokes,
            timed_pictures,
            watch_pcs,
            watch_writes,
            watch_reads,
            watch_after,
            frames: Vec::new(),
            latest_frame: None,
            rec_observer,
            phase,
        })
    }

    /// Advance one scheduler window, then publish the run's output and
    /// observations. Returns false once the run has ended: a budget is
    /// spent, the run was interrupted, or the board went quiescent.
    pub fn step(&mut self) -> Result<bool, String> {
        let Self {
            configuration,
            session,
            inputs,
            latest_inputs,
            outputs,
            patches,
            fujimod,
            interrupted,
            limits,
            start,
            ticks_per_second,
            quantum,
            slice,
            next_status,
            status_every,
            next_wall_status,
            frames,
            latest_frame,
            rec_observer,
            timed_gpio,
            timed_adcs,
            hdmi_connect_at,
            usb_connect_at,
            usb_enumerate_at,
            timed_pokes,
            timed_pictures,
            watch_pcs,
            watch_writes,
            watch_reads,
            watch_after,
            policy,
            phase,
            ..
        } = self;
        if limits.reached(session) || interrupted.load(Ordering::Acquire) {
            return Ok(false);
        }
        let now = session.board.now();
        if hdmi_connect_at.is_some_and(|at| now >= at) {
            inputs.hdmi_cable(session, true)?;
            *hdmi_connect_at = None;
        }
        if usb_connect_at.is_some_and(|at| now >= at) {
            inputs.usb_cable(session, true)?;
            *usb_connect_at = None;
            eprintln!("FUJIMOD XP5 usb: cable plugged in (tick {now})");
        }
        let next_patch = patches.advance(&session.board, now, *start, *ticks_per_second)?;
        if let Some(loaded) = fujimod.as_mut() {
            loaded.attach_if_ready(&mod_loader::BoardMachine(&session.board), now)?;
        }
        while let Some(&(at, at_ms, (port, pin, high))) = timed_gpio.front() {
            if at > now {
                break;
            }
            timed_gpio.pop_front();
            inputs.gpio(session, usize::from(port), usize::from(pin), high)?;
            eprintln!(
                "FUJIMOD XP5 gpio: {port}:{pin}={} at {at_ms} ms (tick {now})",
                u8::from(high)
            );
        }
        while let Some(&(at, at_ms, (address, value))) = timed_pokes.front() {
            if at > now {
                break;
            }
            timed_pokes.pop_front();
            poke_word(&session.board, address, value)?;
            eprintln!("FUJIMOD XP5 poke: {address:#x}={value:#x} at {at_ms} ms (tick {now})");
        }
        timed_adcs.advance(now, |channel, sample| {
            let node = session.node(&format!("{:#x}", fujimod_emulator_xp5_io::adc::BASE))?;
            session
                .board
                .edit_capability::<dyn fujimod_emulator_devices::capability::AnalogInputs, _>(
                    node,
                    |adc| adc.set_sample(usize::from(channel), sample),
                )
        })?;
        while timed_pictures.front().is_some_and(|item| item.0 <= now) {
            let (_, at_ms, change) = timed_pictures.pop_front().unwrap();
            session.change_scene(&change)?;
            eprintln!(
                "FUJIMOD XP5 scene: {} at {at_ms} ms (tick {now})",
                change.describe()
            );
        }
        if let Some((at, after_ms)) = *watch_after
            && at <= now
        {
            *watch_after = None;
            session.board.watch_pcs(watch_pcs)?;
            session.board.watch_writes(watch_writes)?;
            session.board.watch_reads(watch_reads)?;
            eprintln!("FUJIMOD XP5 watch-pcs armed at {after_ms} ms (tick {now})");
        }
        // Stop the slice at the next scheduled host action, so it applies at its guest time.
        let until = [
            next_patch,
            *hdmi_connect_at,
            *usb_connect_at,
            *usb_enumerate_at,
            timed_gpio.front().map(|item| item.0),
            timed_adcs.next_tick(),
            timed_pokes.front().map(|item| item.0),
            timed_pictures.front().map(|item| item.0),
            watch_after.map(|item| item.0),
            (*policy == ExecutionPolicy::Interactive
                && *status_every != Duration::ZERO
                && *next_status > now)
                .then_some(*next_status),
        ]
        .into_iter()
        .flatten()
        .fold(now.saturating_add(*slice), u64::min);
        let result = limits.step(session, *quantum, None, Some(until));
        if let Some(next) = latest_inputs
            .as_ref()
            .and_then(|latest| latest.borrow_mut().take())
        {
            *inputs = next;
            *latest_frame = None;
        }
        for line in session.board.take_console() {
            println!("{line}");
        }
        print_write_notes(&session.board, *ticks_per_second);
        print_read_notes(&session.board, *ticks_per_second);
        let window_frames = session.board.take_frames();
        if !window_frames.is_empty()
            && let Some(observer) = rec_observer
            && let Some(readiness) = &configuration.reference.rec_readiness
            && observer.check(session, readiness).is_ok()
        {
            // A fixed-budget run can reach the screen on its last window.
            // Check the readiness words at the boundary that published it.
            for frame in &window_frames {
                observer.frame(frame.output, &frame.rgba);
            }
            if observer.note_shooting_screen(session) {
                *rec_observer = None;
            }
        }
        for frame in window_frames {
            let bank = frame.output;
            let modeled_sequence = frame.sequence;
            *latest_frame = Some(frame.clone());
            frames.push(frame.clone());
            let archive_sequence = outputs.frame(frame)?;
            phase.record(
                "frame",
                &session.board,
                Some((bank, archive_sequence, modeled_sequence)),
            )?;
        }
        let advanced = match result {
            Ok(advanced) => advanced,
            Err(error) => return Err(stop_error(&session.board, *policy, error)),
        };
        if !advanced {
            return Err("board is quiescent without an input or device deadline".into());
        }
        session.board.check_discovery_callee_stubs()?;
        let now = session.board.now();
        // A guest-time cadence goes quiet when the guest advances slowly; report on host time too.
        if Instant::now() >= *next_wall_status {
            phase.record("status", &session.board, None)?;
            let state = session.board.status_observation()?;
            eprintln!(
                "FUJIMOD XP5 status: {}",
                shared_boot_summary(&state, &session.board, *policy)
            );
            *next_wall_status = Instant::now() + WALL_STATUS_EVERY;
        }
        if *status_every != Duration::ZERO && now >= *next_status {
            phase.record("status", &session.board, None)?;
            let state = session.board.status_observation()?;
            eprintln!(
                "FUJIMOD XP5 status: {}",
                shared_boot_summary(&state, &session.board, *policy)
            );
            *next_status = now.saturating_add(crate::host::duration_ticks(
                *status_every,
                *ticks_per_second,
            ));
        }
        Ok(true)
    }

    pub fn board(&self) -> &Board {
        &self.session.board
    }

    /// Run the scripted host enumeration once its guest time is reached and
    /// report what the device answered. A failure is reported, not fatal, so
    /// the run's other outputs stay comparable.
    pub fn enumerate_usb_when_due(&mut self) {
        let now = self.session.board.now();
        if !self.usb_enumerate_at.is_some_and(|at| now >= at) {
            return;
        }
        self.usb_enumerate_at = None;
        let result = (|| -> Result<_, String> {
            let ports = self.session.usb_ports();
            let [port] = ports.as_slice() else {
                return Err(format!("this camera has {} USB ports", ports.len()));
            };
            let port = port.clone();
            let client = self.usb_client.take();
            let mut guest = UsbRun(self);
            let mut host = fujimod_emulator_session::usb_host::UsbHost::new(
                &mut guest,
                &port,
                USB_HOST_TIMEOUT,
            )?;
            let found = host.enumerate()?;
            if let Some(client) = client {
                serve_usb_client(&mut host, &client);
            }
            Ok(found)
        })();
        let at = self.session.board.now();
        match result {
            Ok(found) => {
                let hex =
                    |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
                eprintln!(
                    "FUJIMOD XP5 usb: enumerated (tick {now}..{at}) device={} manufacturer={:?} product={:?} serial_present={}",
                    hex(&found.device),
                    found.manufacturer,
                    found.product,
                    found.serial.is_some()
                );
                for (n, configuration) in found.configurations.iter().enumerate() {
                    eprintln!("FUJIMOD XP5 usb: configuration[{n}]={}", hex(configuration));
                }
            }
            Err(error) => {
                eprintln!("FUJIMOD XP5 usb: enumeration failed (tick {now}..{at}): {error}")
            }
        }
    }

    pub fn board_mut(&mut self) -> &mut Board {
        &mut self.session.board
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn session_mut(&mut self) -> &mut Session {
        &mut self.session
    }

    pub fn inputs(&self) -> &fujimod_emulator_xp5_board::session::Inputs {
        &self.inputs
    }

    /// The session and its physical input handle, borrowed together for one input change.
    pub fn parts_mut(&mut self) -> (&mut Session, &fujimod_emulator_xp5_board::session::Inputs) {
        (&mut self.session, &self.inputs)
    }

    pub fn take_frames(&mut self) -> Vec<Frame> {
        std::mem::take(&mut self.frames)
    }

    /// The last LCD image shown, for a frontend that joins a running session.
    pub fn latest_frame(&self) -> Option<Frame> {
        self.latest_frame.clone()
    }

    pub fn now(&self) -> u64 {
        self.session.board.now()
    }

    pub fn configuration_id(&self) -> &str {
        &self.configuration_id
    }

    pub fn body_id(&self) -> &str {
        &self.configuration.configuration.body_id
    }

    pub fn configuration(&self) -> &ResolvedConfiguration {
        &self.configuration
    }

    pub fn firmware_id(&self) -> &str {
        &self.firmware
    }

    pub fn quantum(&self) -> usize {
        self.quantum
    }

    pub fn ticks_per_second(&self) -> u64 {
        self.ticks_per_second
    }

    /// Finish the board and the outputs, record the board state, then dump
    /// and trace. Every end of a run comes here, so a run that stopped with
    /// `outcome` still leaves its records.
    pub fn finish(self, outcome: Result<(), String>) -> Result<Value, String> {
        let Self {
            configuration,
            configuration_id,
            firmware,
            policy,
            mut session,
            outputs,
            run_directory,
            save_snapshot,
            screenshot,
            pc_trace,
            dumps,
            hashes,
            card_write_back,
            fujimod,
            interrupted,
            limits,
            ticks_per_second,
            mut phase,
            ..
        } = self;
        let stop_reason = if interrupted.load(Ordering::Acquire) {
            crate::host::StopReason::Other
        } else {
            limits
                .stop_reason(&session)
                .unwrap_or(crate::host::StopReason::Other)
        };
        eprintln!("FUJIMOD XP5 end: {}", stop_reason.name());
        let phase_write = phase.record_end(
            &session.board,
            outcome.is_ok(),
            stop_reason.name(),
            outcome.as_ref().err().map(String::as_str),
        );
        print_write_notes(&session.board, ticks_per_second);
        print_read_notes(&session.board, ticks_per_second);
        let trace_write = pc_trace.map_or(Ok(()), |(output, trace)| output.write(trace));
        let snapshot_write = save_snapshot
            .as_ref()
            .map_or(Ok(()), |path| crate::save_snapshot(&session, path));
        let board_finish = session.board.finish();
        let card_write = card_write_back
            .iter()
            .try_for_each(|back| back.write(&session));
        let output_finish =
            screenshot.map_or_else(|| outputs.finish(), |path| outputs.screenshot(&path));
        let state = session.board.status_observation()?;
        let state_write = crate::state_artifact::write_board(
            &run_directory.join("board-state.json"),
            &session.board,
        )
        .map(|_| ());
        post_mortem(&session.board, &run_directory, &dumps, &hashes);
        if let Some(loaded) = &fujimod {
            let report = loaded.report(&mod_loader::BoardMachine(&session.board));
            eprintln!("FUJIMOD XP5 mod status: {report}");
            if let Err(error) =
                std::fs::write(run_directory.join("mod-status.json"), report.to_string())
            {
                eprintln!("FUJIMOD XP5 mod-status.json failed: {error}");
            }
        }
        let cleanup = [
            ("phase timing", phase_write),
            ("snapshot", snapshot_write),
            ("PC trace", trace_write),
            ("board", board_finish),
            ("outputs", output_finish),
            ("board state", state_write),
            ("card image", card_write),
        ]
        .into_iter()
        .filter_map(|(name, result)| result.err().map(|error| format!("{name}={error}")))
        .collect::<Vec<_>>();
        if let Err(error) = outcome {
            return Err(if cleanup.is_empty() {
                error
            } else {
                format!("{error}; cleanup: {}", cleanup.join(", "))
            });
        }
        if !cleanup.is_empty() {
            return Err(format!("cleanup: {}", cleanup.join(", ")));
        }
        Ok(json!({
            "engine": session.definition["engine"],
            "cpu_backend": crate::cpu_backend(&configuration),
            "configuration": configuration_id,
            "firmware": firmware,
            "instructions": session.board.instruction_counts(),
            "now": session.board.now(),
            "stop_reason": stop_reason.name(),
            "run_report": session.board.run_report()?,
            "discovery_callee_stubs": session.board.discovery_callee_stubs(),
            "run_directory": run_directory,
            "state": shared_boot_summary(&state, &session.board, policy),
        }))
    }
}

/// The board's refusal, with where every core stood, for run records.
fn stop_error(board: &Board, policy: ExecutionPolicy, error: String) -> String {
    let state = match board.status_observation() {
        Ok(state) => state,
        Err(observation) => return format!("{error}; status observation: {observation}"),
    };
    eprintln!(
        "FUJIMOD XP5 stop: {}",
        shared_boot_summary(&state, board, policy)
    );
    let stop_site = state["bus"]["frontier"]
        .as_array()
        .and_then(|frontier| frontier.last());
    let stop_core = stop_site
        .and_then(|site| site["cpu"].as_u64())
        .and_then(|core| usize::try_from(core).ok());
    let mut error = error;
    if let Some(site) = stop_site
        && let (Some(tick), Some(pc)) = (site["tick"].as_u64(), site["pc"].as_u64())
    {
        error = format!("{error}; tick={tick} PC={pc:#x}");
    }
    if let Some(core) = stop_core {
        let lr_register = if core == 4 {
            fujimod_emulator_cpu::Register::Arm32(fujimod_emulator_cpu::arm::Register::R(14))
        } else {
            fujimod_emulator_cpu::Register::X(30)
        };
        if let Ok(lr) = board.read_register(core, lr_register) {
            error = format!("{error}; CPU{core} LR={lr:#x}");
        }
    }
    error
}

/// Run the boot described by `run` until a budget, an interrupt or a stop.
pub fn run_boot(run: Run) -> Result<Value, String> {
    let mut host = RunHost::open(run)?;
    let outcome = loop {
        match host.step() {
            Ok(true) => {
                drop(host.take_frames());
                host.enumerate_usb_when_due();
            }
            Ok(false) => break Ok(()),
            Err(error) => break Err(error),
        }
    };
    host.finish(outcome)
}

/// Wall time the scripted USB host waits for one device step; the guest runs
/// far slower than a camera, so this is generous.
const USB_HOST_TIMEOUT: Duration = Duration::from_secs(600);

/// The run as the USB host's guest: waiting advances it one slice.
struct UsbRun<'a>(&'a mut RunHost);

impl fujimod_emulator_session::usb_host::UsbGuest for UsbRun<'_> {
    fn session(&self) -> &Session {
        &self.0.session
    }

    fn session_mut(&mut self) -> &mut Session {
        &mut self.0.session
    }

    fn settle(&mut self) -> Result<(), String> {
        if self.0.step()? {
            drop(self.0.take_frames());
            Ok(())
        } else {
            Err("the run ended while the USB host waited".into())
        }
    }
}

/// Limit the memory allocated for any one physical dump.
pub const DUMP_LIMIT: u64 = 16 << 20;

fn parse_ranges(option: &str, spec: &str) -> Result<Vec<(u64, u64)>, String> {
    spec.split(';')
        .filter(|item| !item.trim().is_empty())
        .map(|item| {
            let (address, length) = item
                .split_once(':')
                .ok_or_else(|| format!("{option} item {item:?} is not ADDR:LEN"))?;
            let address = parse_number(address.trim())?;
            let length = parse_number(length.trim())?;
            if length == 0 || address.checked_add(length).is_none() {
                return Err(format!("{option} range {item:?} is empty or overflows"));
            }
            Ok((address, length))
        })
        .collect()
}

/// Print the `--watch-reads` notes recorded since the last call.
fn print_read_notes(board: &fujimod_emulator::board::Board, ticks_per_second: u64) {
    let (notes, dropped) = board.take_read_notes();
    for note in notes {
        eprintln!("FUJIMOD XP5 read: {}", note.line(ticks_per_second));
    }
    if dropped > 0 {
        eprintln!("FUJIMOD XP5 read: {dropped} more watched reads were not recorded (note bound)");
    }
}

/// Print the `--watch-writes` notes recorded since the last call.
fn print_write_notes(board: &fujimod_emulator::board::Board, ticks_per_second: u64) {
    let (notes, dropped) = board.take_write_notes();
    for note in notes {
        eprintln!("FUJIMOD XP5 write: {}", note.line(ticks_per_second));
    }
    if dropped > 0 {
        eprintln!(
            "FUJIMOD XP5 write: {dropped} more watched writes were not recorded (note bound)"
        );
    }
}

fn parse_dumps(spec: &str) -> Result<Vec<(u64, usize)>, String> {
    let mut dumps = Vec::new();
    for (address, length) in parse_ranges("--dump", spec)? {
        if length > DUMP_LIMIT {
            return Err(format!("--dump length {length:#x} exceeds {DUMP_LIMIT:#x}"));
        }
        if dumps.iter().any(|(known, _)| *known == address) {
            return Err(format!("--dump address {address:#x} repeats"));
        }
        dumps.push((address, length as usize));
    }
    Ok(dumps)
}

fn print_hashes(
    board: &fujimod_emulator::board::Board,
    run_directory: &Path,
    ranges: &[(u64, u64)],
) {
    if ranges.is_empty() {
        return;
    }
    let mut lines = String::new();
    for &(address, length) in ranges {
        let line = board.range_digest(address, length).to_string();
        eprintln!("FUJIMOD XP5 hash: {line}");
        lines += &(line + "\n");
    }
    if let Err(error) = std::fs::write(run_directory.join("hash.jsonl"), lines) {
        eprintln!("FUJIMOD XP5 hash: {error}");
    }
}

/// Writes the requested dumps and prints the recorded PC entries; failures are logged, not returned.
fn post_mortem(
    board: &fujimod_emulator::board::Board,
    run_directory: &Path,
    dumps: &[(u64, usize)],
    hashes: &[(u64, u64)],
) {
    print_hashes(board, run_directory, hashes);
    for &(address, length) in dumps {
        let mut bytes = vec![0u8; length];
        let path = run_directory.join(format!("dump-{address:x}.bin"));
        match board
            .inspect_physical(address, &mut bytes)
            .map_err(|error| error.to_string())
            .and_then(|()| std::fs::write(&path, &bytes).map_err(|error| error.to_string()))
        {
            Ok(()) => eprintln!(
                "FUJIMOD XP5 dump: {address:#x}+{length:#x} -> {}",
                path.display()
            ),
            Err(error) => eprintln!("FUJIMOD XP5 dump {address:#x}+{length:#x} failed: {error}"),
        }
    }
    for entry in board.pc_entries() {
        eprintln!("FUJIMOD XP5 pc-entry: {entry}");
    }
}

/// Perform a client's requests until it hangs up. A failed request is
/// returned to the client, which decides whether to go on.
fn serve_usb_client(
    host: &mut fujimod_emulator_session::usb_host::UsbHost<'_>,
    client: &UsbClient,
) {
    let mut served = 0usize;
    while let Ok((request, reply)) = client.recv() {
        let result = match request {
            UsbRequest::ControlOut { setup, data } => {
                host.control_out(setup, &data).map(|_| Vec::new())
            }
            UsbRequest::ControlIn { setup, length } => host.control_in(setup, length),
            UsbRequest::BulkOut { endpoint, data } => {
                host.bulk_out(endpoint, &data).map(|_| Vec::new())
            }
            UsbRequest::BulkIn { endpoint, length } => host.bulk_in(endpoint, length),
        };
        if let Err(error) = &result {
            eprintln!("FUJIMOD XP5 usb: request {served} failed: {error}");
        }
        served += 1;
        if reply.send(result).is_err() {
            break;
        }
    }
    eprintln!("FUJIMOD XP5 usb: client finished after {served} requests");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adc_schedule_orders_external_levels_at_relative_guest_ticks() {
        use fujimod_emulator_devices::capability::AnalogInputs;
        let mut adc = fujimod_emulator_xp5_io::adc::Adc::new([4095; 15]).unwrap();
        // Deliberately out of order; same-time changes retain their input order.
        let mut schedule = AdcSchedule::new(
            vec![(20, 2, 900), (0, 3, 0), (10, 2, 100), (10, 2, 200)],
            500,
            2_000,
        );
        let mut applied = Vec::new();
        for (now, deadline, expected) in [
            (499, Some(500), 4095),
            (500, Some(520), 4095),
            (519, Some(520), 4095),
            (520, Some(540), 200),
            (539, Some(540), 200),
            (540, None, 900),
        ] {
            schedule
                .advance(now, |channel, sample| {
                    adc.set_sample(usize::from(channel), sample)?;
                    applied.push((now, channel, sample));
                    Ok(())
                })
                .unwrap();
            assert_eq!(schedule.next_tick(), deadline);
            assert_eq!(adc.samples()[2], expected);
            for channel in (0..15).filter(|channel| ![2, 3].contains(channel)) {
                assert_eq!(adc.samples()[channel], 4095);
            }
        }
        assert_eq!(adc.samples()[3], 0);
        assert_eq!(
            applied,
            [(500, 3, 0), (520, 2, 100), (520, 2, 200), (540, 2, 900)]
        );
    }

    #[test]
    fn adc_schedule_preserves_device_bounds_and_a_failed_action() {
        use fujimod_emulator_devices::capability::AnalogInputs;
        for (channel, sample) in [(15, 0), (255, 4095), (0, 4096), (14, u16::MAX)] {
            let mut adc = fujimod_emulator_xp5_io::adc::Adc::new([123; 15]).unwrap();
            let mut schedule = AdcSchedule::new(vec![(0, channel, sample), (1, 1, 0)], 7, 1000);
            assert!(
                schedule
                    .advance(8, |channel, sample| {
                        adc.set_sample(usize::from(channel), sample)
                    })
                    .is_err()
            );
            assert_eq!(adc.samples(), vec![123; 15]);
            assert_eq!(schedule.next_tick(), Some(7));
            assert_eq!(schedule.events.len(), 2);
        }
        let mut adc = fujimod_emulator_xp5_io::adc::Adc::new([123; 15]).unwrap();
        let mut schedule = AdcSchedule::new(vec![(0, 0, 0), (0, 14, 4095)], 0, 1000);
        schedule
            .advance(0, |channel, sample| {
                adc.set_sample(usize::from(channel), sample)
            })
            .unwrap();
        assert_eq!(adc.samples()[0], 0);
        assert_eq!(adc.samples()[14], 4095);
        assert_eq!(schedule.next_tick(), None);
    }

    #[test]
    fn adc_schedule_uses_saturating_guest_time_conversion() {
        let schedule = AdcSchedule::new(vec![(u64::MAX, 0, 0)], 100, u64::MAX);
        assert_eq!(schedule.next_tick(), Some(u64::MAX));
        assert_eq!(AdcSchedule::new(Vec::new(), 100, 1000).next_tick(), None);
    }

    #[test]
    fn new_control_key_names_parse() {
        for (name, key) in [
            ("AEL", Key::AeLock),
            ("AFON", Key::AfOn),
            ("STICK_UL", Key::StickUpLeft),
            ("STICK_UR", Key::StickUpRight),
            ("STICK_DL", Key::StickDownLeft),
            ("STICK_DR", Key::StickDownRight),
            ("REAR_PUSH", Key::RearPush),
            ("FRONT_PUSH", Key::FrontPush),
            ("REAR+", Key::RearPlus),
            ("FRONT-", Key::FrontMinus),
            ("FN_DIAL+", Key::FnDialPlus),
            ("FN_DIAL-", Key::FnDialMinus),
        ] {
            assert_eq!(Key::parse(name), Ok(key), "{name}");
        }
        let edges = crate::host::parse_keys(None, Some("100:REAR+,200:AEL:300")).unwrap();
        let names: Vec<_> = edges
            .iter()
            .map(|edge| (edge.delay.as_millis(), edge.name.as_str(), edge.pressed))
            .collect();
        assert_eq!(
            names,
            [
                (100, "REAR+", true),
                (200, "AEL", true),
                (250, "REAR+", false),
                (500, "AEL", false)
            ]
        );
    }
}
