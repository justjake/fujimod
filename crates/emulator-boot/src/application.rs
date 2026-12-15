//! Application-profile startup plans with caller-selected firmware and media.
use crate::host::Memory;
use crate::{graph::ProcessorStart, xpp};
use fujimod_catalog_configuration::{RunConfiguration, RunEngine, RunInputs};
use fujimod_catalog_controls::facts::ConfigurationLocation;
use fujimod_catalog_resolution::ResolvedConfiguration;
use fujimod_catalog_wiring::DialCounter;
use fujimod_emulator::board::bus::Mode;
use fujimod_emulator_controls::Calibration;
use fujimod_emulator_cpu::Register;
use fujimod_emulator_devices::graphics::scanout::Frame;
use fujimod_emulator_session::{
    Session,
    power_cycle::{ColdBoot, ColdEpoch},
};
use fujimod_emulator_xp4_board as xp4;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

/// A portable application entry. Resolve the complete board and startup records
/// from the bundled catalog, never from a host-supplied file or device graph.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CatalogStartup {
    pub configuration_id: String,
    /// Override the mounted state of the catalog lens for this session only.
    pub lens_mounted: Option<bool>,
    #[serde(default)]
    pub overlays: Vec<String>,
    /// Initial settings supported by the selected firmware's flash journal.
    #[serde(default)]
    pub settings: BTreeMap<String, String>,
}

pub struct CatalogCamera {
    pub camera: crate::Camera,
    pub firmware_id: String,
    pub update_sha256: String,
    pub storage: fujimod_emulator_session::durable::Spec,
    pub controls: Option<CatalogControls>,
}

/// The physical panel must be rebuilt with the firmware's loaded thresholds
/// once the host releases its boot inputs, including after each cold start.
pub struct CatalogControls {
    selection: Box<fujimod_catalog::reference::ResolvedSelection>,
    ticks_per_second: u64,
}

impl CatalogControls {
    pub fn connect(&self, session: &mut Session) -> Result<(), String> {
        let provisional = session.controls.take();
        let driver = session.contact_driver.take();
        match fujimod_emulator_controls::connect(session, &self.selection, self.ticks_per_second) {
            Ok(_) => Ok(()),
            Err(error) => {
                session.controls = provisional;
                session.contact_driver = driver;
                Err(error)
            }
        }
    }
}

impl CatalogStartup {
    fn resolve(&self) -> Result<ResolvedConfiguration, String> {
        // Match the native library's resolution for bodies that declare an
        // application startup but need no separate emulator run configuration.
        let id = &self.configuration_id;
        let mut resolved = if RunConfiguration::bundled_ids().any(|name| name == id) {
            ResolvedConfiguration::with_overlays(id, &self.overlays)?
        } else if self.overlays.is_empty() {
            ResolvedConfiguration::from_records(id)?
        } else {
            return Err(format!("{id} has no run configuration for overlays"));
        };
        if let Some(mounted) = self.lens_mounted {
            let mount = resolved
                .reference
                .body
                .hardware
                .as_mut()
                .and_then(|hardware| hardware.xp4_lens_mount.as_mut())
                .ok_or_else(|| format!("{id} has no selectable application lens mount"))?;
            mount.mounted = mounted;
        }
        Ok(resolved)
    }

    pub fn open(
        self,
        update: Vec<u8>,
        policy: fujimod_emulator_cpu::ExecutionPolicy,
    ) -> Result<CatalogCamera, String> {
        let resolved = self.resolve()?;
        let inputs = match crate::startup_path(&resolved)? {
            crate::StartupPath::Application if resolved.reference.application_startup.is_some() => {
                crate::StartupInputs::Application(Startup {
                    update: crate::FirmwareFile::Bytes(update),
                    camera_settings: self.settings,
                    ..Default::default()
                })
            }
            #[cfg(feature = "xp5-loader")]
            crate::StartupPath::Xp5
                if matches!(
                    resolved.start,
                    fujimod_catalog_configuration::RunStart::Loader
                        | fujimod_catalog_configuration::RunStart::Setup
                ) && crate::xp5::boot_rom_use(
                    &resolved.configuration.firmware_id,
                    resolved.start,
                ) != crate::BootRomUse::Required =>
            {
                crate::StartupInputs::Xp5(crate::xp5::Startup {
                    update: crate::FirmwareFile::Bytes(update),
                    camera_settings: self.settings,
                    mode: Mode::Strict,
                    execution_policy: policy,
                    manifest: None,
                    boot_rom: None,
                    cards: Default::default(),
                    scene: None,
                    output: None,
                    quantum: None,
                    flash_seeds: Vec::new(),
                    handover: None,
                })
            }
            _ => {
                return Err(format!(
                    "{} has no catalog application startup",
                    self.configuration_id
                ));
            }
        };
        // Native XP5 runs can request Apple Hypervisor. A portable catalog
        // session must also run on hosts without a virtualization service.
        #[cfg(feature = "xp5-loader")]
        let resolved = if matches!(&inputs, crate::StartupInputs::Xp5(_)) {
            let mut portable = resolved;
            portable.override_engine(RunEngine::Unicorn)?;
            portable
        } else {
            resolved
        };
        let firmware = &resolved.reference.firmware;
        let firmware_id = firmware.id.clone();
        let update_sha256 = firmware
            .update
            .as_ref()
            .ok_or("firmware has no update identity")?
            .sha256
            .clone();
        let selection = Box::new(resolved.reference.clone());
        let mut camera = crate::open(resolved, inputs)?;
        camera.session.board.set_execution_policy(policy)?;
        let (storage, _) = crate::catalog_media(&camera.session, &selection.body.durable_media)?;
        // XP5 installs the physical ladder panel as part of board creation.
        // Only provision a calibrated panel for boards that still need one.
        let controls = if camera.session.controls.is_none() {
            fujimod_emulator_controls::connect_provisional(
                &mut camera.session,
                &selection,
                camera.ticks_per_second,
            )?;
            Some(CatalogControls {
                selection,
                ticks_per_second: camera.ticks_per_second,
            })
        } else {
            None
        };
        Ok(CatalogCamera {
            controls,
            camera,
            firmware_id,
            update_sha256,
            storage,
        })
    }
}

/// A checked emulation plan and explicit update file.
#[derive(Default)]
pub struct Startup {
    pub update: crate::FirmwareFile,
    /// Optional XP4 boot ROM for booting a flash-loader SD card (`ffinit.bin` / `ffboot.bin`) from ROM reset.
    pub boot_rom: Option<crate::FirmwareFile>,
    /// A caller's startup plan in place of the firmware's catalog application
    /// startup.
    pub plan: Option<PathBuf>,
    pub discovery: bool,
    pub quantum: Option<usize>,
    pub card_image: Option<PathBuf>,
    /// Preserved SD card medium for slot 1 (e.g. across an in-place power cycle),
    /// bypassing `card_image` and `card_files`.
    pub card_medium: Option<fujimod_emulator_devices::parts::sd_card::Card>,
    pub card_files: Vec<(String, crate::media::CardFile)>,
    /// Preserved XP4 internal NOR flash bytes (e.g. across an in-place power cycle),
    /// bypassing pristine NOR construction and initial `camera_settings` seeding.
    pub nor: Option<Vec<u8>>,
    /// Preserved 16-byte battery-backed power-controller profile header (registers
    /// 48..=55), carried alongside `nor` across an in-place power cycle.
    pub profile_header: Option<[u8; 16]>,
    /// The run's card for SD slot 2, which fills the body's second SD host
    /// (XP4); `None` leaves that slot as the catalog declares it.
    pub second_card: Option<crate::media::CardInsert>,
    /// Initial settings for the catalog profile or an XP4 plan’s NOR journal.
    pub camera_settings: BTreeMap<String, String>,
    /// Execution policy (`Exact` or `Interactive`).
    pub execution_policy: fujimod_emulator_cpu::ExecutionPolicy,
}

/// Application startup facts. File references are relative to the plan's directory.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanFile {
    configuration_id: String,
    flash: Option<PathBuf>,
    #[serde(default)]
    images: Vec<Image>,
    #[serde(default)]
    card_files: BTreeMap<String, PathBuf>,
    board: Plan,
}

/// A start's board plan and the card files it brings.
struct Document {
    card_files: BTreeMap<String, Vec<u8>>,
    board: Plan,
}

/// The images, NOR contents and assets of a start, beside its plan.
type StartParts = (
    Document,
    Option<Vec<u8>>,
    Vec<(u64, Vec<u8>)>,
    BTreeMap<String, Vec<u8>>,
);

/// The start the firmware's catalog application startup declares, built from
/// the update: the images the stock loader places, its boot-information
/// block, the NOR contents and the statistics buffers the processor reads.
fn catalog_start(resolved: &ResolvedConfiguration, update: Vec<u8>) -> Result<StartParts, String> {
    use fujimod_catalog::application_startup::{ApplicationKind, ImageEncoding};
    let firmware = &resolved.reference.firmware.id;
    let startup = resolved
        .reference
        .application_startup
        .as_ref()
        .ok_or_else(|| {
            format!("firmware {firmware} declares no application startup; name an application plan")
        })?;
    // The verified input is owned here. Decode in place so startup does not
    // keep a second full update in the browser's linear memory.
    let mut inverted = update;
    for byte in &mut inverted {
        *byte = !*byte;
    }
    let digest = |data: &[u8]| format!("{:x}", Sha256::digest(data));
    let extent = |offset: u64, size: u64| {
        usize::try_from(offset)
            .ok()
            .zip(usize::try_from(size).ok())
            .and_then(|(offset, size)| inverted.get(offset..offset.checked_add(size)?))
            .ok_or_else(|| format!("firmware {firmware} start reads past its update"))
    };
    let mut images = Vec::with_capacity(startup.images.len() + 1);
    for image in &startup.images {
        let data = match image.encoding {
            ImageEncoding::Raw => extent(image.dat_offset, image.size)?.to_vec(),
            ImageEncoding::Method4 => {
                let start = usize::try_from(image.dat_offset)
                    .ok()
                    .filter(|start| *start < inverted.len())
                    .ok_or_else(|| format!("firmware {firmware} start reads past its update"))?;
                let (mut data, _) = fujimod_firmware::decompress(&inverted[start..])
                    .map_err(|error| format!("firmware {firmware} image: {error}"))?;
                if (data.len() as u64) < image.size {
                    return Err(format!(
                        "firmware {firmware} image at {:#x} decodes short",
                        image.address
                    ));
                }
                data.truncate(image.size as usize);
                data
            }
        };
        if digest(&data) != image.sha256 {
            return Err(format!(
                "firmware {firmware} image at {:#x} differs from its declared SHA-256",
                image.address
            ));
        }
        images.push((image.address, data));
    }
    let handoff = startup.handoff_block();
    if digest(&handoff) != startup.loader_handoff.sha256 {
        return Err(format!(
            "firmware {firmware} boot-information block differs from its declared SHA-256"
        ));
    }
    images.push((startup.loader_handoff.address, handoff));
    let flash = startup
        .flash
        .as_ref()
        .map(|flash| {
            let data = extent(flash.dat_offset, flash.size)?.to_vec();
            if digest(&data) != flash.sha256 {
                return Err(format!(
                    "firmware {firmware} NOR contents differ from their declared SHA-256"
                ));
            }
            Ok(data)
        })
        .transpose()?;
    let core: Vec<(Register, u64)> = startup
        .registers
        .iter()
        .map(|(register, value)| {
            serde_json::to_value(register)
                .and_then(serde_json::from_value::<Register>)
                .map(|register| (register, *value))
                .map_err(|error| format!("firmware {firmware} entry register: {error}"))
        })
        .collect::<Result<_, _>>()?;
    let registers = vec![core; startup.cores as usize];
    let (board, assets) = match startup.kind {
        ApplicationKind::Xp4 => (
            Plan::Xp4 {
                registers,
                labels: startup.labels.clone(),
            },
            BTreeMap::new(),
        ),
        ApplicationKind::Xpp => {
            let assets = startup
                .assets
                .iter()
                .map(|name| {
                    fujimod_catalog_configuration::bundled_asset(name)
                        .map(|bytes| (name.clone(), bytes.to_vec()))
                        .ok_or_else(|| format!("firmware {firmware} start names no asset {name}"))
                })
                .collect::<Result<BTreeMap<_, _>, String>>()?;
            (
                Plan::Xpp {
                    registers,
                    sub_cpu_registers: Vec::new(),
                    assets: BTreeMap::new(),
                },
                assets,
            )
        }
    };
    Ok((
        Document {
            card_files: BTreeMap::new(),
            board,
        },
        flash,
        images,
        assets,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Image {
    address: u64,
    file: PathBuf,
    sha256: String,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Plan {
    /// Each core's reset registers and the entry labels the firmware image
    /// adds; the board itself comes from the catalog.
    Xp4 {
        registers: Vec<Vec<(Register, u64)>>,
        #[serde(default)]
        labels: Vec<u64>,
    },
    Xpp {
        registers: Vec<Vec<(Register, u64)>>,
        #[serde(default)]
        sub_cpu_registers: Vec<(u8, u8)>,
        #[serde(default)]
        assets: BTreeMap<String, PathBuf>,
    },
}

/// An application-profile board: a shared session for every processor.
pub enum Board {
    Shared(Box<Session>),
}

impl crate::host::Memory for Board {
    fn read(&self, address: u64, bytes: &mut [u8]) -> Result<(), String> {
        match self {
            Self::Shared(session) => session.board.inspect_physical(address, bytes),
        }
    }

    fn write(&self, address: u64, bytes: &[u8]) -> Result<(), String> {
        match self {
            Self::Shared(session) => session.board.write_physical(address, bytes),
        }
    }
}

#[cfg(all(feature = "xp5-startup", not(target_arch = "wasm32")))]
impl crate::mod_loader::Machine for Board {
    fn arm32_core_count(&self) -> usize {
        match self {
            Self::Shared(session) => {
                crate::mod_loader::BoardMachine(&session.board).arm32_core_count()
            }
        }
    }

    fn arm32_translate(
        &self,
        core: usize,
        address: u64,
        access: fujimod_emulator_cpu::Access,
    ) -> Result<u64, String> {
        match self {
            Self::Shared(session) => crate::mod_loader::BoardMachine(&session.board)
                .arm32_translate(core, address, access),
        }
    }

    fn arm32_mmu_enabled(&self, core: usize) -> Result<bool, String> {
        match self {
            Self::Shared(session) => {
                crate::mod_loader::BoardMachine(&session.board).arm32_mmu_enabled(core)
            }
        }
    }
}

/// The electrical input a named key drives on an application-profile board.
pub enum KeyWire {
    Digital(fujimod_catalog_wiring::DigitalKey),
    Analog(fujimod_catalog_wiring::AnalogKey),
    /// One step of a command dial; a press turns it, a release does nothing.
    Dial(fujimod_catalog_wiring::DialStep),
    /// A switch position read from several GPIO contacts together; a press
    /// sets every contact, and a release leaves the switch where it is.
    Contacts(fujimod_catalog_wiring::ContactPattern),
}

impl KeyWire {
    /// The direct GPIO contact, ADC band, contact pattern or command-dial step
    /// the catalog declares for a key.
    pub fn resolve(
        selection: &fujimod_catalog::reference::ResolvedSelection,
        name: &str,
    ) -> Result<Self, String> {
        if let Some(key) = fujimod_catalog_wiring::digital_key(selection, name)? {
            return Ok(Self::Digital(key));
        }
        if let Some(key) = fujimod_catalog_wiring::analog_key(selection, name)? {
            return Ok(Self::Analog(key));
        }
        if let Some(pattern) = fujimod_catalog_wiring::contact_pattern(selection, name)? {
            return Ok(Self::Contacts(pattern));
        }
        fujimod_catalog_wiring::dial_step(selection, name)?
            .map(Self::Dial)
            .ok_or_else(|| {
                format!(
                    "{name} has no declared GPIO contact, ADC band, contact pattern or dial step"
                )
            })
    }
}

/// The configuration block the firmware running on a board has loaded.
struct LoadedConfiguration<'a> {
    board: &'a Board,
    base: u64,
}

impl<'a> LoadedConfiguration<'a> {
    fn new(board: &'a Board, location: ConfigurationLocation) -> Result<Self, String> {
        let base = match location {
            ConfigurationLocation::Direct { address } => address,
            ConfigurationLocation::Pointer { address } => {
                let mut word = [0; 4];
                board.read(address, &mut word)?;
                u64::from(u32::from_le_bytes(word))
            }
        };
        if base == 0 {
            return Err("the firmware has not loaded its configuration yet".into());
        }
        Ok(Self { board, base })
    }
}

impl Calibration for LoadedConfiguration<'_> {
    fn bytes(&self, offset: u32, length: usize) -> Option<Vec<u8>> {
        let mut bytes = vec![0; length];
        self.board
            .read(self.base.checked_add(u64::from(offset))?, &mut bytes)
            .ok()?;
        Some(bytes)
    }
}

impl Board {
    pub fn gpio_input(&mut self, port: u8, pin: u8, high: bool) -> Result<(), String> {
        match self {
            Self::Shared(session) => {
                fujimod_emulator_xpp::board::gpio_input(session, port, pin, high)
            }
        }
    }

    pub fn adc_input(&mut self, channel: u8, sample: u16) -> Result<(), String> {
        match self {
            Self::Shared(session) => {
                use fujimod_emulator_devices::capability::AnalogInputs;
                let node = session
                    .node("xp4-adc")
                    .or_else(|_| session.node("xpp-adc"))
                    .or_else(|_| session.node("adc"))
                    .map_err(|_| "application ADC inputs are not wired")?;
                session
                    .board
                    .edit_capability::<dyn AnalogInputs, _>(node, |adc| {
                        adc.set_sample(usize::from(channel), sample)
                    })
            }
        }
    }

    /// The sample an ADC channel reads now.
    fn adc_sample(&self, channel: u8) -> Option<u16> {
        match self {
            Self::Shared(session) => {
                use fujimod_emulator_devices::capability::AnalogInputs;
                let node = session
                    .node("xp4-adc")
                    .or_else(|_| session.node("xpp-adc"))
                    .or_else(|_| session.node("adc"))
                    .ok()?;
                session
                    .board
                    .inspect_capability::<dyn AnalogInputs, _>(node, |adc| {
                        Ok(adc.samples().get(usize::from(channel)).copied())
                    })
                    .ok()
                    .flatten()
            }
        }
    }

    /// Queue `edges` quadrature edges on the command dial wired to a
    /// countdown-timer channel.
    pub fn turn_dial(&mut self, channel: u8, edges: i32) -> Result<(), String> {
        match self {
            Self::Shared(session) => fujimod_emulator_xp4_board::shared::turn_countdown_dial(
                session,
                usize::from(channel),
                edges,
            ),
        }
    }

    /// Present a key pressed or released. ADC bands whose bounds live in the
    /// firmware's configuration are read from the block the firmware has loaded.
    pub fn key_input(&mut self, wire: &KeyWire, pressed: bool) -> Result<(), String> {
        match wire {
            KeyWire::Digital(key) => self.gpio_input(key.port, key.pin, key.active == pressed),
            KeyWire::Analog(key) => {
                let calibration = key
                    .calibration
                    .map(|location| LoadedConfiguration::new(self, location))
                    .transpose()?;
                let (down, up) = fujimod_emulator_controls::adc_levels_from(
                    key,
                    calibration.as_ref().map(|c| c as &dyn Calibration),
                    self.adc_sample(key.channel),
                )?;
                self.adc_input(key.channel, if pressed { down } else { up })
            }
            KeyWire::Dial(step) if pressed => match &step.counter {
                // One firmware step is one edge, as the X-T3 discovery inputs declare.
                DialCounter::Countdown(channel) => {
                    self.turn_dial(*channel, i32::from(step.direction))
                }
                // One firmware step is one full Gray cycle, as the X-T20 body's
                // encoder limits record; edges per physical detent are unmeasured.
                DialCounter::Encoder(name) => match self {
                    Self::Shared(session) => session.rotate(name, i32::from(step.direction)),
                },
            },
            KeyWire::Dial(_) => Ok(()),
            KeyWire::Contacts(pattern) if pressed => {
                for &(port, pin, level) in &pattern.contacts {
                    self.gpio_input(port, pin, level)?;
                }
                Ok(())
            }
            KeyWire::Contacts(_) => Ok(()),
        }
    }

    pub fn set_scene(&mut self, scene: &Value) -> Result<(), String> {
        match self {
            Self::Shared(session) => session.board.set_scene(scene),
        }
    }

    /// Move a declared input word of an XP4 serial part, as a user moves a switch.
    pub fn power_input(&mut self, register: u8, value: u16) -> Result<(), String> {
        match self {
            Self::Shared(session) => {
                fujimod_emulator_xp4_board::shared::set_power_input(session, register, value)
            }
        }
    }

    /// The XP4 NOR medium as the run has left it.
    pub fn nor_medium(&self) -> Result<Vec<u8>, String> {
        match self {
            Self::Shared(session) => fujimod_emulator_xp4_board::shared::nor_medium(session),
        }
    }

    /// The medium in the board's first SD card slot, as the run has left it.
    pub fn card_medium(&self) -> Result<fujimod_emulator_devices::parts::sd_card::Card, String> {
        match self {
            Self::Shared(session) => match session.contacts.keys().next() {
                Some(name) => session.card_medium(name),
                None => fujimod_emulator_xp4_board::shared::card_medium(session, 0),
            },
        }
    }
}

pub struct Started {
    pub board: Board,
    /// The `--card-image` file and what it held, to write the changed sectors back.
    card_image: Option<CardImage>,
    pub quantum: usize,
    pub ticks_per_second: u64,
    pub engine: RunEngine,
    /// The journal copies the requested camera settings changed; null without a request.
    pub camera_settings: Value,
    /// XP4 host input handle (lens aperture ring, GPIO, etc.) when running an XP4 body.
    pub xp4_inputs: Option<xp4::shared::Inputs>,
}

impl crate::host::Execution for Started {
    fn progress(&self) -> (Vec<u64>, u64) {
        Started::progress(self)
    }

    fn run_window(
        &mut self,
        end: u64,
        quantum: usize,
        pause_after: Option<u64>,
        until: Option<u64>,
    ) -> Result<(), String> {
        match &mut self.board {
            Board::Shared(session) => session.run_window(end, quantum, pause_after, until),
        }
    }
}

impl Started {
    pub fn progress(&self) -> (Vec<u64>, u64) {
        match &self.board {
            Board::Shared(session) => (session.board.instruction_counts(), session.board.now()),
        }
    }

    pub fn load_snapshot(&mut self, path: &Path) -> Result<(), String> {
        match &mut self.board {
            Board::Shared(session) => crate::load_snapshot(session, path),
        }
    }

    pub fn save_snapshot(&self, path: &Path) -> Result<(), String> {
        match &self.board {
            Board::Shared(session) => crate::save_snapshot(session, path),
        }
    }

    /// Write the sectors of the card that differ from the `--card-image` file back into it,
    /// as XP5 loader starts do. Returns the number of sectors written, or `None` without an image.
    pub fn write_back_card(&self) -> Result<Option<usize>, String> {
        self.card_image
            .as_ref()
            .map(|image| image.write_back(&self.board))
            .transpose()
    }

    pub fn display_frames(&self) -> Vec<Frame> {
        match &self.board {
            Board::Shared(session) => session.board.display_frames(),
        }
    }

    /// Drive each scheduler window to the next requested host observation or stop.
    pub fn run_with(
        &mut self,
        instruction_limit: Option<u64>,
        duration: Option<std::time::Duration>,
        mut observe: impl FnMut(&mut Self) -> Result<Option<u64>, String>,
    ) -> Result<Value, String> {
        if instruction_limit.is_none() && duration.is_none() {
            return Err("application startup requires an instruction or time limit".into());
        }
        let limits =
            crate::host::Limits::new(self, instruction_limit, duration, self.ticks_per_second)?;
        limits.drive(
            self,
            self.quantum,
            |board| observe(board).map(std::ops::ControlFlow::Continue),
            |_, _| Ok(()),
        )?;
        let (instructions, now) = self.progress();
        let Board::Shared(session) = &self.board;
        Ok(json!({
            "engine": self.engine,
            "instructions": instructions,
            "now": now,
            "discovery_callee_stubs": session.board.discovery_callee_stubs(),
            "run_report": session.board.run_report()?,
            "state": session.board.state(),
        }))
    }
}

fn bytes(directory: &Path, path: &Path) -> Result<Vec<u8>, String> {
    let path = directory.join(path);
    let size = std::fs::metadata(&path)
        .map_err(|error| format!("{}: {error}", path.display()))?
        .len();
    if size > 512 << 20 {
        return Err(format!(
            "{} exceeds the startup asset size bound",
            path.display()
        ));
    }
    std::fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))
}

fn named(
    directory: &Path,
    inputs: BTreeMap<String, PathBuf>,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    inputs
        .into_iter()
        .map(|(name, path)| Ok((name, bytes(directory, &path)?)))
        .collect()
}

/// A loader can pass the profile to the kernel in its handoff, while the
/// camera also reads the same bytes back from its sub-CPU or power controller.
fn install_profile_header(
    resolved: &ResolvedConfiguration,
    plan: &mut Plan,
    images: &mut [(u64, Vec<u8>)],
    header: &[u8],
) -> Result<Vec<(u8, u16)>, String> {
    match plan {
        Plan::Xpp {
            sub_cpu_registers, ..
        } => {
            let first = resolved
                .hardware_inputs()
                .and_then(|inputs| inputs.sub_cpu.as_ref())
                .and_then(|peer| peer.profile_header)
                .ok_or("camera settings need a sub-CPU profile header location")?;
            if header.len() != 16 || first > 128 - 16 {
                return Err("profile header does not fit the sub-CPU register file".into());
            }
            sub_cpu_registers.extend((first as u8..).zip(header.iter().copied()));
            Ok(Vec::new())
        }
        Plan::Xp4 { .. } => {
            let profile = resolved
                .reference
                .settings
                .as_ref()
                .and_then(|layout| layout.profile.as_ref())
                .ok_or("firmware has no user profile")?;
            let address = resolved
                .reference
                .application_startup
                .as_ref()
                .ok_or("camera settings need a catalog startup record")?
                .loader_handoff
                .address;
            let (_, handoff) = images
                .iter_mut()
                .find(|(base, _)| *base == address)
                .ok_or("camera settings need the loader handoff image")?;
            let offset = usize::try_from(
                profile
                    .loader_offset
                    .ok_or("profile has no loader offset")?,
            )
            .map_err(|_| "profile header offset is too large")?;
            let end = offset
                .checked_add(header.len())
                .ok_or("profile header extent overflow")?;
            handoff
                .get_mut(offset..end)
                .ok_or("profile header is outside the loader handoff")?
                .copy_from_slice(header);
            let Some(first) = profile.power_register else {
                return Ok(Vec::new());
            };
            let (words, remainder) = header.as_chunks::<2>();
            if !remainder.is_empty() || usize::from(first) + words.len() > 256 {
                return Err("profile header does not fit the power controller".into());
            }
            Ok((first..=u8::MAX)
                .zip(words.iter().copied().map(u16::from_le_bytes))
                .collect())
        }
    }
}

pub fn open(resolved: &ResolvedConfiguration, startup: Startup) -> Result<Started, String> {
    let update = startup.update.read(crate::firmware_file::MAX_BYTES)?;
    let identity = resolved
        .reference
        .firmware
        .update
        .as_ref()
        .ok_or("firmware has no update identity")?;
    if update.len() as u64 != identity.size
        || format!("{:x}", Sha256::digest(&update)) != identity.sha256
    {
        return Err("application update differs from the catalog identity".into());
    }
    let (mut document, mut flash, mut images, assets) = match &startup.plan {
        Some(plan) => {
            let document: PlanFile = serde_json::from_slice(&bytes(Path::new(""), plan)?)
                .map_err(|error| format!("{}: {error}", plan.display()))?;
            if document.configuration_id != resolved.configuration.id {
                return Err("application startup plan selects another run configuration".into());
            }
            let directory = plan.parent().unwrap_or_else(|| Path::new(""));
            let flash = document
                .flash
                .as_deref()
                .map(|path| bytes(directory, path))
                .transpose()?;
            let images = document
                .images
                .iter()
                .map(|image| {
                    let data = bytes(directory, &image.file)?;
                    if format!("{:x}", Sha256::digest(&data)) != image.sha256 {
                        return Err(format!(
                            "{} differs from its declared SHA-256",
                            image.file.display()
                        ));
                    }
                    Ok((image.address, data))
                })
                .collect::<Result<Vec<_>, String>>()?;
            let assets = match &document.board {
                Plan::Xpp { assets, .. } => named(directory, assets.clone())?,
                Plan::Xp4 { .. } => BTreeMap::new(),
            };
            let card_files = named(directory, document.card_files)?;
            (
                Document {
                    card_files,
                    board: document.board,
                },
                flash,
                images,
                assets,
            )
        }
        None => catalog_start(resolved, update)?,
    };
    let mut profile_registers = Vec::new();
    let preserved_nor = startup.nor.is_some();
    if let Some(nor) = startup.nor {
        flash = Some(nor);
    }
    let mut card_profile_header: Option<Vec<u8>> = startup.profile_header.map(|h| h.to_vec());
    let camera_settings = if preserved_nor || startup.camera_settings.is_empty() {
        Value::Null
    } else {
        let nor = flash
            .as_mut()
            .ok_or("camera settings need the plan's flash")?;
        if startup.plan.is_none() {
            let (placed, header) = crate::journal_settings::place_catalog_profile(
                resolved,
                nor,
                &startup.camera_settings,
            )?;
            if card_profile_header.is_none() {
                card_profile_header = Some(header.to_vec());
            }
            profile_registers =
                install_profile_header(resolved, &mut document.board, &mut images, &header)?;
            placed
        } else if matches!(document.board, Plan::Xp4 { .. }) {
            crate::journal_settings::place(resolved, nor, &startup.camera_settings)?
        } else {
            return Err("X-Processor Pro settings need catalog application startup".into());
        }
    };
    // The first boot and any cold restart use the same immutable images.
    let images: BootImages = images.into();
    let mut files = document.card_files;
    for (name, bytes) in crate::media::read_files(&startup.card_files)? {
        if files.insert(name.clone(), bytes).is_some() {
            return Err(format!("SD card file {name} supplied twice"));
        }
    }
    let card_image = startup
        .card_image
        .map(|path| {
            let original = crate::media::read_image(&path)?;
            Ok::<_, String>(CardImage { path, original })
        })
        .transpose()?;
    let execution = resolved.configuration.execution.as_ref();
    let engine = execution.map_or(RunEngine::Unicorn, |execution| execution.engine);
    let quantum = startup
        .quantum
        .or_else(|| execution.map(|run| run.quantum))
        .unwrap_or(1000);
    if quantum == 0 {
        return Err("processor quantum must be positive".into());
    }
    let mode = if startup.discovery {
        Mode::Discovery
    } else {
        Mode::Strict
    };
    let body = &resolved.reference;
    let supply = body
        .body
        .power_supply
        .as_ref()
        .filter(|_| !body.body.durable_media.is_empty());
    let rom_boot = match startup.boot_rom {
        Some(file) => {
            if body.soc.id != "xp4" {
                return Err(format!(
                    "boot ROM startup is not supported for {} application profiles",
                    body.soc.id
                ));
            }
            let catalog = fujimod_catalog::reference::ReferenceCatalog::bundled()
                .map_err(|error| format!("bundled catalog: {error}"))?;
            let facts = catalog
                .rom_start(&resolved.configuration.firmware_id)
                .ok_or_else(|| {
                    format!(
                        "{} declares no ROM start facts",
                        resolved.configuration.firmware_id
                    )
                })?
                .clone();
            let rom = file.read(crate::firmware_file::MAX_BYTES)?;
            let rom_region = body
                .soc
                .memory_regions
                .iter()
                .find(|r| r.kind == fujimod_catalog::reference::MemoryKind::Rom)
                .ok_or("XP4 SoC declares no ROM memory region")?;
            let rom_size = match rom_region.size {
                fujimod_catalog::reference::RegionSize::Bytes { bytes } => bytes as usize,
                _ => return Err("XP4 ROM region has non-fixed size".into()),
            };
            if rom.len() != rom_size {
                return Err(format!(
                    "boot ROM is {} bytes, expected {rom_size}",
                    rom.len()
                ));
            }
            if format!("{:x}", Sha256::digest(&rom)) != facts.boot_rom.sha256 {
                return Err("boot ROM SHA-256 differs from the firmware's rom-start facts".into());
            }
            let rom_base = rom_region.base;
            Some((rom_base, rom, facts))
        }
        None => None,
    };
    let (mut board, xp4_inputs) = match (body.soc.id.as_str(), document.board) {
        ("xp4", Plan::Xp4 { registers, labels }) => {
            fujimod_emulator::board::factory::validate_engine(
                engine,
                [fujimod_emulator_cpu::Model::CortexA7],
            )?;
            let registers = match &rom_boot {
                Some((rom_base, _, _)) => {
                    vec![vec![(Register::Pc, *rom_base)]; body.soc.processors.len()]
                }
                None => registers,
            };
            let files = files.into_iter().collect::<Vec<_>>();
            let (card_files, media) = if let Some(card) = startup.card_medium {
                (Vec::new(), vec![(0, card)])
            } else {
                match &card_image {
                    Some(image) => (
                        Vec::new(),
                        vec![(
                            0,
                            fujimod_emulator_session::card::merge_files(
                                image.original.clone(),
                                &files,
                            )?,
                        )],
                    ),
                    None => (files, Vec::new()),
                }
            };
            let inputs = Xp4Inputs {
                profile_registers,
                registers,
                labels,
                flash,
                card_files,
                media,
                second_card: startup.second_card,
                rom_start: rom_boot.as_ref().map(|(_, _, facts)| facts.clone()),
                card_profile_header,
                mode,
                engine,
                quantum,
                execution_policy: startup.execution_policy,
            };
            let (mut session, xp4_inputs) = xp4_session(resolved, &inputs, None)?;
            if let Some(supply) = supply {
                let cycle = crate::catalog_power_cycle(
                    &session,
                    supply.clone(),
                    &body.body.durable_media,
                    Box::new(Xp4Restart {
                        resolved: resolved.clone(),
                        inputs,
                        images: images.clone(),
                    }),
                )?;
                session.configure_power_cycle(cycle)?;
            }
            (Board::Shared(Box::new(session)), Some(xp4_inputs))
        }
        (
            "xpp",
            Plan::Xpp {
                registers,
                sub_cpu_registers,
                ..
            },
        ) => {
            if startup.second_card.is_some() {
                return Err(format!(
                    "body {} has one SD card slot, not slot 2",
                    body.body.id
                ));
            }
            if registers.len() != body.soc.processors.len() {
                return Err(
                    "X-Processor Pro startup plan core count differs from the selected SoC".into(),
                );
            }
            let starts = body
                .soc
                .processors
                .iter()
                .zip(registers)
                .map(|(processor, registers)| ProcessorStart {
                    processor_id: processor.id.clone(),
                    released: true,
                    parked_until_sgi: false,
                    registers,
                })
                .collect::<Vec<_>>();
            let inputs = XppInputs {
                starts,
                sub_cpu_registers,
                assets,
                flash: flash.ok_or("X-Processor Pro requires flash backing")?,
                card_files: files.into_iter().collect(),
                card: card_image.as_ref().map(|image| image.original.clone()),
                mode,
                engine,
                quantum,
            };
            let mut session = xpp_session(resolved, &inputs, None)?;
            if let Some(supply) = supply {
                let cycle = crate::catalog_power_cycle(
                    &session,
                    supply.clone(),
                    &body.body.durable_media,
                    Box::new(XppRestart {
                        resolved: resolved.clone(),
                        inputs,
                        images: images.clone(),
                    }),
                )?;
                session.configure_power_cycle(cycle)?;
            }
            (Board::Shared(Box::new(session)), None)
        }
        _ => return Err("application startup plan does not match the selected processor".into()),
    };
    let Board::Shared(session) = &mut board;
    let ticks_per_second = if let Some((rom_base, rom, _)) = rom_boot {
        session.board.write_physical(rom_base, &rom)?;
        match resolved.inputs.as_ref() {
            Some(RunInputs::Xp4(inputs)) => inputs.ticks_per_second,
            _ => 54_000_000,
        }
    } else {
        initialize_application(session, resolved, &images, mode)?
    };
    Ok(Started {
        board,
        card_image,
        quantum,
        ticks_per_second,
        engine,
        camera_settings,
        xp4_inputs,
    })
}

fn initialize_application(
    session: &mut Session,
    resolved: &ResolvedConfiguration,
    images: &[(u64, Vec<u8>)],
    mode: Mode,
) -> Result<u64, String> {
    for (address, bytes) in images {
        session.board.write_memory(0, *address, bytes)?;
    }
    let rate = match resolved.inputs.as_ref() {
        Some(RunInputs::Xp4(inputs)) => inputs.ticks_per_second,
        _ => 54_000_000,
    };
    session.board.set_report_tick_rate(rate);
    if mode == Mode::Strict
        && let Some(readiness) = resolved.reference.rec_readiness.clone()
    {
        session.board.observe_shooting_screen(move |board| {
            crate::rec_observation::shooting_screen(board, &readiness)
        });
    }
    Ok(rate)
}

type BootImages = Arc<[(u64, Vec<u8>)]>;

struct Xp4Restart {
    resolved: ResolvedConfiguration,
    inputs: Xp4Inputs,
    images: BootImages,
}

struct XppInputs {
    starts: Vec<ProcessorStart>,
    sub_cpu_registers: Vec<(u8, u8)>,
    assets: BTreeMap<String, Vec<u8>>,
    flash: Vec<u8>,
    card_files: Vec<(String, Vec<u8>)>,
    card: Option<fujimod_emulator_devices::parts::sd_card::Card>,
    mode: Mode,
    engine: RunEngine,
    quantum: usize,
}

struct XppRestart {
    resolved: ResolvedConfiguration,
    inputs: XppInputs,
    images: BootImages,
}

impl ColdBoot for XppRestart {
    fn build(
        &mut self,
        tick: u64,
        counts: Vec<u64>,
        retained: Vec<u8>,
    ) -> Result<ColdEpoch, String> {
        if !retained.is_empty() {
            return Err("X-Processor Pro hold keeps no register bytes".into());
        }
        let mut session = xpp_session(&self.resolved, &self.inputs, Some((tick, counts)))?;
        initialize_application(&mut session, &self.resolved, &self.images, self.inputs.mode)?;
        let name = &self
            .resolved
            .reference
            .body
            .power_supply
            .as_ref()
            .ok_or("application supply is not declared")?
            .resource;
        let supply = session.resources.power_supply(name)?;
        Ok(ColdEpoch { session, supply })
    }
}

fn xpp_session(
    resolved: &ResolvedConfiguration,
    inputs: &XppInputs,
    epoch: Option<(u64, Vec<u64>)>,
) -> Result<Session, String> {
    let assembly = xpp::assemble(
        resolved,
        &xpp::Inputs {
            starts: &inputs.starts,
            sub_cpu_registers: &inputs.sub_cpu_registers,
            assets: &inputs.assets,
            sensor_image: None,
        },
    )?;
    let mut assets = inputs.assets.clone();
    assets.insert(assembly.flash_asset.into(), inputs.flash.clone());
    let mut devices = assembly.devices;
    if inputs.card.is_none() {
        install_card_files(&mut devices, &mut assets, inputs.card_files.clone())?;
    }
    let definition = json!({
        "configuration_id": resolved.configuration.id,
        "firmware_id": resolved.configuration.firmware_id,
        "engine": inputs.engine,
        "quantum": inputs.quantum,
        "mode": inputs.mode.name(),
        "execution": crate::graph::value(
            &resolved.reference, &assembly.execution,
            fujimod_catalog_configuration::RunInstructionRate {
                numerator: assembly.rate.0,
                denominator: assembly.rate.1,
            },
        ),
        "devices": &devices,
    });
    let spec = serde_json::from_value(devices).map_err(|error| error.to_string())?;
    let mut session = fujimod_emulator_xpp::board::build_at_epoch(
        assembly.execution,
        spec,
        &assets,
        inputs.mode,
        inputs.engine,
        epoch,
    )?
    .into_session(definition)?;
    if let Some(image) = &inputs.card {
        let slot = session
            .contacts
            .keys()
            .next()
            .cloned()
            .ok_or("board has no modeled SD card slot")?;
        session.install_card_files(&slot, Some(image.clone()), &inputs.card_files)?;
    }
    if let Some(supply) = &resolved.reference.body.power_supply
        && !resolved.reference.body.durable_media.is_empty()
    {
        let node = session.node(&supply.resource)?;
        let power = session
            .board
            .edit_device::<fujimod_emulator_xpp::power::Control, _>(node, |part| {
                part.connect_supply()
            })?;
        session
            .resources
            .register_power_supply(supply.resource.clone(), power)?;
    }
    Ok(session)
}

impl ColdBoot for Xp4Restart {
    fn build(
        &mut self,
        tick: u64,
        counts: Vec<u64>,
        retained: Vec<u8>,
    ) -> Result<ColdEpoch, String> {
        let (mut session, _) = xp4_session(
            &self.resolved,
            &self.inputs,
            Some((tick, counts, &retained)),
        )?;
        initialize_application(&mut session, &self.resolved, &self.images, self.inputs.mode)?;
        let name = &self
            .resolved
            .reference
            .body
            .power_supply
            .as_ref()
            .ok_or("application supply is not declared")?
            .resource;
        let supply = session.resources.power_supply(name)?;
        Ok(ColdEpoch { session, supply })
    }
}

/// The caller-owned inputs of an XP4 board: firmware-side reset state,
/// entry labels, flash contents and SD card media.
struct Xp4Inputs {
    profile_registers: Vec<(u8, u16)>,
    registers: Vec<Vec<(Register, u64)>>,
    labels: Vec<u64>,
    flash: Option<Vec<u8>>,
    card_files: Vec<(String, Vec<u8>)>,
    media: Vec<(usize, fujimod_emulator_devices::parts::sd_card::Card)>,
    second_card: Option<crate::media::CardInsert>,
    rom_start: Option<fujimod_catalog::rom_start::FirmwareRomStart>,
    card_profile_header: Option<Vec<u8>>,
    mode: Mode,
    engine: RunEngine,
    quantum: usize,
    execution_policy: fujimod_emulator_cpu::ExecutionPolicy,
}

/// An XP4 run on the shared board. The board comes from the catalog; the
/// declared instruction rate is each core's.
fn xp4_session(
    resolved: &ResolvedConfiguration,
    inputs: &Xp4Inputs,
    epoch: Option<(u64, Vec<u64>, &[u8])>,
) -> Result<(Session, xp4::shared::Inputs), String> {
    let processors = &resolved.reference.soc.processors;
    if inputs.registers.len() != processors.len() {
        return Err("XP4 startup plan core count differs from the selected SoC".into());
    }
    let starts: Vec<ProcessorStart> = processors
        .iter()
        .zip(&inputs.registers)
        .map(|(processor, registers)| ProcessorStart {
            processor_id: processor.id.clone(),
            released: true,
            parked_until_sgi: false,
            registers: registers.clone(),
        })
        .collect();
    let mut definition =
        xp4::catalog::definition(resolved, inputs.registers.clone(), &inputs.labels)?;
    if !inputs.profile_registers.is_empty() {
        let inputs_map = definition
            .get_mut("checksum_power_spi")
            .and_then(|peer| peer.get_mut(5))
            .and_then(Value::as_object_mut)
            .ok_or("profile header needs a checksum SPI power controller")?;
        for &(register, word) in &inputs.profile_registers {
            let input = inputs_map
                .get_mut(&register.to_string())
                .ok_or_else(|| format!("power controller has no profile register {register}"))?;
            *input = json!(word);
        }
    }
    if let Some(rom_start) = &inputs.rom_start {
        apply_xp4_rom_boot(
            &mut definition,
            resolved,
            rom_start,
            inputs.card_profile_header.as_deref(),
        )?;
    }
    if let Some(card) = &inputs.second_card {
        second_slot(&mut definition, &resolved.reference.body.id, card)?;
    }
    let rate: (u64, u64) = serde_json::from_value(definition["instructions_per_tick"].clone())
        .map_err(|error| format!("XP4 instruction rate: {error}"))?;
    let rate = fujimod_catalog_configuration::RunInstructionRate {
        numerator: rate.0,
        denominator: rate.1,
    };
    let mut execution = crate::graph::assemble_with_starts(
        &resolved.reference,
        resolved.dram_address_space_limit_bytes()?,
        rate,
        None,
        resolved.configuration.cpu_backend(),
        &starts,
    )?;
    if inputs.rom_start.is_some() {
        let soc = &resolved.reference.soc;
        let rom_region = soc
            .memory_regions
            .iter()
            .find(|r| r.kind == fujimod_catalog::reference::MemoryKind::Rom)
            .ok_or("XP4 SoC declares no ROM memory region")?;
        let sram_region = soc
            .memory_regions
            .iter()
            .find(|r| r.kind == fujimod_catalog::reference::MemoryKind::Sram)
            .ok_or("XP4 SoC declares no SRAM memory region")?;
        let rom_size = match rom_region.size {
            fujimod_catalog::reference::RegionSize::Bytes { bytes } => bytes as usize,
            _ => return Err("XP4 ROM region has non-fixed size".into()),
        };
        let sram_size = match sram_region.size {
            fujimod_catalog::reference::RegionSize::Bytes { bytes } => bytes as usize,
            _ => return Err("XP4 SRAM region has non-fixed size".into()),
        };
        let overlaps_rom_or_sram = |base: u64, size: usize| {
            let end = base.saturating_add(size as u64);
            (base < rom_region.base + rom_size as u64 && end > rom_region.base)
                || (base < sram_region.base + sram_size as u64 && end > sram_region.base)
        };
        execution
            .ram
            .retain(|r| !overlaps_rom_or_sram(r.base, r.size));
        execution.ram.push(fujimod_emulator::board::factory::Ram {
            base: rom_region.base,
            size: rom_size,
        });
        execution.ram.push(fujimod_emulator::board::factory::Ram {
            base: sram_region.base,
            size: sram_size,
        });
        execution
            .mappings
            .retain(|m| !overlaps_rom_or_sram(m.address, m.size));
        for core in 0..execution.processors.len() {
            execution
                .mappings
                .push(fujimod_emulator::board::factory::MemoryMap {
                    core,
                    address: rom_region.base,
                    physical: rom_region.base,
                    size: rom_size,
                    permissions: 5,
                });
            execution
                .mappings
                .push(fujimod_emulator::board::factory::MemoryMap {
                    core,
                    address: sram_region.base,
                    physical: sram_region.base,
                    size: sram_size,
                    permissions: 7,
                });
        }
    }
    if inputs.execution_policy == fujimod_emulator_cpu::ExecutionPolicy::Interactive
        && definition.get("parallel_windows").is_none()
    {
        // 75,000 ticks (~1.39 ms at 54 MHz) matches the XP4 parallel-window width.
        definition["parallel_windows"] = json!(75_000u64);
    }
    let devices = serde_json::from_value::<xp4::Definition>(definition.clone())
        .map_err(|error| format!("XP4 board definition: {error}"))?;
    let mut report = definition;
    report["nodes"] = xp4_contact_nodes(&devices);
    let record = json!({
        "configuration_id": resolved.configuration.id,
        "firmware_id": resolved.configuration.firmware_id,
        "engine": inputs.engine,
        "quantum": inputs.quantum,
        "mode": inputs.mode.name(),
        "execution": crate::graph::value(&resolved.reference, &execution, rate),
        "devices": report,
    });
    let retained = epoch.as_ref().map(|(_, _, retained)| *retained);
    let (mut session, xp4_inputs) = xp4::shared::build_at_epoch(
        execution,
        devices,
        inputs.flash.clone(),
        inputs.card_files.clone(),
        inputs.media.clone(),
        inputs.mode,
        inputs.engine,
        record,
        xp4::shared::DeviceSpace::Declared,
        Vec::new(),
        epoch.map(|(tick, counts, _)| (tick, counts)),
    )?;
    if inputs.execution_policy != fujimod_emulator_cpu::ExecutionPolicy::Exact {
        session
            .board
            .set_execution_policy(inputs.execution_policy)?;
    }
    if let Some(supply) = &resolved.reference.body.power_supply
        && !resolved.reference.body.durable_media.is_empty()
    {
        let hold = supply
            .serial_hold
            .as_ref()
            .ok_or("XP4 supply needs a serial hold")?;
        let controller = resolved
            .reference
            .soc
            .blocks
            .iter()
            .find(|block| block.id == hold.controller)
            .ok_or_else(|| format!("Unknown power controller {}", hold.controller))?;
        xp4::shared::attach_power_supply(
            &mut session,
            supply.resource.clone(),
            controller.base,
            fujimod_emulator_devices::power_supply::SerialHold {
                register: hold.register,
                off_value: hold.off_value,
                retained_registers: hold.retained_registers.clone(),
            },
            retained,
        )?;
    }
    Ok((session, xp4_inputs))
}

/// The physical controls need the names and resting levels of their device owners.
fn xp4_contact_nodes(devices: &xp4::Definition) -> Value {
    let mut nodes = Vec::new();
    if let Some(levels) = devices.gpio {
        nodes.push(
            json!({"name": "gpio", "model": {"kind": "gpio", "options": {"input_levels": levels}}}),
        );
    }
    if let Some((samples, _)) = devices.adc {
        nodes.push(
            json!({"name": "xp4-adc", "model": {"kind": "adc", "options": {"samples": samples}}}),
        );
    }
    let power = devices
        .power_spi
        .as_ref()
        .map(|peer| (peer.0, &peer.5))
        .or_else(|| {
            devices
                .checksum_power_spi
                .as_ref()
                .map(|peer| (peer.0, &peer.5))
        });
    if let Some((base, inputs)) = power {
        nodes.push(json!({
            "name": xp4::shared::spi_node_name(base),
            "model": {"kind": "spi-controller", "routes": [{
                "options": {"base": base},
                "endpoint": {"kind": "registers", "options": {
                    "readable": true,
                    "registers": inputs.iter().collect::<Vec<_>>(),
                    "status_registers": inputs.keys().collect::<Vec<_>>(),
                }},
            }]},
        }));
    }
    if let Some(lens) = &devices.xp4_lens_link {
        nodes.push(json!({
            "name": xp4::shared::spi_node_name(lens.base),
            "model": {"kind": "spi-controller"},
        }));
    }
    json!(nodes)
}

/// Configure an XP4 board definition for ROM reset start (`ffinit.bin` / `ffboot.bin`),
/// mirroring `tools/emulator/prepare/armv7a.py::xp4_rom_boot_options` and
/// `tools/emulator/prepare/xp4_serial_flash.py::mapped_read_gate`.
fn apply_xp4_rom_boot(
    definition: &mut Value,
    resolved: &ResolvedConfiguration,
    facts: &fujimod_catalog::rom_start::FirmwareRomStart,
    card_profile_header: Option<&[u8]>,
) -> Result<(), String> {
    let soc = &resolved.reference.soc;
    let rom_region = soc
        .memory_regions
        .iter()
        .find(|r| r.kind == fujimod_catalog::reference::MemoryKind::Rom)
        .ok_or("XP4 SoC declares no ROM memory region")?;
    let sram_region = soc
        .memory_regions
        .iter()
        .find(|r| r.kind == fujimod_catalog::reference::MemoryKind::Sram)
        .ok_or("XP4 SoC declares no SRAM memory region")?;
    let rom_size = match rom_region.size {
        fujimod_catalog::reference::RegionSize::Bytes { bytes } => bytes,
        _ => return Err("XP4 ROM region has non-fixed size".into()),
    };
    let sram_size = match sram_region.size {
        fujimod_catalog::reference::RegionSize::Bytes { bytes } => bytes,
        _ => return Err("XP4 SRAM region has non-fixed size".into()),
    };
    let (rom_base, sram_base) = (rom_region.base, sram_region.base);
    let strap_block = soc
        .blocks
        .iter()
        .find(|block| block.id == facts.boot_strap.block_id)
        .ok_or_else(|| {
            format!(
                "XP4 SoC declares no boot strap block {}",
                facts.boot_strap.block_id
            )
        })?;

    if let Some(regions) = definition
        .get_mut("memory_regions")
        .and_then(Value::as_array_mut)
    {
        regions.retain(|r| {
            let base = r.get("base").and_then(Value::as_u64).unwrap_or(0);
            !(sram_base <= base && base < sram_base + sram_size)
        });
        regions.push(json!({"base": rom_base, "size": rom_size, "permissions": 5}));
        regions.push(json!({"base": sram_base, "size": sram_size, "permissions": 7}));
    }

    if let Some(banks) = definition
        .get_mut("register_banks")
        .and_then(Value::as_array_mut)
    {
        for bank in &facts.last_write_banks {
            banks.push(json!([bank.base, bank.end]));
        }
    }

    let mut fixed_map: BTreeMap<u64, Vec<Value>> = BTreeMap::new();
    for block in &facts.fixed_words {
        let words = block
            .words
            .iter()
            .map(|w| json!([w.offset, w.value]))
            .collect::<Vec<_>>();
        fixed_map.insert(block.base, words);
    }
    if let Some(blocks) = definition
        .get_mut("xpp_register_blocks")
        .and_then(Value::as_array_mut)
    {
        blocks.push(json!({
            "base": strap_block.base,
            "size": strap_block.size,
            "idle": [],
            "frames": null,
            "job": null,
            "commands": [],
            "fixed": [[0, facts.boot_strap.sd_card_word]]
        }));
        for block in blocks.iter_mut() {
            let base = block.get("base").and_then(Value::as_u64).unwrap_or(0);
            if let Some(extra) = fixed_map.remove(&base)
                && let Some(fixed) = block.get_mut("fixed").and_then(Value::as_array_mut)
            {
                fixed.extend(extra);
            }
        }
    }

    if !facts.power_inputs.is_empty() || card_profile_header.is_some() {
        let power_key = if definition.get("power_spi").is_some_and(|v| !v.is_null()) {
            "power_spi"
        } else {
            "checksum_power_spi"
        };
        if let Some(regs) = definition
            .get_mut(power_key)
            .and_then(Value::as_array_mut)
            .and_then(|arr| arr.get_mut(5))
            .and_then(Value::as_object_mut)
        {
            for input in &facts.power_inputs {
                regs.insert(input.register.to_string(), json!(input.value));
            }
            if let Some(header) = card_profile_header {
                for (index, chunk) in header.chunks_exact(2).enumerate() {
                    let key = (0x30 + index).to_string();
                    let word = u16::from_le_bytes([chunk[0], chunk[1]]);
                    regs.insert(key, json!(word));
                }
            }
        }
    }

    if let Ok(soc_json) = serde_json::to_value(soc)
        && let Some(cycles) = soc_json
            .pointer("/hardware/emulation/pmu_cycles_per_tick")
            .and_then(Value::as_u64)
    {
        definition["pmu_cycles_per_tick"] = json!(cycles);
    }

    let window: Vec<u32> = (2u32..10u32).map(|i| 1 | (i << 1)).collect();
    definition["storage_mapped_read"] = json!({
        "states": [
            {"control": [0x0078_0071u32, 0x0008_0041u32], "clock": 0x0800_000bu32, "mode": 0x0010_1002u32, "samples": window, "pad": true},
            {"control": [0x0078_0071u32, 0x0008_0041u32], "clock": 0x13u32, "mode": 0x0010_1003u32, "samples": window, "pad": true},
            {"control": [0xffff_ffffu32, 0u32], "clock": 0x13u32, "mode": 0x0010_1003u32, "samples": [0u32], "pad": false},
            {"control": [0x0078_0078u32, 0x48u32], "clock": 0x1003_34fdu32, "mode": 0x0011_1003u32, "samples": [1u32], "pad": true},
            {"control": [0x0078_0070u32, 0x0008_0040u32], "clock": 0x1003_38ccu32, "mode": 0x0011_1003u32, "samples": [5u32], "pad": true}
        ],
        "miss_byte": 0xa5u8,
        "pad": [0xfff4_108cu64, 0xffffu32, 0x5545u32]
    });
    Ok(())
}

/// The run's card for SD slot 2 fills the second SD host of an XP4 board
/// definition, as on XP5; without one the slot stays as the catalog declares it.
fn second_slot(
    definition: &mut Value,
    body: &str,
    card: &crate::media::CardInsert,
) -> Result<(), String> {
    if card.image.is_some() || !card.files.is_empty() || card.write_protected {
        return Err(
            "a card in SD slot 2 is an empty writable card on XP4; images and files go in slot 1"
                .into(),
        );
    }
    let host = definition["sd_hosts"]
        .get_mut(1)
        .ok_or_else(|| format!("body {body} has one SD card slot, not slot 2"))?;
    host["card_absent"] = json!(!card.present);
    Ok(())
}

/// A `--card-image` file and the medium read from it, before the caller's files were merged.
struct CardImage {
    path: PathBuf,
    original: fujimod_emulator_devices::parts::sd_card::Card,
}

impl CardImage {
    fn write_back(&self, board: &Board) -> Result<usize, String> {
        self.write_back_medium(&board.card_medium()?)
    }

    fn write_back_medium(
        &self,
        current: &fujimod_emulator_devices::parts::sd_card::Card,
    ) -> Result<usize, String> {
        let written = crate::media::write_back(&self.path, &self.original, current)?;
        eprintln!(
            "FUJIMOD card image {}: {written} changed sectors written back",
            self.path.display()
        );
        Ok(written)
    }
}

fn install_card_files(
    devices: &mut Value,
    assets: &mut BTreeMap<String, Vec<u8>>,
    files: Vec<(String, Vec<u8>)>,
) -> Result<(), String> {
    if files.is_empty() {
        return Ok(());
    }
    let host = devices["nodes"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .find(|node| node["name"] == "sd" && node["model"]["kind"] == "sd")
        .ok_or("X-Processor Pro startup has no modeled primary SD card host")?;
    let mut entries = BTreeMap::new();
    for (index, (name, bytes)) in files.into_iter().enumerate() {
        let key = format!("startup-sd-file-{index}");
        if assets.insert(key.clone(), bytes).is_some() {
            return Err("SD card file asset identity collides with another input".into());
        }
        entries.insert(name, key);
    }
    host["model"]["files"] = json!(entries);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_catalog::reference::{ReferenceCatalog, ResolvedSelection};
    use fujimod_emulator_devices::parts::sd_card::{Card, Options, SECTOR};
    use std::{
        fs::File,
        io::{Read, Seek, SeekFrom, Write},
    };

    #[test]
    fn application_lens_selection_is_local_to_the_requested_mount() {
        let request = |value| {
            serde_json::from_value::<CatalogStartup>(value)
                .unwrap()
                .resolve()
        };
        let mounted = |value| {
            request(value)
                .unwrap()
                .reference
                .body
                .hardware
                .unwrap()
                .xp4_lens_mount
                .unwrap()
                .mounted
        };
        for id in ["xt3-511", "xe4-201"] {
            assert!(!mounted(json!({"configurationId":id,"lensMounted":false})));
            assert!(mounted(json!({"configurationId":id})));
            assert!(mounted(json!({"configurationId":id,"lensMounted":true})));
        }
        assert!(
            request(json!({"configurationId":"xt30-201", "lensMounted":false}))
                .err()
                .unwrap()
                .contains("no selectable application lens mount")
        );
    }

    #[test]
    fn profile_header_matches_the_application_loader_and_controller() {
        for (id, first) in [
            ("xt4-212", Some(31)),
            ("xe4-201", Some(42)),
            ("xt3-511", None),
            ("xt30-201", None),
        ] {
            let resolved = ResolvedConfiguration::from_records(id).unwrap();
            let startup = resolved.reference.application_startup.as_ref().unwrap();
            let mut images = [(startup.loader_handoff.address, startup.handoff_block())];
            let mut plan = Plan::Xp4 {
                registers: Vec::new(),
                labels: Vec::new(),
            };
            let header = [1, 2, 3, 4, 5, 6, 7, 8];
            let words = install_profile_header(&resolved, &mut plan, &mut images, &header).unwrap();
            assert_eq!(images[0].1[328..336], header, "{id}");
            if let Some(first) = first {
                assert_eq!(
                    words,
                    [
                        (first, 0x0201),
                        (first + 1, 0x0403),
                        (first + 2, 0x0605),
                        (first + 3, 0x0807)
                    ],
                    "{id}"
                );
            } else {
                assert!(words.is_empty());
            }
            images[0].1.truncate(335);
            assert!(install_profile_header(&resolved, &mut plan, &mut images, &header).is_err());
        }
    }

    #[test]
    fn sub_cpu_serves_the_complete_application_profile_header() {
        for id in ["xt2-441", "xt20-211"] {
            let resolved = ResolvedConfiguration::bundled(id).unwrap();
            let mut plan = Plan::Xpp {
                registers: Vec::new(),
                sub_cpu_registers: Vec::new(),
                assets: BTreeMap::new(),
            };
            let header: Vec<u8> = (0..16).collect();
            let words = install_profile_header(&resolved, &mut plan, &mut [], &header).unwrap();
            assert!(words.is_empty());
            let Plan::Xpp {
                sub_cpu_registers, ..
            } = plan
            else {
                unreachable!()
            };
            assert_eq!(
                sub_cpu_registers,
                (80..96).zip(header).collect::<Vec<_>>(),
                "{id}"
            );
        }
    }

    #[test]
    fn a_run_card_for_slot_two_fills_the_second_sd_host_only() {
        let hosts = || json!({"sd_hosts": [{"card_absent": false}, {"card_absent": true}]});
        let mut filled = hosts();
        let card = crate::media::CardInsert::default();
        second_slot(&mut filled, "xt3", &card).unwrap();
        assert_eq!(filled["sd_hosts"][0], hosts()["sd_hosts"][0]);
        assert_eq!(filled["sd_hosts"][1], json!({"card_absent": false}));
        let mut one = json!({"sd_hosts": [{"card_absent": false}]});
        let error = second_slot(&mut one, "xe3", &card).unwrap_err();
        assert_eq!(error, "body xe3 has one SD card slot, not slot 2");
        let image = crate::media::CardInsert {
            image: Some("card.img".into()),
            ..Default::default()
        };
        assert!(second_slot(&mut hosts(), "xt3", &image).is_err());
        let protected = crate::media::CardInsert {
            write_protected: true,
            ..Default::default()
        };
        assert!(second_slot(&mut hosts(), "xt3", &protected).is_err());
    }

    #[test]
    fn xpp_startup_card_files_target_the_primary_host() {
        let mut devices = json!({"nodes": [
            {"name": "sd-2", "model": {"kind": "sd", "files": {"SECOND.BIN": "secondary"}}},
            {"name": "sd", "model": {"kind": "sd", "files": {}}},
        ]});
        let mut assets = BTreeMap::from([("secondary".into(), vec![2])]);

        install_card_files(
            &mut devices,
            &mut assets,
            vec![("FIRST.BIN".into(), vec![1])],
        )
        .unwrap();

        assert_eq!(
            devices["nodes"],
            json!([
                {"name": "sd-2", "model": {"kind": "sd", "files": {"SECOND.BIN": "secondary"}}},
                {"name": "sd", "model": {"kind": "sd", "files": {"FIRST.BIN": "startup-sd-file-0"}}},
            ])
        );
        assert_eq!(assets["startup-sd-file-0"], vec![1]);
        assert_eq!(assets["secondary"], vec![2]);
    }

    #[test]
    fn xpp_startup_card_files_require_the_primary_host() {
        for node in [
            json!({"name": "sd-2", "model": {"kind": "sd", "files": {}}}),
            json!({"name": "sd", "model": {"kind": "gpio"}}),
        ] {
            let original = json!({"nodes": [node]});
            let mut devices = original.clone();
            let mut assets = BTreeMap::new();

            let error = install_card_files(
                &mut devices,
                &mut assets,
                vec![("FIRST.BIN".into(), vec![1])],
            )
            .unwrap_err();

            assert!(error.contains("primary SD card host"));
            assert!(assets.is_empty());
            assert_eq!(devices, original);
        }
    }

    fn sector_of(file: &mut File, lba: u64) -> Vec<u8> {
        let mut sector = vec![0; SECTOR];
        file.seek(SeekFrom::Start(lba * SECTOR as u64)).unwrap();
        file.read_exact(&mut sector).unwrap();
        sector
    }

    #[test]
    fn the_card_image_takes_the_sectors_the_xp4_card_changed() {
        // The smallest SDHC card: 2 GiB, written sparse.
        let sectors = 0x40_0000u32;
        let length = u64::from(sectors) * SECTOR as u64;
        let path =
            std::env::temp_dir().join(format!("application-card-{}.img", std::process::id()));
        let mut file = File::create(&path).unwrap();
        file.set_len(length).unwrap();
        let mut original = Card::new(Options {
            sectors,
            max_dirty_sectors: 65536,
        })
        .unwrap();
        for (lba, fill) in [(10u64, 0x11u8), (30, 0x44)] {
            file.seek(SeekFrom::Start(lba * SECTOR as u64)).unwrap();
            file.write_all(&[fill; SECTOR]).unwrap();
            original
                .write_bytes(lba * SECTOR as u64, &[fill; SECTOR])
                .unwrap();
        }
        drop(file);
        // What the camera left on the card: one sector rewritten, one written, one erased.
        let mut current = original.clone();
        current
            .write_bytes(10 * SECTOR as u64, &[0x22; SECTOR])
            .unwrap();
        current
            .write_bytes(20 * SECTOR as u64, &[0x33; SECTOR])
            .unwrap();
        current
            .write_bytes(30 * SECTOR as u64, &[0; SECTOR])
            .unwrap();
        let card = CardImage {
            path: path.clone(),
            original,
        };
        assert_eq!(card.write_back_medium(&current).unwrap(), 3);
        let mut file = File::open(&path).unwrap();
        assert_eq!(file.metadata().unwrap().len(), length);
        for (lba, fill) in [(9, 0), (10, 0x22), (20, 0x33), (30, 0), (31, 0)] {
            assert_eq!(sector_of(&mut file, lba), [fill; SECTOR], "sector {lba}");
        }
        std::fs::remove_file(&path).unwrap();
    }

    fn selection(id: &str) -> ResolvedSelection {
        ReferenceCatalog::bundled()
            .unwrap()
            .resolve_firmware(id)
            .unwrap()
    }

    #[test]
    fn application_camera_panels_locate_loaded_calibration() {
        let catalog = ReferenceCatalog::bundled().unwrap();
        for id in [
            "xt2-441", "xt20-211", "xt3-511", "xt4-212", "xt30-201", "xs10-311", "xe4-201",
        ] {
            let selection = catalog.resolve_firmware(id).unwrap();
            let panel = fujimod_catalog_wiring::locate(&selection).unwrap();
            assert!(panel.calibration.is_some(), "{id}");
        }
    }

    #[test]
    fn command_dial_steps_resolve_after_gpio_contacts_and_adc_bands() {
        let xt3 = selection("xt3-511");
        assert!(matches!(
            KeyWire::resolve(&xt3, "CMD_RIGHT"),
            Ok(KeyWire::Dial(step)) if step.control == "rear_command_dial" && step.direction == 1
        ));
        assert!(matches!(
            KeyWire::resolve(&xt3, "CMD2_L"),
            Ok(KeyWire::Dial(step)) if step.control == "front_command_dial" && step.direction == -1
        ));
        // Keys that already resolved keep their wires.
        assert!(matches!(
            KeyWire::resolve(&xt3, "xt3-fn1-button"),
            Ok(KeyWire::Digital(_))
        ));
        assert!(matches!(
            KeyWire::resolve(&selection("x70-110"), "EXE_M"),
            Ok(KeyWire::Analog(_))
        ));
        // An unknown name is still refused.
        let error = KeyWire::resolve(&xt3, "CMD_NOWHERE").err().unwrap();
        assert_eq!(
            error,
            "CMD_NOWHERE has no declared GPIO contact, ADC band, contact pattern or dial step"
        );
    }

    #[test]
    fn xt3_rom_boot_definition_deserializes() {
        let resolved = ResolvedConfiguration::bundled("xt3-511").unwrap();
        let catalog = fujimod_catalog::reference::ReferenceCatalog::bundled().unwrap();
        let facts = catalog.rom_start("xt3-511").unwrap();
        let registers =
            vec![vec![(Register::Pc, 0xfff0_0000)]; resolved.reference.soc.processors.len()];
        let mut definition = xp4::catalog::definition(&resolved, registers, &[]).unwrap();
        apply_xp4_rom_boot(&mut definition, &resolved, facts, None).unwrap();
        let parsed: xp4::Definition = serde_json::from_value(definition).unwrap();
        assert!(parsed.storage_mapped_read.is_some());
        let registers =
            vec![vec![(Register::Pc, 0xfff0_0000)]; resolved.reference.soc.processors.len()];
        let (mut session, _) = xp4_session(
            &resolved,
            Xp4Inputs {
                registers,
                labels: &[],
                flash: None,
                card_files: Vec::new(),
                media: Vec::new(),
                second_card: None,
                rom_start: Some(facts),
                card_profile_header: None,
                mode: Mode::Strict,
                engine: RunEngine::Unicorn,
                quantum: 1000,
            },
        )
        .unwrap();
        // Write ARM32 `b .` (0xeafffffe) at ROM reset vector 0xfff00000 and verify fetch/exec works.
        assert!(session.definition["execution"].is_object());
        let mut rom = vec![0u8; 0x8000];
        rom[..4].copy_from_slice(&0xeaff_fffeu32.to_le_bytes());
        session.board.write_physical(0xfff0_0000, &rom).unwrap();
        session.board.run_for_instructions(16, 16).unwrap();
    }

    #[test]
    fn command_dial_step_schedules_a_shared_xp4_countdown_edge() {
        let definition = serde_json::from_value(json!({
            "ram_size": 65536,
            "cores": 1,
            "discovery": false,
            "cbar": 0x2000_0000,
            "countdown_timers": [0xfffc_1000u32, []],
            "countdown_dials": [{
                "name": "rear_command_dial",
                "channel": 2,
                "phase_ticks": 10,
                "rest_phase": 0
            }]
        }))
        .unwrap();
        let (session, _) = xp4::shared::from_definition(
            definition,
            None,
            Vec::new(),
            Vec::new(),
            RunEngine::Unicorn,
        )
        .unwrap();
        let mut board = Board::Shared(Box::new(session));
        let wire = KeyWire::resolve(&selection("xt3-511"), "CMD_RIGHT").unwrap();
        board.key_input(&wire, false).unwrap();
        let Board::Shared(session) = &board;
        assert_eq!(session.board.next_device_deadline(), None);
        board.key_input(&wire, true).unwrap();
        let Board::Shared(session) = &board;
        assert_eq!(session.board.next_device_deadline(), Some(10));
    }
}

#[cfg(test)]
mod shared_board_tests {
    use super::*;

    /// Boots a prepared XP4 application plan on the shared board:
    /// `FUJIMOD_XP4_PLAN` names the plan and `FUJIMOD_XP4_INSTRUCTIONS` the
    /// instruction budget. Skipped without a plan; plans hold firmware bytes.
    #[test]
    fn xp4_plan_runs_on_the_shared_board() {
        let Ok(path) = std::env::var("FUJIMOD_XP4_PLAN") else {
            return;
        };
        let count: u64 = std::env::var("FUJIMOD_XP4_INSTRUCTIONS")
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(1_000_000);
        let plan = PathBuf::from(path);
        let document: PlanFile = serde_json::from_slice(&std::fs::read(&plan).unwrap()).unwrap();
        let directory = plan.parent().unwrap();
        let resolved = ResolvedConfiguration::bundled(&document.configuration_id).unwrap();
        let Plan::Xp4 { registers, labels } = document.board else {
            panic!("not an XP4 plan")
        };
        let flash = document
            .flash
            .as_deref()
            .map(|path| bytes(directory, path))
            .transpose()
            .unwrap();
        let (session, _) = xp4_session(
            &resolved,
            &Xp4Inputs {
                profile_registers: Vec::new(),
                registers,
                labels,
                flash,
                card_files: Vec::new(),
                media: Vec::new(),
                second_card: None,
                rom_start: None,
                card_profile_header: None,
                mode: Mode::Strict,
                engine: RunEngine::Unicorn,
                quantum: 1000,
            },
            None,
        )
        .unwrap();
        let mut board = session.board;
        let cores = board.instruction_counts().len();
        for image in &document.images {
            board
                .write_physical(image.address, &bytes(directory, &image.file).unwrap())
                .unwrap();
        }
        let result = board.run_for_instructions(count, 1000);
        let pcs: Vec<String> = (0..cores)
            .map(|core| {
                format!(
                    "{:#x}",
                    board.read_register(core, Register::Pc).unwrap_or(0)
                )
            })
            .collect();
        eprintln!(
            "FUJIMOD shared XP4 {}: {:?} instructions {:?} now {} pcs {:?}",
            document.configuration_id,
            result,
            board.instruction_counts(),
            board.now(),
            pcs
        );
        if let Ok(range) = std::env::var("FUJIMOD_XP4_DUMP") {
            let (address, length) = range.split_once(':').unwrap();
            let address = u64::from_str_radix(address.trim_start_matches("0x"), 16).unwrap();
            let mut bytes = vec![0; length.parse().unwrap()];
            board.read_physical(address, &mut bytes).unwrap();
            let words: Vec<String> = bytes
                .chunks(4)
                .map(|w| format!("{:08x}", u32::from_le_bytes(w.try_into().unwrap())))
                .collect();
            eprintln!("FUJIMOD shared XP4 dump {address:#x}: {}", words.join(" "));
        }
        #[cfg(all(feature = "xp5-startup", not(target_arch = "wasm32")))]
        if let Some(directory) = std::env::var_os("FUJIMOD_XP4_FRAMES") {
            for frame in board.display_frames() {
                let png =
                    crate::png_writer::rgba_png(frame.width, frame.height, &frame.rgba).unwrap();
                std::fs::write(
                    Path::new(&directory).join(format!("output{}.png", frame.output)),
                    png,
                )
                .unwrap();
            }
        }
        if std::env::var_os("FUJIMOD_XP4_STATE").is_some() {
            eprintln!("FUJIMOD shared XP4 state {}", board.state());
        }
        result.unwrap();
    }
}
