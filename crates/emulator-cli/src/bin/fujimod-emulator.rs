//! Native boot command: a camera description and a list of timed inputs, for every processor
//! generation.
#[path = "firmware_fetch/mod.rs"]
mod firmware_fetch;

use boot::host::Memory;
use fujimod_camera::{self as camera, CameraDescription, Library, StateDir};
use fujimod_catalog_configuration::RunCpuBackend;
use fujimod_catalog_resolution::ResolvedConfiguration;
use fujimod_emulator_boot::{self as boot, Options, StartupPath, media::CardInsert, xp5};
use fujimod_emulator_camera::{self as emulator, CardContents, CardFile};
use fujimod_emulator_cpu::ExecutionPolicy;
use std::{
    collections::BTreeMap,
    ffi::OsString,
    io::{self, Read as _, Write},
    path::PathBuf,
    process::ExitCode,
    time::{Duration, Instant},
};

const HELP: &str = "Usage: fujimod-emulator boot --camera CAMERA [--actions ACTIONS] [--seconds N] [--wall-seconds N]\n\
  [--output DIR] [--screenshot PNG] [--gui] [run flags]\n\
  fujimod-emulator open --camera CAMERA [--cpu-backend unicorn|dynarmic] [--picture SPEC]\n\
  [--picture-ev STOPS] [--picture-focus N|N%] [--gui]\n\
  fujimod-emulator firmware fetch --library DIR ID...\n\n\
firmware fetch downloads catalog-verified update files into DIR. IDs are firmware identities\n\
such as x70-110. The download contains only the public update, without a boot ROM.\n\n\
CAMERA is the camera description the MCP server's camera_open and Python's Board.open_camera take\n\
(catalog/schemas/emulator-camera.generated.schema.json): body (required, a catalog body such as\n\
xh2s), firmware (a version such as 7.30, a firmware id, or none; the body's newest when omitted),\n\
settings ({\"language\": \"en\", \"setup\": \"done\"}), sd_card, sd_card_2, cfexpress_card ({present,\n\
write_protected, files | directory | image}), date, scene, picture (bars, a BMP path, video:..., fifo:...\n\
or none; the flat stand-in when omitted), picture_ev (stops), picture_focus (N lens units or N% of\n\
the travel), engine, execution_policy, firmware_files\n\
({update, boot_rom}), application_plan, face_result_profile and overlays. The body record is the\n\
hardware and the firmware record says how it starts; the firmware's run configuration, when it has\n\
one, adds session defaults, and the body's processor decides the startup path. The firmware's\n\
files come from its source record under FUJIMOD_FIRMWARE_LIBRARY (or the current directory) unless\n\
firmware_files names them.\n\
ACTIONS is a list of timed inputs (catalog/schemas/emulator-actions.generated.schema.json), each\n\
{\"at_ms\": MS} and one of press ({control, hold_ms}), hold ({control}), release ({control}),\n\
set ({control, position}), gpio ({port, pin, high}), poke ({address, value}),\n\
power_input ({register, value}), hdmi ({connected: true}), usb ({connected: true}),\n\
usb_enumerate ({}, XP5: a host enumerates the port and the run prints the descriptors),\n\
ff80_identify ({}) and ff80_read ({address, size, sha256?}) (XP5: right after usb_enumerate, an\n\
ff80 session reads the device information, then each range in order, and prints its SHA-256),\n\
adc ({channel, sample}),\n\
picture (a picture spec, as\n\
the description's picture), picture_ev (stops) or picture_focus (N, N% or none).\n\
Each of CAMERA and ACTIONS is a file path, - for standard input (one of them at most), or inline\n\
JSON (an argument starting with { or [). Relative paths inside resolve from that file's directory,\n\
or the current directory for inline or standard-input JSON.\n\n\
--picture SPEC, --picture-ev STOPS and --picture-focus N|N% replace the description's picture,\n\
picture_ev and picture_focus.\n\
Run flags: --seconds N (guest time), --wall-seconds N (host time), --instruction-limit COUNT,\n\
--status-every N (guest time), --output DIR, --screenshot PNG, --trace FILE [--trace-limit N],\n\
--load-snapshot FILE, --save-snapshot FILE, --save-nor FILE (XP4), --save-card FILE, --quantum N,\n\
--mod MANIFEST...,\n\
--patch FILE, --stub NAME@ADDR=VALUE..., --discovery, --cpu-backend unicorn|dynarmic, and for XP5\n\
--manifest FILE, --watch-pcs ADDR[,ADDR...], --watch-writes ADDR:LEN[,...] (physical),\n\
--watch-reads ADDR:LEN[,...] (processor; one processor runs at a time),\n\
--dump ADDR:LEN[;...], --hash ADDR:LEN[;...],\n\
--handover-cache DIR [--handover-cache-max BYTES] (an XP5 Hypervisor start\n\
that enters at EL3 saves the board its EL3 stages reach on Unicorn and reuses it when this\n\
executable and every input match; per-firmware eviction budget 4 GiB by default,\n\
retaining the newest save even when it alone exceeds the budget).\n\
--gui opens the desktop window connected to the session; it applies --patch, timed from the\n\
window's start.\n\
boot prints a JSON report; it exits 0 at REC (EXR II, XP5) or at the end of the run, 2 at a stopped\n\
frontier.\n\n\
open adds FujiMod to the camera: its boot is stock, sd-card (FujiMod from sd_card, or the\n\
current release card downloaded into FUJIMOD_STATE_DIR when it names no files) or autostart (the\n\
card's loader installed into internal flash once and kept in the state directory). It restores a\n\
saved boot for the same camera when the state directory holds one and saves each new boot unless\n\
boot_cache is false, boots to REC and prints a JSON report of the body, firmware, boot, stage and\n\
engine. --gui opens the desktop window on the opened session.\n";

/// Where a JSON argument comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Source {
    File(PathBuf),
    Stdin,
    Inline(String),
}

impl Source {
    fn parse(argument: OsString, flag: &str) -> Result<Self, String> {
        let text = argument
            .into_string()
            .map_err(|_| format!("{flag} must be UTF-8"))?;
        let trimmed = text.trim_start();
        Ok(if text == "-" {
            Self::Stdin
        } else if trimmed.starts_with('{') || trimmed.starts_with('[') {
            Self::Inline(text)
        } else {
            Self::File(PathBuf::from(text))
        })
    }

    /// The JSON text and the directory its relative paths resolve from.
    fn read(&self, flag: &str) -> Result<(String, PathBuf), String> {
        let current = || std::env::current_dir().map_err(|error| error.to_string());
        match self {
            Self::Inline(text) => Ok((text.clone(), current()?)),
            Self::Stdin => {
                let mut text = String::new();
                io::stdin()
                    .read_to_string(&mut text)
                    .map_err(|error| format!("{flag}: standard input: {error}"))?;
                Ok((text, current()?))
            }
            Self::File(path) => {
                let text = std::fs::read_to_string(path)
                    .map_err(|error| format!("{flag} {}: {error}", path.display()))?;
                let directory = path
                    .parent()
                    .filter(|parent| !parent.as_os_str().is_empty())
                    .map_or_else(current, |parent| Ok(parent.to_owned()))?;
                Ok((text, directory))
            }
        }
    }

    /// Parse the JSON this source holds.
    fn parse_json<T: serde::de::DeserializeOwned>(
        &self,
        flag: &str,
    ) -> Result<(T, PathBuf), String> {
        let (text, base) = self.read(flag)?;
        let value = fujimod_catalog_configuration::parse_json(&text, flag)?;
        Ok((value, base))
    }
}

/// An instruction-entry trace a run records.
#[derive(Clone, Debug, PartialEq, Eq)]
struct TraceFlags {
    path: String,
    limit: Option<usize>,
}

/// The host-local flags of one run: its limits, outputs and debugging aids.
#[derive(Clone, Debug, Default, PartialEq)]
struct RunFlags {
    seconds: Option<f64>,
    wall_seconds: Option<f64>,
    instruction_limit: Option<u64>,
    status_every: Option<f64>,
    output: Option<String>,
    screenshot: Option<String>,
    trace: Option<TraceFlags>,
    load_snapshot: Option<String>,
    save_snapshot: Option<String>,
    save_nor: Option<String>,
    save_card: Option<String>,
    quantum: Option<usize>,
    mods: Vec<String>,
    patch: Option<String>,
    stubs: Vec<String>,
    discovery: bool,
    manifest: Option<String>,
    watch_pcs: Option<String>,
    watch_writes: Option<String>,
    watch_reads: Option<String>,
    dump: Option<String>,
    hash: Option<String>,
    cpu_backend: Option<String>,
    /// `--handover-cache`: where a Hypervisor start above EL1 saves and reuses the board its
    /// EL3 stages reach on Unicorn. Off when absent.
    handover_cache: Option<String>,
    /// `--handover-cache-max`: per-firmware eviction budget in bytes; retain
    /// the newest save even when it alone exceeds the budget.
    handover_cache_max: Option<u64>,
    /// `--picture`: the camera's picture, in place of the description's.
    picture: Option<String>,
    /// `--picture-ev`: the picture's brightness in stops, in place of the description's.
    picture_ev: Option<String>,
    /// `--picture-focus`: where the picture is in focus, in place of the description's.
    picture_focus: Option<String>,
}

/// The arguments of one command.
#[derive(Debug)]
struct Arguments {
    camera: Source,
    actions: Option<Source>,
    gui: bool,
    run: RunFlags,
}

enum Command {
    Boot(Arguments),
    Open(Arguments),
    FirmwareFetch(firmware_fetch::Arguments),
}

/// Flags that take a value; `--gui` and `--discovery` are switches.
const VALUED: [&str; 30] = [
    "--camera",
    "--actions",
    "--picture",
    "--picture-ev",
    "--picture-focus",
    "--seconds",
    "--wall-seconds",
    "--instruction-limit",
    "--status-every",
    "--output",
    "--screenshot",
    "--trace",
    "--trace-limit",
    "--load-snapshot",
    "--save-snapshot",
    "--save-nor",
    "--save-card",
    "--quantum",
    "--mod",
    "--patch",
    "--stub",
    "--manifest",
    "--watch-pcs",
    "--watch-writes",
    "--watch-reads",
    "--dump",
    "--hash",
    "--cpu-backend",
    "--handover-cache",
    "--handover-cache-max",
];

fn parse_command(args: impl Iterator<Item = OsString>) -> Result<Option<Command>, String> {
    let mut args = args.peekable();
    let command = match args.next().as_ref().and_then(|argument| argument.to_str()) {
        Some("--help" | "-h") => return Ok(None),
        Some("boot") => "boot",
        Some("open") => "open",
        Some("firmware") => return firmware_fetch::parse(args),
        _ => return Err(HELP.into()),
    };
    if args.peek().is_some_and(|a| a == "--help" || a == "-h") {
        return Ok(None);
    }
    let mut camera = None;
    let mut actions = None;
    let mut gui = false;
    let mut run = RunFlags::default();
    let mut texts: BTreeMap<String, String> = BTreeMap::new();
    while let Some(argument) = args.next() {
        let key = argument
            .to_str()
            .ok_or("option name is not UTF-8")?
            .to_owned();
        if key == "--gui" || key == "--discovery" {
            if command == "open" && key == "--discovery" {
                return Err("--discovery applies to boot, not open".into());
            }
            let flag = if key == "--gui" {
                &mut gui
            } else {
                &mut run.discovery
            };
            if std::mem::replace(flag, true) {
                return Err(format!("duplicate option: {key}"));
            }
            continue;
        }
        if !VALUED.contains(&key.as_str()) {
            return Err(format!(
                "unknown option: {key}; the camera description and the action list carry the camera's inputs"
            ));
        }
        if command == "open"
            && !matches!(
                key.as_str(),
                "--camera" | "--cpu-backend" | "--picture" | "--picture-ev" | "--picture-focus"
            )
        {
            return Err(format!("{key} applies to boot, not open"));
        }
        let value = args
            .next()
            .ok_or_else(|| format!("missing value for {key}"))?;
        match key.as_str() {
            "--camera" | "--actions" => {
                let source = Source::parse(value, &key)?;
                let slot = if key == "--camera" {
                    &mut camera
                } else {
                    &mut actions
                };
                if slot.replace(source).is_some() {
                    return Err(format!("duplicate option: {key}"));
                }
            }
            "--mod" | "--stub" => {
                let text = value
                    .into_string()
                    .map_err(|_| format!("{key} must be UTF-8"))?;
                if key == "--mod" {
                    run.mods.push(text);
                } else {
                    run.stubs.push(text);
                }
            }
            _ => {
                let text = value
                    .into_string()
                    .map_err(|_| format!("{key} must be UTF-8"))?;
                if texts.insert(key.clone(), text).is_some() {
                    return Err(format!("duplicate option: {key}"));
                }
            }
        }
    }
    let camera = camera.ok_or_else(|| format!("{command} needs --camera\n\n{HELP}"))?;
    if camera == Source::Stdin && actions == Some(Source::Stdin) {
        return Err("only one of --camera and --actions may read standard input".into());
    }
    let mut take = |key: &str| texts.remove(key);
    let seconds = |key: &str, text: Option<String>| -> Result<Option<f64>, String> {
        text.map(|text| {
            text.parse::<f64>()
                .ok()
                .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
                .ok_or_else(|| format!("{key} takes a nonnegative number of seconds"))
        })
        .transpose()
    };
    let number = |key: &str, text: Option<String>| -> Result<Option<u64>, String> {
        text.map(|text| {
            text.parse::<u64>()
                .ok()
                .filter(|value| *value > 0)
                .ok_or_else(|| format!("{key} takes a positive integer"))
        })
        .transpose()
    };
    let size = |key: &str, value: Option<u64>| -> Result<Option<usize>, String> {
        value
            .map(|value| usize::try_from(value).map_err(|_| format!("{key} is too large")))
            .transpose()
    };
    run.picture = take("--picture");
    run.picture_ev = take("--picture-ev");
    run.picture_focus = take("--picture-focus");
    run.seconds = seconds("--seconds", take("--seconds"))?;
    run.wall_seconds = seconds("--wall-seconds", take("--wall-seconds"))?;
    run.status_every = seconds("--status-every", take("--status-every"))?;
    run.instruction_limit = number("--instruction-limit", take("--instruction-limit"))?;
    run.quantum = size("--quantum", number("--quantum", take("--quantum"))?)?;
    let trace_limit = size(
        "--trace-limit",
        number("--trace-limit", take("--trace-limit"))?,
    )?;
    run.trace = match (take("--trace"), trace_limit) {
        (Some(path), limit) => Some(TraceFlags { path, limit }),
        (None, Some(_)) => return Err("--trace-limit requires --trace".into()),
        (None, None) => None,
    };
    run.output = take("--output");
    run.screenshot = take("--screenshot");
    run.load_snapshot = take("--load-snapshot");
    run.save_snapshot = take("--save-snapshot");
    run.save_nor = take("--save-nor");
    run.save_card = take("--save-card");
    run.patch = take("--patch");
    run.manifest = take("--manifest");
    run.watch_pcs = take("--watch-pcs");
    run.watch_writes = take("--watch-writes");
    run.watch_reads = take("--watch-reads");
    run.dump = take("--dump");
    run.hash = take("--hash");
    run.cpu_backend = take("--cpu-backend");
    run.handover_cache = take("--handover-cache");
    run.handover_cache_max = number("--handover-cache-max", take("--handover-cache-max"))?;
    if run.handover_cache_max.is_some() && run.handover_cache.is_none() {
        return Err("--handover-cache-max requires --handover-cache".into());
    }
    let arguments = Arguments {
        camera,
        actions,
        gui,
        run,
    };
    Ok(Some(if command == "boot" {
        Command::Boot(arguments)
    } else {
        Command::Open(arguments)
    }))
}

/// The firmware's files a boot runs, read once.
struct Files {
    update: boot::FirmwareFile,
    boot_rom: Option<boot::FirmwareFile>,
}

/// Everything one boot request resolved to, before the processor's runner takes it.
struct Boot {
    resolved: ResolvedConfiguration,
    files: Files,
    camera: CameraDescription,
    cards: emulator::Cards,
    settings: BTreeMap<String, String>,
    clock_seconds_2000: Option<u32>,
    scene: Option<PathBuf>,
    /// What the camera sees from its start: the description's `picture`,
    /// `picture_ev` and `picture_focus`.
    scene_start: Vec<emulator::SceneChange>,
    application_plan: Option<PathBuf>,
    library: Library,
    base: PathBuf,
    actions: Actions,
    /// The directory an action list's relative paths resolve from.
    actions_base: PathBuf,
    run: RunFlags,
    snapshot: Option<boot::SnapshotFile>,
    gui: bool,
}

/// A request's timed inputs, in the forms the runners schedule.
#[derive(Default)]
struct Actions {
    /// `t=SECONDS:KEY;-KEY` hold and release edges.
    keys: Vec<String>,
    /// `TIME_MS:KEY:HOLD_MS` presses.
    taps: Vec<String>,
    /// `CONTROL=POSITION@MS`.
    positions: Vec<String>,
    /// `(at_ms, port, pin, high)`.
    gpio: Vec<(u64, u8, u8, bool)>,
    /// `(at_ms, address, value)`.
    pokes: Vec<(u64, u64, u32)>,
    /// Changes to what the camera sees: guest milliseconds and the change as written.
    pictures: Vec<(u64, SceneAction)>,
    /// `TIME_MS:REGISTER=VALUE`.
    power: Vec<String>,
    /// `(at_ms, channel, sample)`.
    adcs: Vec<(u64, u8, u16)>,
    hdmi_at_ms: Option<u64>,
    usb_at_ms: Option<u64>,
    usb_enumerate_at_ms: Option<u64>,
    ff80_identify: bool,
    /// `(address, size, expected sha256)`, in order.
    ff80_reads: Vec<(u32, u32, Option<String>)>,
}

impl Actions {
    fn admit_xp5(&self) -> Result<(), String> {
        self.refuse("XP5", true, false, true, true)
    }

    fn from_list(actions: &[fujimod_camera::Action]) -> Result<Self, String> {
        use fujimod_camera::ActionInput;
        let mut built = Self::default();
        for action in actions {
            let at = action.at_ms;
            let seconds = Duration::from_millis(at).as_secs_f64();
            match &action.input {
                ActionInput::Hold(key) => built.keys.push(format!("t={seconds}:{}", key.control)),
                ActionInput::Release(key) => {
                    built.keys.push(format!("t={seconds}:-{}", key.control));
                }
                ActionInput::Press(press) => {
                    let hold = press.hold_ms.unwrap_or(150);
                    if hold == 0 {
                        return Err("a press's hold_ms must be positive".into());
                    }
                    built.taps.push(format!("{at}:{}:{hold}", press.control));
                }
                ActionInput::Set(set) => built
                    .positions
                    .push(format!("{}={}@{at}", set.control, set.position)),
                ActionInput::Gpio(gpio) => built.gpio.push((at, gpio.port, gpio.pin, gpio.high)),
                ActionInput::Poke(poke) => {
                    if poke.address & 3 != 0 {
                        return Err("a poke address needs 4-byte alignment".into());
                    }
                    built.pokes.push((at, poke.address, poke.value));
                }
                ActionInput::PowerInput(power) => built
                    .power
                    .push(format!("{at}:{}={}", power.register, power.value)),
                ActionInput::Adc(adc) => built.adcs.push((at, adc.channel, adc.sample)),
                ActionInput::Picture(picture) => built
                    .pictures
                    .push((at, SceneAction::Picture(picture.clone()))),
                ActionInput::PictureEv(stops) => {
                    built.pictures.push((at, SceneAction::Stops(*stops)))
                }
                ActionInput::PictureFocus(focus) => {
                    built.pictures.push((at, SceneAction::Focus(focus.clone())))
                }
                ActionInput::Hdmi(sink) => {
                    if !sink.connected {
                        return Err("only connecting an HDMI sink is modeled".into());
                    }
                    if built.hdmi_at_ms.replace(at).is_some() {
                        return Err("an HDMI sink is connected once".into());
                    }
                }
                ActionInput::Usb(cable) => {
                    if !cable.connected {
                        return Err("only plugging in a USB cable is modeled".into());
                    }
                    if built.usb_at_ms.replace(at).is_some() {
                        return Err("a USB cable is plugged in once".into());
                    }
                }
                ActionInput::Ff80Read(read) => {
                    if read.size == 0 {
                        return Err("an ff80_read size must be positive".into());
                    }
                    if u64::from(read.size) > fujimod_emulator_boot::xp5::DUMP_LIMIT {
                        return Err(format!(
                            "an ff80_read size {:#x} exceeds {:#x}",
                            read.size,
                            fujimod_emulator_boot::xp5::DUMP_LIMIT
                        ));
                    }
                    if read.address.checked_add(read.size - 1).is_none() {
                        return Err(format!(
                            "an ff80_read range {:#x}+{:#x} passes the end of the 32-bit address space",
                            read.address, read.size
                        ));
                    }
                    if let Some(sha256) = &read.sha256
                        && (sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()))
                    {
                        return Err(format!(
                            "an ff80_read sha256 is 64 hexadecimal digits, not {sha256:?}"
                        ));
                    }
                    built
                        .ff80_reads
                        .push((read.address, read.size, read.sha256.clone()));
                }
                ActionInput::Ff80Identify(_) => {
                    if std::mem::replace(&mut built.ff80_identify, true) {
                        return Err("ff80_identify is given once".into());
                    }
                }
                ActionInput::UsbEnumerate(_) => {
                    if built.usb_enumerate_at_ms.replace(at).is_some() {
                        return Err("the USB port is enumerated once".into());
                    }
                }
            }
        }
        Ok(built)
    }

    fn keys(&self) -> Option<String> {
        (!self.keys.is_empty()).then(|| self.keys.join(";"))
    }

    fn taps(&self) -> Option<String> {
        (!self.taps.is_empty()).then(|| self.taps.join(","))
    }

    /// Refuse the inputs a processor's runner does not schedule.
    fn refuse(
        &self,
        generation: &str,
        timed_writes: bool,
        power: bool,
        timed_pictures: bool,
        adc: bool,
    ) -> Result<(), String> {
        let is_xp5 = generation == "XP5";
        if !is_xp5 && self.hdmi_at_ms.is_some() {
            return Err(format!(
                "hdmi actions need an XP5 HDMI transmitter, not {generation}"
            ));
        }
        if !is_xp5
            && (self.usb_at_ms.is_some()
                || self.usb_enumerate_at_ms.is_some()
                || self.ff80_identify
                || !self.ff80_reads.is_empty())
        {
            return Err(format!(
                "usb, usb_enumerate and ff80 actions need an XP5 run, not {generation}"
            ));
        }
        if (self.ff80_identify || !self.ff80_reads.is_empty()) && self.usb_enumerate_at_ms.is_none()
        {
            return Err("ff80 actions follow a usb_enumerate action".into());
        }
        if !power && !self.power.is_empty() {
            return Err(format!(
                "power_input actions need an XP4 run, not {generation}"
            ));
        }
        if !timed_writes
            && (self.gpio.iter().any(|gpio| gpio.0 != 0)
                || self.pokes.iter().any(|poke| poke.0 != 0))
        {
            return Err(format!(
                "timed gpio and poke actions need an XP5 run; {generation} applies them at 0 ms"
            ));
        }
        if !adc && !self.adcs.is_empty() {
            return Err(format!(
                "adc actions need an XP5 or application-profile run, not {generation}"
            ));
        }
        if !timed_pictures && self.pictures.iter().any(|picture| picture.0 != 0) {
            return Err(format!(
                "timed picture, picture_ev and picture_focus actions need an XP5 or application run; {generation} applies them at 0 ms"
            ));
        }
        Ok(())
    }
}

/// A change to what the camera sees, as an action list writes it.
#[derive(Clone, Debug, PartialEq)]
enum SceneAction {
    Picture(String),
    Stops(f64),
    Focus(String),
}

impl Boot {
    /// The picture, picture_ev and picture_focus actions, with a BMP path resolved from the
    /// action list.
    fn pictures(&self) -> Result<Vec<(u64, emulator::SceneChange)>, String> {
        use emulator::{SceneChange, ScenePicture};
        self.actions
            .pictures
            .iter()
            .map(|(at, action)| {
                let change = match action {
                    SceneAction::Picture(spec) => {
                        SceneChange::Picture(match ScenePicture::parse(spec) {
                            ScenePicture::Bmp(file) => {
                                ScenePicture::Bmp(emulator::description::resolve(
                                    &self.actions_base,
                                    &file.to_string_lossy(),
                                ))
                            }
                            picture => picture,
                        })
                    }
                    SceneAction::Stops(stops) => SceneChange::Stops(*stops),
                    SceneAction::Focus(focus) => {
                        SceneChange::Focus(emulator::description::scene_focus(focus)?)
                    }
                };
                Ok((*at, change))
            })
            .collect()
    }

    /// A run flag's path, as given on the command line.
    fn path(&self, text: &Option<String>) -> Option<PathBuf> {
        text.as_deref().map(PathBuf::from)
    }

    /// A path the camera description names, relative to its directory.
    fn camera_path(&self, text: &Option<String>) -> Option<PathBuf> {
        text.as_deref()
            .map(|text| emulator::description::resolve(&self.base, text))
    }

    fn duration(seconds: Option<f64>, what: &str) -> Result<Option<Duration>, String> {
        seconds
            .map(|seconds| {
                Duration::try_from_secs_f64(seconds).map_err(|error| format!("--{what}: {error}"))
            })
            .transpose()
    }

    fn pc_trace(&self) -> Option<boot::TraceOutput> {
        self.run.trace.as_ref().map(|trace| boot::TraceOutput {
            path: PathBuf::from(&trace.path),
            limit: trace.limit.unwrap_or(200_000),
        })
    }

    fn execution_policy(&self, exact_default: bool) -> ExecutionPolicy {
        match self.camera.execution_policy {
            Some(fujimod_camera::ExecutionPolicyName::Exact) => ExecutionPolicy::Exact,
            Some(fujimod_camera::ExecutionPolicyName::Interactive) => ExecutionPolicy::Interactive,
            None if exact_default => ExecutionPolicy::Exact,
            None => ExecutionPolicy::Interactive,
        }
    }

    fn mods(&self) -> Vec<String> {
        self.run.mods.clone()
    }

    /// Refuse a run option the processor's runner does not record.
    fn refuse_run(&self, generation: &str, options: &[(&str, bool)]) -> Result<(), String> {
        for (name, set) in options {
            if *set {
                return Err(format!("--{name} does not apply to {generation} runs"));
            }
        }
        Ok(())
    }

    /// A card as the startup path takes it.
    fn card(card: &emulator::Card) -> CardInsert {
        let (image, files) = match &card.contents {
            CardContents::Image(path) => (Some(path.clone()), Vec::new()),
            CardContents::Files(files) => (
                None,
                files
                    .iter()
                    .map(|(name, file)| {
                        (
                            name.clone(),
                            match file {
                                CardFile::Source(path) => boot::media::CardFile::Path(path.clone()),
                                CardFile::Bytes(bytes) => {
                                    boot::media::CardFile::Bytes(bytes.clone())
                                }
                            },
                        )
                    })
                    .collect(),
            ),
        };
        CardInsert {
            present: card.present,
            write_protected: card.write_protected,
            image,
            files,
        }
    }

    /// The cards a run names, by SD slot; an omitted first card keeps the run's own.
    fn named_cards(&self) -> BTreeMap<u8, CardInsert> {
        [(1, &self.cards.sd_card), (2, &self.cards.sd_card_2)]
            .into_iter()
            .filter_map(|(slot, card)| card.as_ref().map(|card| (slot, Self::card(card))))
            .collect()
    }
}

/// The `--picture-ev` brightness in stops.
fn command_line_stops(text: &str) -> Result<f64, String> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|stops| stops.is_finite() && stops.abs() <= 30.)
        .ok_or_else(|| format!("--picture-ev takes a number of stops within ±30, not {text}"))
}

/// Override a request's picture (a BMP path relative to the current directory), brightness
/// and focus with the command line's.
fn command_line_scene(
    run: &RunFlags,
    picture: &mut Option<emulator::ScenePicture>,
    stops: &mut Option<f64>,
    focus: &mut Option<emulator::SceneFocus>,
) -> Result<(), String> {
    if let Some(spec) = &run.picture {
        *picture = Some(emulator::ScenePicture::parse(spec));
    }
    if let Some(text) = &run.picture_ev {
        *stops = Some(command_line_stops(text)?);
    }
    if let Some(text) = &run.picture_focus {
        *focus = emulator::description::scene_focus(text)?;
    }
    Ok(())
}

/// The changes that show a request's picture, brightness and focus from the camera's start.
fn scene_start(
    picture: &Option<emulator::ScenePicture>,
    stops: Option<f64>,
    focus: Option<emulator::SceneFocus>,
) -> Vec<emulator::SceneChange> {
    use emulator::SceneChange;
    picture
        .clone()
        .map(SceneChange::Picture)
        .into_iter()
        .chain(stops.map(SceneChange::Stops))
        .chain(focus.map(|focus| SceneChange::Focus(Some(focus))))
        .collect()
}

/// Resolve a boot's camera and actions to its run configuration, files and inputs.
fn resolve_boot(arguments: &Arguments) -> Result<Boot, String> {
    let (camera, base): (CameraDescription, PathBuf) = arguments.camera.parse_json("--camera")?;
    let (actions, actions_base) = match &arguments.actions {
        Some(source) => source.parse_json::<fujimod_camera::Actions>("--actions")?,
        None => (fujimod_camera::Actions::default(), PathBuf::from(".")),
    };
    let camera = &camera;
    for (field, set) in [
        ("boot", camera.boot.is_some()),
        ("hold", camera.hold.is_some()),
        ("loader_image", camera.loader_image.is_some()),
        ("run_to_rec", camera.run_to_rec.is_some()),
        ("boot_cache", camera.boot_cache.is_some()),
        ("snapshot", camera.snapshot.is_some()),
    ] {
        if set {
            return Err(format!(
                "{field} opens a camera with `open`, the MCP server or Python; a boot run \
                 starts at power-on (use --load-snapshot to restore a checkpoint)"
            ));
        }
    }
    // XP5 boot restores its linear flash through the startup medium, before execution.
    // Keep it out of the higher-level open API, which models EXR II flash images.
    let mut startup_camera = camera.clone();
    startup_camera.flash_image = None;
    let mut request = emulator::description::request(&startup_camera, &base)?;
    command_line_scene(
        &arguments.run,
        &mut request.picture,
        &mut request.picture_ev,
        &mut request.picture_focus,
    )?;
    let explicit_backend = arguments
        .run
        .cpu_backend
        .as_deref()
        .map(str::parse)
        .transpose()?;
    request.cpu_backend =
        explicit_backend.or(arguments.run.discovery.then_some(RunCpuBackend::Unicorn));
    // A boot run reads its internal flash image itself; the camera object names it as a path.
    request.nand_image = None;
    let library = match &request.files {
        emulator::FirmwareInput::Files { .. } => Library::without_directory(),
        emulator::FirmwareInput::Library => Library::from_env(),
    }
    .map_err(|error| error.to_string())?;
    let plan = emulator::plan(&library, &request).map_err(|error| error.to_string())?;
    if let Some(image) = &camera.flash_image {
        if plan.path != StartupPath::Xp5 {
            return Err("boot camera.flash_image currently requires XP5".into());
        }
        let path = emulator::description::resolve(&base, image);
        let size = std::fs::metadata(&path)
            .map_err(|error| format!("{}: {error}", path.display()))?
            .len();
        if size != 0x0800_0000 {
            return Err(
                "an XP5 boot flash_image must contain the complete 128 MiB aperture".into(),
            );
        }
    }
    let rom = emulator::rom_read(
        plan.boot_rom,
        plan.resolved.reference.firmware.boot_rom.is_some(),
    );
    let files = match (&request.files, rom) {
        (emulator::FirmwareInput::Library, emulator::RomRead::Skip) => {
            library.files(&plan.firmware, false)
        }
        (emulator::FirmwareInput::Library, emulator::RomRead::WhenAvailable) => {
            library.files_with_available_rom(&plan.firmware)
        }
        (emulator::FirmwareInput::Library, emulator::RomRead::Required) => {
            library.files(&plan.firmware, true)
        }
        (emulator::FirmwareInput::Files { update, boot_rom }, rom) => library.files_from(
            &plan.firmware,
            update,
            if rom == emulator::RomRead::Skip {
                None
            } else {
                boot_rom.as_deref()
            },
        ),
    }
    .map_err(|error| error.to_string())?;
    if rom == emulator::RomRead::Required && files.boot_rom.is_none() {
        return Err(format!(
            "firmware {} starts from the boot ROM; firmware_files names no boot_rom",
            plan.firmware
        ));
    }
    let mut resolved = plan.resolved;
    let snapshot = if plan.path == StartupPath::Xp5 {
        None
    } else {
        arguments
            .run
            .load_snapshot
            .as_deref()
            .map(std::path::Path::new)
            .map(boot::SnapshotFile::read)
            .transpose()?
    };
    if let Some(snapshot) = &snapshot
        && explicit_backend.is_none()
    {
        resolved.override_cpu_backend(snapshot.cpu_backend()?)?;
    }
    Ok(Boot {
        resolved,
        files: Files {
            update: boot::FirmwareFile::Measured(files.update),
            boot_rom: files.boot_rom.map(boot::FirmwareFile::Bytes),
        },
        actions: Actions::from_list(&actions.0)?,
        actions_base,
        camera: camera.clone(),
        cards: request.cards,
        settings: request.settings,
        clock_seconds_2000: request.clock_seconds_2000,
        scene: request.scene,
        scene_start: scene_start(&request.picture, request.picture_ev, request.picture_focus),
        application_plan: request.application_plan,
        library,
        base,
        run: arguments.run.clone(),
        snapshot,
        gui: arguments.gui,
    })
}

/// What a finished run reports to the shell.
struct Outcome {
    success: bool,
}

fn prepare_mod(
    resolved: &ResolvedConfiguration,
    model: fujimod_emulator_cpu::Model,
    manifests: &[String],
) -> Result<Option<boot::mod_loader::Loaded>, String> {
    if manifests.is_empty() {
        return Ok(None);
    }
    let firmware = &resolved.reference.firmware;
    let update = firmware
        .update
        .as_ref()
        .ok_or("mod needs a verified firmware update")?;
    boot::mod_loader::prepare(
        boot::mod_loader::Target {
            id: &firmware.id,
            sha256: &update.sha256,
            model,
        },
        manifests,
        |_, _| Ok(()),
    )
    .map(Some)
}

fn run_exr2(mut boot_options: Boot) -> Result<Outcome, String> {
    let run = boot_options.run.clone();
    boot_options.refuse_run(
        "EXR II",
        &[
            ("manifest", run.manifest.is_some()),
            ("watch_pcs", run.watch_pcs.is_some()),
            ("watch_writes", run.watch_writes.is_some()),
            ("watch_reads", run.watch_reads.is_some()),
            ("dump", run.dump.is_some()),
            ("hash", run.hash.is_some()),
            ("save_nor", run.save_nor.is_some()),
            ("save_card", run.save_card.is_some()),
        ],
    )?;
    boot_options
        .actions
        .refuse("EXR II", false, false, false, false)?;
    if boot_options.cards.sd_card_2.is_some() {
        return Err("an EXR II body has one SD card slot".into());
    }
    let mut resolved = boot_options.resolved.clone();
    let mut loaded_mod = prepare_mod(
        &resolved,
        fujimod_emulator_cpu::Model::CortexR5F,
        &boot_options.mods(),
    )?;
    if let Some(path) = &boot_options.scene {
        boot::host::set_exr2_scene(&mut resolved, path)?;
    }
    if let Some(quantum) = run.quantum {
        resolved
            .configuration
            .execution
            .as_mut()
            .ok_or("configuration has no execution policy")?
            .quantum = quantum;
    }
    let edges = boot::host::parse_keys(
        boot_options.actions.keys().as_deref(),
        boot_options.actions.taps().as_deref(),
    )?;
    let automatic_setup = edges.is_empty();
    let mut keys = fujimod_emulator_controls::Keys::new(
        &resolved.reference,
        edges.into_iter().map(|edge| {
            (
                boot::host::duration_ticks(edge.delay, boot::EXR2_TICKS_PER_SECOND),
                edge.name,
                edge.pressed,
            )
        }),
        boot::EXR2_TICKS_PER_SECOND,
    )?;
    let first = boot_options.cards.first();
    let camera = emulator::settings_camera(&boot_options.library, &resolved)
        .map_err(|error| error.to_string())?;
    let options = Options {
        update: boot_options.files.update.clone(),
        boot_rom: boot_options.files.boot_rom.clone(),
        nand: boot_options.camera_path(&boot_options.camera.nand_image),
        settings: None,
        clock_seconds_2000: boot_options.clock_seconds_2000,
        preferred_languages: boot_options
            .settings
            .get("language")
            .cloned()
            .into_iter()
            .collect(),
        camera,
        access_point: boot_options
            .camera
            .access_point
            .clone()
            .map(serde_json::Value::Object),
        capability_reply: None,
        phone: None,
        sd_card_transfer_ticks: first.transfer_ticks,
        lens: None,
        card_layout: first.layout.clone(),
        card_initialization_fault: first.initialization_fault.clone(),
        data_cache_checked: Vec::new(),
    };
    let screenshot = boot_options.path(&run.screenshot);
    let limit = run.instruction_limit.unwrap_or(2_000_000_000);
    let pc_trace = boot_options.pc_trace();
    let cpu_backend = resolved.configuration.cpu_backend();
    let execution_policy =
        boot_options.execution_policy(pc_trace.is_some() || cpu_backend == RunCpuBackend::Dynarmic);
    let mode = boot::discovery_mode(run.discovery);
    let stubs = run
        .stubs
        .iter()
        .map(|specification| boot::host::parse_stub(specification))
        .collect::<Result<Vec<_>, _>>()?;
    let selection = resolved.reference.clone();
    let mut session = boot::open(resolved, boot::StartupInputs::Exr2 { options, mode })?.session;
    for change in &boot_options.scene_start {
        session.change_scene(change)?;
    }
    for (_, change) in boot_options.pictures()? {
        session.change_scene(&change)?;
    }
    session.board.install_discovery_callee_stubs(&stubs)?;
    if let Some(snapshot) = boot_options.snapshot.take() {
        snapshot.restore(&mut session)?;
    }
    boot::media::insert(&mut session, &Boot::card(&first))?;
    for (_, port, pin, high) in &boot_options.actions.gpio {
        fujimod_emulator_controls::set_gpio(&mut session, *port, *pin, *high)?;
    }
    for (_, address, word) in &boot_options.actions.pokes {
        session
            .board
            .write_physical(*address, &word.to_le_bytes())?;
    }
    session.board.set_execution_policy(execution_policy)?;
    boot::host::schedule_positions(
        &mut session,
        &selection,
        boot::EXR2_TICKS_PER_SECOND,
        &boot_options.actions.positions,
    )?;
    let trace = pc_trace
        .as_ref()
        .map(|output| output.begin(&session))
        .transpose()?;
    let duration = Boot::duration(run.seconds, "seconds")?;
    let status = Boot::duration(run.status_every, "status_every")?;
    let directory = boot_options.path(&run.output);
    let outputs = boot::output::Outputs::default();
    if let Some(directory) = &directory {
        outputs.add(0, directory.clone())?;
    }
    let mut patches =
        boot::patch::Schedule::from_path(boot_options.path(&run.patch).as_deref(), &[])?;
    let stubbed = stubs.iter().map(|stub| stub.address).collect::<Vec<_>>();
    let start = session.board.now();
    let mut next_status = status.map(|_| start);
    let mut next_frame = session.board.now();
    let report = boot::to_rec_with_actions(
        &mut session,
        limit,
        duration,
        automatic_setup,
        |session| {
            let key_deadline = keys.advance(session, start)?;
            let patch_deadline = patches.advance(
                &session.board,
                session.board.now(),
                start,
                boot::EXR2_TICKS_PER_SECOND,
            )?;
            if let Some(loaded) = &mut loaded_mod {
                loaded.advance(
                    &boot::mod_loader::BoardMachine(&session.board),
                    session.board.now(),
                    &stubbed,
                )?;
            }
            Ok(key_deadline.into_iter().chain(patch_deadline).min())
        },
        |session, status_report| {
            let now = session.board.now();
            if next_status.is_some_and(|tick| now >= tick) {
                let milliseconds = status.unwrap().as_millis();
                eprintln!(
                    "FUJIMOD status {}",
                    serde_json::to_string(status_report).map_err(|error| error.to_string())?
                );
                next_status = (milliseconds != 0).then(|| {
                    now.saturating_add(
                        ((milliseconds * u128::from(boot::EXR2_TICKS_PER_SECOND)) / 1000)
                            .min(u128::from(u64::MAX)) as u64,
                    )
                });
            }
            if directory.is_some()
                && now >= next_frame
                && let Some(instance) = status_report.scanout_instance
            {
                outputs.capture_rec(session, instance, now)?;
                next_frame = now.saturating_add(boot::EXR2_TICKS_PER_SECOND / 30);
            }
            Ok(())
        },
    );
    outputs.finish()?;
    if let Some((output, trace)) = pc_trace.zip(trace) {
        output.write(trace)?;
    }
    session.board.check_discovery_callee_stubs()?;
    let report = report?;
    if let Some(directory) = directory {
        let path = directory.join("board-state.json");
        boot::state_artifact::write_board(&path, &session.board)?;
    }
    if let Some(path) = boot_options.path(&run.save_snapshot) {
        boot::save_snapshot(&session, &path)?;
    }
    let mut receipt = serde_json::to_value(&report).map_err(|error| error.to_string())?;
    receipt["cpu_backend"] = serde_json::json!(cpu_backend);
    receipt["run_report"] = serde_json::json!(session.board.run_report()?);
    if let Some(loaded) = loaded_mod {
        receipt["mod"] = loaded.report(&boot::mod_loader::BoardMachine(&session.board));
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&receipt).map_err(|error| error.to_string())?
    );
    if let Some(path) = screenshot {
        std::fs::write(&path, boot::screenshot(&session)?)
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(Outcome {
        success: matches!(report.status.as_str(), "rec" | "time-limit" | "powered-off"),
    })
}

/// The value or absence of each handover cache process setting, from `read`.
/// A value that is not Unicode refuses: converting it would key two different
/// values alike.
fn stated_process_settings(
    read: impl Fn(&str) -> Option<OsString>,
) -> Result<Vec<(String, Option<String>)>, String> {
    xp5::PROCESS_SETTINGS
        .iter()
        .map(|name| {
            let value = read(name)
                .map(|value| {
                    value.into_string().map_err(|_| {
                        format!("{name} is not Unicode; the handover cache needs it to be")
                    })
                })
                .transpose()?;
            Ok((name.to_string(), value))
        })
        .collect()
}

/// The handover cache `--handover-cache` names, keyed by this executable's own bytes.
fn handover_cache(
    boot_options: &Boot,
    run_options: &RunFlags,
) -> Result<Option<xp5::HandoverCache>, String> {
    let Some(directory) = boot_options.path(&run_options.handover_cache) else {
        return Ok(None);
    };
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let native = xp5::NativeIdentity::executable_file(&executable)?;
    // This process runs the board, so its own settings are the ones to state.
    let settings = stated_process_settings(|name| std::env::var_os(name))?;
    xp5::HandoverCache::new(
        directory,
        run_options.handover_cache_max.unwrap_or(4 << 30),
        native,
    )?
    .with_process_settings(settings)
    .map(Some)
}

fn run_xp5(boot_options: Boot) -> Result<Outcome, String> {
    let run_options = boot_options.run.clone();
    boot_options.refuse_run(
        "XP5",
        &[
            ("save_nor", run_options.save_nor.is_some()),
            ("save_card", run_options.save_card.is_some()),
        ],
    )?;
    boot_options.actions.admit_xp5()?;
    if boot_options.camera.nand_image.is_some() {
        return Err("camera.nand_image does not apply to XP5 runs".into());
    }
    let pc_trace = boot_options.pc_trace();
    let execution_policy = boot_options.execution_policy(pc_trace.is_some());
    let gpio = (!boot_options.actions.gpio.is_empty()).then(|| {
        boot_options
            .actions
            .gpio
            .iter()
            .map(|(at, port, pin, high)| format!("{port}:{pin}={}@{at}", u8::from(*high)))
            .collect::<Vec<_>>()
            .join(",")
    });
    let gui = boot_options.gui;
    let ff80 = boot_options.actions.ff80_identify || !boot_options.actions.ff80_reads.is_empty();
    if gui && ff80 {
        // The window serves the run's USB port itself; nothing would serve
        // the ff80 client's requests.
        return Err("ff80 actions do not run under --gui".into());
    }
    let run = xp5::Run {
        configuration: boot_options.resolved.clone(),
        load_snapshot: boot_options.path(&run_options.load_snapshot),
        save_snapshot: boot_options.path(&run_options.save_snapshot),
        flash_image: boot_options.camera_path(&boot_options.camera.flash_image),
        manifest: boot_options.path(&run_options.manifest),
        watch_pcs: run_options.watch_pcs.clone(),
        watch_writes: run_options.watch_writes.clone(),
        watch_reads: run_options.watch_reads.clone(),
        pc_trace,
        screenshot: boot_options.path(&run_options.screenshot),
        dump: run_options.dump.clone(),
        hash: run_options.hash.clone(),
        cards: boot_options.named_cards(),
        keys: boot_options.actions.keys(),
        gpio,
        adcs: boot_options.actions.adcs.clone(),
        hdmi_connect_at_ms: boot_options.actions.hdmi_at_ms,
        usb_connect_at_ms: boot_options.actions.usb_at_ms,
        usb_enumerate_at_ms: boot_options.actions.usb_enumerate_at_ms,
        usb_client: None,
        pokes: boot_options
            .actions
            .pokes
            .iter()
            .map(|(at, address, value)| format!("{address:#x}={value:#x}@{at}"))
            .collect(),
        press: boot_options.actions.taps(),
        settings: (!boot_options.actions.positions.is_empty())
            .then(|| boot_options.actions.positions.join(",")),
        camera_settings: boot_options.settings.clone(),
        discovery: run_options.discovery,
        stubs: run_options.stubs.clone(),
        patch_file: boot_options.path(&run_options.patch),
        mods: boot_options.mods(),
        scene: boot_options.scene.clone(),
        scene_start: boot_options.scene_start.clone(),
        scene_changes: boot_options.pictures()?,
        quantum: run_options.quantum,
        seconds: Boot::duration(run_options.seconds, "seconds")?,
        instruction_limit: run_options.instruction_limit,
        wall_seconds: Boot::duration(run_options.wall_seconds, "wall_seconds")?,
        handover_cache: handover_cache(&boot_options, &run_options)?,
        status_every: Boot::duration(run_options.status_every, "status_every")?
            .unwrap_or(Duration::from_secs(5)),
        execution_policy,
        output: boot_options
            .path(&run_options.output)
            .ok_or("an XP5 run needs --output")?,
        update: boot_options.files.update,
        boot_rom: boot_options.files.boot_rom,
    };
    if gui {
        let room = fujimod_emulator_gui::Room::loopback()?;
        let endpoint = room.endpoint().url.clone();
        let host = xp5::RunHost::open(run)?;
        let mut window = fujimod_emulator_gui::launch::connect(&endpoint)?;
        let report = fujimod_emulator_gui::serve(host, room, &mut || window.open())?;
        window.wait()?;
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
        );
        return Ok(Outcome { success: true });
    }
    let mut run = run;
    let client =
        ff80.then(|| ff80_client::spawn(&mut run, boot_options.actions.ff80_reads.clone()));
    let report = xp5::run_boot(run)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
    );
    if let Some(client) = client {
        // A failed exchange or a range that does not match its sha256 fails
        // the run, after its report.
        client
            .join()
            .map_err(|_| "ff80 client panicked".to_string())?
            .map_err(|error| format!("ff80: {error}"))?;
        eprintln!("FUJIMOD ff80: done");
    }
    Ok(Outcome { success: true })
}

fn run_application(mut options: Boot) -> Result<Outcome, String> {
    let run = options.run.clone();
    options.refuse_run(
        "application-profile",
        &[
            ("manifest", run.manifest.is_some()),
            ("watch_pcs", run.watch_pcs.is_some()),
            ("watch_writes", run.watch_writes.is_some()),
            ("watch_reads", run.watch_reads.is_some()),
            ("dump", run.dump.is_some()),
            ("hash", run.hash.is_some()),
        ],
    )?;
    options
        .actions
        .refuse("application-profile", false, true, true, true)?;
    let resolved = options.resolved.clone();
    let card = Boot::card(&options.cards.first());
    if !card.present || card.write_protected {
        return Err("an application-profile start always has a writable card".into());
    }
    let request = boot::application::Startup {
        update: options.files.update.clone(),
        plan: options.application_plan.clone(),
        card_image: card.image,
        card_files: card.files,
        second_card: options.cards.sd_card_2.as_ref().map(Boot::card),
        camera_settings: options.settings.clone(),
        discovery: run.discovery,
        quantum: run.quantum,
    };
    let instructions = run.instruction_limit;
    let duration = Boot::duration(run.seconds, "seconds")?;
    let output = options.path(&run.output);
    let screenshot = options.path(&run.screenshot);
    let status = Boot::duration(run.status_every, "status_every")?;
    let save_snapshot = options.path(&run.save_snapshot);
    let save_nor = options.path(&run.save_nor);
    let save_card = options.path(&run.save_card);
    let mut power_inputs = std::collections::VecDeque::from(if options.actions.power.is_empty() {
        Vec::new()
    } else {
        boot::host::parse_power_inputs(&options.actions.power.join(","))?
    });
    let trace_output = options.pc_trace();
    let cpu_backend = resolved.configuration.cpu_backend();
    let policy =
        options.execution_policy(trace_output.is_some() || cpu_backend == RunCpuBackend::Dynarmic);
    let mut patches = boot::patch::Schedule::from_path(options.path(&run.patch).as_deref(), &[])?;
    let scene = options
        .scene
        .as_deref()
        .map(boot::host::read_scene)
        .transpose()?;
    let mut adc_events = {
        let mut scheduled = options.actions.adcs.clone();
        scheduled.sort_by_key(|event| event.0);
        std::collections::VecDeque::from(
            scheduled
                .into_iter()
                .map(|(at, channel, sample)| (Duration::from_millis(at), channel, sample))
                .collect::<Vec<_>>(),
        )
    };
    let mut keys = boot::host::parse_keys(
        options.actions.keys().as_deref(),
        options.actions.taps().as_deref(),
    )?
    .into_iter()
    .map(|edge| {
        let wire = boot::application::KeyWire::resolve(&resolved.reference, &edge.name)?;
        Ok((edge.delay, wire, edge.pressed))
    })
    .collect::<Result<std::collections::VecDeque<_>, String>>()?;
    let mut loaded_mod = prepare_mod(
        &resolved,
        fujimod_emulator_cpu::Model::CortexA7,
        &options.mods(),
    )?;
    if resolved.reference.soc.id != "xp4" && (!power_inputs.is_empty() || save_nor.is_some()) {
        return Err(
            "power_input actions and --save-nor need an XP4 application-profile board".into(),
        );
    }
    let mut started = boot::application::open(&resolved, request)?;
    let stubs = run
        .stubs
        .iter()
        .map(|specification| boot::host::parse_stub(specification))
        .collect::<Result<Vec<_>, _>>()?;
    let stubbed = stubs.iter().map(|stub| stub.address).collect::<Vec<_>>();
    let boot::application::Board::Shared(session) = &mut started.board;
    for change in &options.scene_start {
        session.change_scene(change)?;
    }
    let mut pictures: std::collections::VecDeque<_> = {
        let mut pictures = options.pictures()?;
        pictures.sort_by_key(|(at, _)| *at);
        pictures.into()
    };
    if let Some(snapshot) = options.snapshot.take() {
        snapshot.restore(session)?;
    }
    session.board.set_execution_policy(policy)?;
    boot::host::schedule_positions(
        session,
        &resolved.reference,
        started.ticks_per_second,
        &options.actions.positions,
    )?;
    session.board.install_discovery_callee_stubs(&stubs)?;
    let trace = trace_output
        .as_ref()
        .map(|output| output.begin(session))
        .transpose()?;
    if let Some(scene) = scene {
        started.board.set_scene(&scene)?;
    }
    for (_, port, pin, high) in &options.actions.gpio {
        started.board.gpio_input(*port, *pin, *high)?;
    }
    for (_, address, word) in &options.actions.pokes {
        started.board.write(*address, &word.to_le_bytes())?;
    }
    let frames = boot::output::Outputs::default();
    if let Some(directory) = &output {
        frames.add(0, directory.clone())?;
    }
    let (_, start) = started.progress();
    let status_period =
        status.map(|duration| boot::host::duration_ticks(duration, started.ticks_per_second));
    let mut next_status = status_period.map(|_| start);
    let mut next_frame = output.as_ref().map(|_| start);
    let mut sequences = BTreeMap::new();
    let mut state = started.run_with(instructions, duration, |board| {
        let (counts, now) = board.progress();
        let deadline =
            |delay| start.saturating_add(boot::host::duration_ticks(delay, board.ticks_per_second));
        let mut next_key = None;
        while let Some((delay, wire, pressed)) = keys.front() {
            let at = deadline(*delay);
            if at > now {
                next_key = Some(at);
                break;
            }
            board.board.key_input(wire, *pressed)?;
            keys.pop_front();
        }
        let mut next_picture = None;
        while let Some((at_ms, change)) = pictures.front() {
            let at = deadline(Duration::from_millis(*at_ms));
            if at > now {
                next_picture = Some(at);
                break;
            }
            let boot::application::Board::Shared(session) = &mut board.board;
            session.change_scene(change)?;
            pictures.pop_front();
        }
        let mut next_power = None;
        while let Some(input) = power_inputs.front() {
            let at = deadline(input.delay);
            if at > now {
                next_power = Some(at);
                break;
            }
            board.board.power_input(input.register, input.value)?;
            power_inputs.pop_front();
        }
        let mut next_adc = None;
        while let Some(&(delay, channel, sample)) = adc_events.front() {
            let at = deadline(delay);
            if at > now {
                next_adc = Some(at);
                break;
            }
            board.board.adc_input(channel, sample)?;
            adc_events.pop_front();
        }
        let next_patch = patches.advance(&board.board, now, start, board.ticks_per_second)?;
        if let Some(loaded) = &mut loaded_mod {
            loaded.advance(&board.board, now, &stubbed)?;
        }
        if next_status.is_some_and(|at| at <= now) {
            let boot::application::Board::Shared(session) = &board.board;
            eprintln!(
                "FUJIMOD status {}",
                serde_json::json!({
                    "engine": board.engine,
                    "cpu_backend": cpu_backend,
                    "powered_off": session.powered_off(),
                    "instructions": counts,
                    "now": now
                })
            );
            next_status = status_period
                .filter(|period| *period != 0)
                .map(|period| now.saturating_add(period));
        }
        if next_frame.is_some_and(|at| at <= now) {
            frames.capture(
                output.as_deref().unwrap(),
                board.display_frames(),
                &mut sequences,
            )?;
            next_frame = Some(now.saturating_add((board.ticks_per_second / 30).max(1)));
        }
        Ok(next_status
            .into_iter()
            .chain(next_frame)
            .chain(next_patch)
            .chain(next_key)
            .chain(next_power)
            .chain(next_picture)
            .chain(next_adc)
            .min())
    })?;
    if let Some(directory) = &output {
        frames.capture(directory, started.display_frames(), &mut sequences)?;
        frames.finish()?;
    }
    if let Some(output) = trace_output
        && let Some(trace) = trace
    {
        output.write(trace)?;
    }
    let boot::application::Board::Shared(session) = &started.board;
    session.board.check_discovery_callee_stubs()?;
    started.write_back_card()?;
    if let Some(path) = save_snapshot {
        started.save_snapshot(&path)?;
    }
    if let Some(path) = save_nor {
        std::fs::write(&path, started.board.nor_medium()?)
            .map_err(|error| format!("{}: {error}", path.display()))?;
    }
    if let Some(path) = save_card {
        let written = boot::media::save(&path, &started.board.card_medium()?)?;
        eprintln!(
            "FUJIMOD card {}: {written} nonzero sectors saved",
            path.display()
        );
    }
    if let Some(path) = screenshot {
        let shown = started.display_frames();
        let frame = shown.first().ok_or("no active scanout published a frame")?;
        boot::output::Outputs::write_screenshot(&path, frame)?;
    }
    if let Some(loaded) = loaded_mod {
        state["mod"] = loaded.report(&started.board);
    }
    if !started.camera_settings.is_null() {
        state["camera_settings"] = started.camera_settings.clone();
    }
    state["cpu_backend"] = serde_json::json!(cpu_backend);
    if let Some(output) = output {
        let state = boot::state_artifact::write_value(&output.join("board-state.json"), state)?;
        let report = serde_json::to_string_pretty(&state).map_err(|error| error.to_string())?;
        println!("{report}");
    } else {
        let mut stdout = io::BufWriter::new(io::stdout().lock());
        serde_json::to_writer_pretty(&mut stdout, &state).map_err(|error| error.to_string())?;
        stdout.write_all(b"\n").map_err(|error| error.to_string())?;
        stdout.flush().map_err(|error| error.to_string())?;
    }
    Ok(Outcome { success: true })
}

/// Open any camera from its files and run it live in the desktop window.
fn run_window(mut options: Boot) -> Result<Outcome, String> {
    let request = boot::Request {
        update: options.files.update.clone(),
        boot_rom: options.files.boot_rom.clone(),
        nand: options.camera_path(&options.camera.nand_image),
        settings: None,
        camera: emulator::settings_camera(&options.library, &options.resolved)
            .map_err(|error| error.to_string())?,
        application_plan: options.application_plan.clone(),
        cards: options.named_cards(),
        discovery: options.run.discovery,
        execution_policy: ExecutionPolicy::Exact,
        execution_options: None,
        sd_card_transfer_ticks: None,
        card_layout: None,
        card_initialization_fault: None,
        data_cache_checked: Vec::new(),
        camera_settings: if boot::startup_path(&options.resolved)? == StartupPath::Exr2 {
            BTreeMap::new()
        } else {
            options.settings.clone()
        },
        clock_seconds_2000: options.clock_seconds_2000,
        scene: options.scene.clone(),
        access_point: options
            .camera
            .access_point
            .clone()
            .map(serde_json::Value::Object),
        lens: None,
    };
    let selection = options.resolved.reference.clone();
    let mut camera = boot::open_request(options.resolved.clone(), request)?;
    for change in &options.scene_start {
        camera.session.change_scene(change)?;
    }
    if let Some(snapshot) = options.snapshot.take() {
        snapshot.restore(&mut camera.session)?;
    }
    camera
        .session
        .board
        .set_execution_policy(options.execution_policy(
            options.resolved.configuration.cpu_backend() == RunCpuBackend::Dynarmic,
        ))?;
    // The run's patches, timed from the window's start.
    let patches =
        boot::patch::Schedule::from_path(options.path(&options.run.patch).as_deref(), &[])?;
    let live = fujimod_emulator_gui::Live::new(camera, selection).with_patches(patches)?;
    let room = fujimod_emulator_gui::Room::loopback()?;
    let mut window = fujimod_emulator_gui::launch::connect(&room.endpoint().url)?;
    let report = fujimod_emulator_gui::serve(live, room, &mut || window.open())?;
    window.wait()?;
    println!(
        "{}",
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
    );
    Ok(Outcome { success: true })
}

/// Open a camera with FujiMod from its description and report the boot it reached.
fn run_open(arguments: Arguments) -> Result<Outcome, String> {
    let started = Instant::now();
    let (description, base): (CameraDescription, PathBuf) =
        arguments.camera.parse_json("--camera")?;
    if description.snapshot.is_some() {
        return Err("open boots a camera; restore a snapshot with boot --load-snapshot".into());
    }
    let mut request = camera::Request::from_description(&description, &base)
        .map_err(|error| error.to_string())?;
    command_line_scene(
        &arguments.run,
        &mut request.camera.picture,
        &mut request.camera.picture_ev,
        &mut request.camera.picture_focus,
    )?;
    request.camera.cpu_backend = arguments
        .run
        .cpu_backend
        .as_deref()
        .map(str::parse)
        .transpose()?;
    let library = match &request.camera.files {
        emulator::FirmwareInput::Files { .. } => Library::without_directory(),
        emulator::FirmwareInput::Library => Library::from_env(),
    }
    .map_err(|error| error.to_string())?;
    let state = StateDir::from_env();
    let preset = request.preset;
    let opened = camera::open(&library, &state, request).map_err(|error| error.to_string())?;
    let mut report = serde_json::json!({
        "body": description.body,
        "firmware": opened.firmware,
        "boot": preset.name(),
        "release": opened.release,
        "execution_policy": opened.policy.name(),
        "engine": opened.engine,
        "cpu_backend": boot::cpu_backend(&opened.resolved),
        "stage": opened.stage.name(),
        "rec_unobserved": opened.rec_unobserved,
        "cached": opened.cached,
        "wall_seconds": started.elapsed().as_secs_f64(),
        "run_report": opened.session().board.run_report()?,
    });
    if arguments.gui {
        let selection = opened.resolved.reference.clone();
        let room = fujimod_emulator_gui::Room::loopback()?;
        let mut window = fujimod_emulator_gui::launch::connect(&room.endpoint().url)?;
        let served = fujimod_emulator_gui::serve(
            fujimod_emulator_gui::Live::new(opened.into_camera(), selection),
            room,
            &mut || window.open(),
        )?;
        window.wait()?;
        report["window"] = served;
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?
    );
    Ok(Outcome { success: true })
}

fn run() -> Result<Outcome, String> {
    match parse_command(std::env::args_os().skip(1))? {
        None => {
            print!("{HELP}");
            Ok(Outcome { success: true })
        }
        Some(Command::Open(arguments)) => run_open(arguments),
        Some(Command::Boot(arguments)) => run_boot(&arguments),
        Some(Command::FirmwareFetch(arguments)) => {
            firmware_fetch::run(arguments)?;
            Ok(Outcome { success: true })
        }
    }
}

fn run_boot(arguments: &Arguments) -> Result<Outcome, String> {
    let boot = resolve_boot(arguments)?;
    let path = boot::startup_path(&boot.resolved)?;
    if boot.gui && path != StartupPath::Xp5 {
        return run_window(boot);
    }
    match path {
        StartupPath::Exr2 => run_exr2(boot),
        StartupPath::Xp5 => run_xp5(boot),
        StartupPath::Application => run_application(boot),
    }
}

fn main() -> ExitCode {
    fujimod_emulator_exr2_board::register_board_builder();
    fujimod_emulator_models::register();
    match run() {
        Ok(Outcome { success: true }) => ExitCode::SUCCESS,
        Ok(Outcome { success: false }) => ExitCode::from(2),
        Err(error) => {
            eprintln!("fujimod-emulator: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn handover_process_settings_refuse_a_value_that_is_not_unicode() {
        use std::os::unix::ffi::OsStringExt;
        let unset = |_: &str| None;
        let stated = stated_process_settings(unset).unwrap();
        assert_eq!(stated.len(), xp5::PROCESS_SETTINGS.len());
        assert!(stated.iter().all(|(_, value)| value.is_none()));
        let set = |name: &str| (name == "XT5_ADC").then(|| OsString::from("1=0x10"));
        let stated = stated_process_settings(set).unwrap();
        assert!(stated.contains(&("XT5_ADC".into(), Some("1=0x10".into()))));
        // A lossy conversion would key two different values alike.
        let invalid =
            |name: &str| (name == "XT5_ADC").then(|| OsString::from_vec(vec![b'1', 0xff]));
        let error = stated_process_settings(invalid).err().unwrap();
        assert!(error.contains("XT5_ADC"), "{error}");
    }

    fn args<'a>(args: &'a [&'a str]) -> impl Iterator<Item = OsString> + 'a {
        args.iter().map(OsString::from)
    }

    fn arguments(command: Option<Command>) -> Arguments {
        match command {
            Some(Command::Boot(arguments) | Command::Open(arguments)) => arguments,
            _ => panic!("expected a camera command"),
        }
    }

    #[test]
    fn the_camera_and_actions_come_from_files_stdin_or_inline_json() {
        assert!(parse_command(args(&["--help"])).unwrap().is_none());
        assert!(parse_command(args(&["boot", "--help"])).unwrap().is_none());
        assert!(parse_command(args(&["xp5", "boot"])).is_err());
        assert!(parse_command(args(&[])).is_err());
        let file = arguments(parse_command(args(&["boot", "--camera", "xt5.json"])).unwrap());
        assert_eq!(file.camera, Source::File(PathBuf::from("xt5.json")));
        assert!(file.actions.is_none());
        let both = arguments(
            parse_command(args(&[
                "boot",
                "--camera",
                r#"{"body":"x70"}"#,
                "--actions",
                "-",
            ]))
            .unwrap(),
        );
        assert_eq!(both.camera, Source::Inline(r#"{"body":"x70"}"#.into()));
        assert_eq!(both.actions, Some(Source::Stdin));
        let list = arguments(
            parse_command(args(&["boot", "--camera", "a.json", "--actions", "[]"])).unwrap(),
        );
        assert_eq!(list.actions, Some(Source::Inline("[]".into())));
        let stdin = parse_command(args(&["boot", "--camera", "-", "--actions", "-"]));
        assert!(stdin.err().unwrap().contains("standard input"));
        assert!(
            parse_command(args(&["boot"]))
                .err()
                .unwrap()
                .contains("needs --camera")
        );
        assert!(parse_command(args(&["boot", "--camera", "a", "--camera", "b"])).is_err());
        assert!(parse_command(args(&["boot", "--camera", "a", "--gui", "--gui"])).is_err());
    }

    #[test]
    fn per_input_flags_are_gone_and_run_flags_parse() {
        for flag in [
            "--configuration",
            "--press",
            "--card-file",
            "--camera-settings",
            "--body",
            "--request",
        ] {
            let error = parse_command(args(&["boot", "--camera", "a.json", flag, "x"]))
                .err()
                .unwrap();
            assert!(error.contains("unknown option"), "{flag}: {error}");
        }
        let boot = arguments(
            parse_command(args(&[
                "boot",
                "--camera",
                "a.json",
                "--output",
                "out",
                "--seconds",
                "2.5",
                "--wall-seconds",
                "12.5",
                "--trace",
                "trace.bin",
                "--trace-limit",
                "10",
                "--mod",
                "a",
                "--mod",
                "b",
                "--discovery",
            ]))
            .unwrap(),
        );
        assert_eq!(boot.run.output.as_deref(), Some("out"));
        assert_eq!(boot.run.seconds, Some(2.5));
        assert_eq!(boot.run.wall_seconds, Some(12.5));
        assert_eq!(
            boot.run.trace,
            Some(TraceFlags {
                path: "trace.bin".into(),
                limit: Some(10)
            })
        );
        assert_eq!(boot.run.mods, ["a", "b"]);
        assert!(boot.run.discovery);
        // The handover cache is off unless named, and its bound needs a directory.
        assert_eq!(boot.run.handover_cache, None);
        let cached = arguments(
            parse_command(args(&[
                "boot",
                "--camera",
                "a.json",
                "--handover-cache",
                "saves",
                "--handover-cache-max",
                "1048576",
            ]))
            .unwrap(),
        );
        assert_eq!(cached.run.handover_cache.as_deref(), Some("saves"));
        assert_eq!(cached.run.handover_cache_max, Some(1 << 20));
        assert!(
            parse_command(args(&[
                "boot",
                "--camera",
                "a.json",
                "--handover-cache-max",
                "1048576",
            ]))
            .is_err()
        );
        assert!(parse_command(args(&["boot", "--camera", "a", "--seconds", "-1"])).is_err());
        assert!(parse_command(args(&["boot", "--camera", "a", "--trace-limit", "3"])).is_err());
        assert!(
            parse_command(args(&[
                "boot", "--camera", "a", "--output", "x", "--output", "y"
            ]))
            .is_err()
        );
        assert!(parse_command(args(&["open", "--camera", "a.json", "--output", "out"])).is_err());
    }

    #[test]
    fn xp5_accepts_switch_positions_and_hdmi_but_not_raw_power_inputs() {
        let actions = Actions {
            positions: vec!["power=OFF@1000".into()],
            hdmi_at_ms: Some(500),
            ..Default::default()
        };
        assert!(actions.refuse("XP5", true, false, true, true).is_ok());
        assert!(
            actions
                .refuse("EXR II", false, false, false, false)
                .is_err()
        );
        assert!(
            actions
                .refuse("application-profile", false, true, true, false)
                .is_err()
        );
        let with_raw_power = Actions {
            power: vec!["1000:0=1024".into()],
            ..actions
        };
        assert!(
            with_raw_power
                .refuse("XP5", true, false, true, true)
                .is_err()
        );
    }

    #[test]
    fn save_card_takes_one_path_on_boot() {
        let boot = arguments(
            parse_command(args(&[
                "boot",
                "--camera",
                "a.json",
                "--save-card",
                "card.img",
            ]))
            .unwrap(),
        );
        assert_eq!(boot.run.save_card.as_deref(), Some("card.img"));
        assert!(parse_command(args(&["boot", "--camera", "a.json", "--save-card"])).is_err());
        assert!(
            parse_command(args(&[
                "open",
                "--camera",
                "a.json",
                "--save-card",
                "card.img"
            ]))
            .is_err()
        );
    }

    #[test]
    fn a_camera_file_resolves_paths_from_its_directory() {
        let directory =
            std::env::temp_dir().join(format!("fujimod-cli-camera-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let file = directory.join("x70.json");
        std::fs::write(&file, r#"{"body": "x70"}"#).unwrap();
        let (camera, base): (CameraDescription, PathBuf) =
            Source::File(file).parse_json("--camera").unwrap();
        assert_eq!(base, directory);
        assert_eq!(camera.body, "x70");
        std::fs::remove_dir_all(&directory).unwrap();
    }

    /// `--picture` names the camera's picture on boot and open, once.
    #[test]
    fn picture_is_a_boot_and_open_flag() {
        for command in ["boot", "open"] {
            let Some(Command::Boot(parsed) | Command::Open(parsed)) =
                parse_command(args(&[command, "--camera", "a.json", "--picture", "bars"])).unwrap()
            else {
                panic!("{command} parses");
            };
            assert_eq!(parsed.run.picture.as_deref(), Some("bars"));
        }
        let Some(Command::Open(parsed)) = parse_command(args(&[
            "open",
            "--camera",
            "a.json",
            "--picture-ev",
            "2",
            "--picture-focus",
            "40%",
        ]))
        .unwrap() else {
            panic!("open parses");
        };
        let (mut picture, mut stops, mut focus) = (None, None, None);
        command_line_scene(&parsed.run, &mut picture, &mut stops, &mut focus).unwrap();
        assert_eq!(picture, None);
        assert_eq!(stops, Some(2.));
        assert_eq!(focus, Some(emulator::SceneFocus::Travel(0.4)));
        assert_eq!(
            scene_start(&picture, stops, focus),
            [
                emulator::SceneChange::Stops(2.),
                emulator::SceneChange::Focus(Some(emulator::SceneFocus::Travel(0.4))),
            ]
        );
        assert!(command_line_stops("31").is_err());
        assert!(command_line_stops("bright").is_err());
        assert!(
            parse_command(args(&[
                "boot",
                "--camera",
                "a",
                "--picture",
                "bars",
                "--picture",
                "none"
            ]))
            .is_err()
        );
    }

    /// A picture action at 0 ms applies on every runner; a later one needs a runner that
    /// schedules it.
    #[test]
    fn a_timed_picture_action_needs_a_runner_that_schedules_it() {
        let actions = |at_ms: u64| {
            let list: fujimod_camera::Actions = serde_json::from_value(serde_json::json!([
                {"at_ms": at_ms, "picture": "bars"}
            ]))
            .unwrap();
            Actions::from_list(&list.0).unwrap()
        };
        assert!(
            actions(0)
                .refuse("EXR II", false, false, false, false)
                .is_ok()
        );
        let error = actions(10)
            .refuse("EXR II", false, false, false, false)
            .unwrap_err();
        assert!(
            error.contains("timed picture, picture_ev and picture_focus actions"),
            "{error}"
        );
        assert!(actions(10).refuse("XP5", true, false, true, false).is_ok());
    }

    #[test]
    fn actions_become_the_runners_schedules() {
        let actions: fujimod_camera::Actions = serde_json::from_value(serde_json::json!([
            {"at_ms": 0, "hold": {"control": "MENU_OK"}},
            {"at_ms": 1500, "release": {"control": "MENU_OK"}},
            {"at_ms": 2000, "press": {"control": "UP", "hold_ms": 100}},
            {"at_ms": 2500, "press": {"control": "DOWN"}},
            {"at_ms": 3000, "set": {"control": "iso", "position": "A"}},
            {"at_ms": 0, "gpio": {"port": 1, "pin": 2, "high": true}},
            {"at_ms": 10, "poke": {"address": 4096, "value": 7}},
            {"at_ms": 22300, "power_input": {"register": 0, "value": 33920}},
            {"at_ms": 300, "adc": {"channel": 1, "sample": 100}},
            {"at_ms": 500, "hdmi": {"connected": true}},
            {"at_ms": 600, "usb": {"connected": true}},
            {"at_ms": 900, "usb_enumerate": {}},
            {"at_ms": 0, "picture": "bars"},
            {"at_ms": 4000, "picture": "card.bmp"},
            {"at_ms": 4500, "picture_ev": -1.5},
            {"at_ms": 5000, "picture_focus": "40%"}
        ]))
        .unwrap();
        let actions = Actions::from_list(&actions.0).unwrap();
        assert_eq!(actions.keys().unwrap(), "t=0:MENU_OK;t=1.5:-MENU_OK");
        assert_eq!(actions.taps().unwrap(), "2000:UP:100,2500:DOWN:150");
        assert_eq!(actions.positions, ["iso=A@3000"]);
        assert_eq!(actions.gpio, [(0, 1, 2, true)]);
        assert_eq!(actions.pokes, [(10, 4096, 7)]);
        assert_eq!(actions.power, ["22300:0=33920"]);
        assert_eq!(actions.adcs, [(300, 1, 100)]);
        assert_eq!(actions.hdmi_at_ms, Some(500));
        assert_eq!(actions.usb_at_ms, Some(600));
        assert_eq!(actions.usb_enumerate_at_ms, Some(900));
        assert_eq!(
            actions.pictures,
            [
                (0, SceneAction::Picture("bars".into())),
                (4000, SceneAction::Picture("card.bmp".into())),
                (4500, SceneAction::Stops(-1.5)),
                (5000, SceneAction::Focus("40%".into())),
            ]
        );
        let edges =
            boot::host::parse_keys(actions.keys().as_deref(), actions.taps().as_deref()).unwrap();
        assert_eq!(edges.len(), 6);
        assert!(
            actions
                .refuse("EXR II", false, false, false, false)
                .err()
                .unwrap()
                .contains("XP5")
        );
        let adc: fujimod_camera::Actions = serde_json::from_value(serde_json::json!([
            {"at_ms": 0, "adc": {"channel": 2, "sample": 840}}
        ]))
        .unwrap();
        let adc = Actions::from_list(&adc.0).unwrap();
        assert!(
            adc.refuse("XP5", true, false, true, false)
                .err()
                .unwrap()
                .contains("adc")
        );
        assert!(
            adc.refuse("application-profile", false, true, true, true)
                .is_ok()
        );
        let misaligned: fujimod_camera::Actions = serde_json::from_value(serde_json::json!([
            {"at_ms": 0, "poke": {"address": 2, "value": 1}}
        ]))
        .unwrap();
        assert!(Actions::from_list(&misaligned.0).is_err());
    }

    /// The USB cable and the host's enumeration are XP5 actions, each given once,
    /// and only plugging the cable in is modeled.
    #[test]
    fn usb_actions_are_xp5_actions_given_once() {
        let list = |value: serde_json::Value| {
            let list: fujimod_camera::Actions = serde_json::from_value(value).unwrap();
            Actions::from_list(&list.0)
        };
        let usb = list(serde_json::json!([
            {"at_ms": 1000, "usb": {"connected": true}},
            {"at_ms": 1500, "usb_enumerate": {}}
        ]))
        .unwrap();
        assert!(usb.refuse("XP5", true, false, true, false).is_ok());
        let error = usb
            .refuse("EXR II", false, false, false, false)
            .unwrap_err();
        assert!(error.contains("usb, usb_enumerate"), "{error}");
        assert!(
            usb.refuse("application-profile", false, true, true, true)
                .is_err()
        );
        for refused in [
            serde_json::json!([{"at_ms": 0, "usb": {"connected": false}}]),
            serde_json::json!([
                {"at_ms": 0, "usb": {"connected": true}},
                {"at_ms": 10, "usb": {"connected": true}}
            ]),
            serde_json::json!([{"at_ms": 0, "usb_enumerate": {}}, {"at_ms": 5, "usb_enumerate": {}}]),
        ] {
            assert!(list(refused.clone()).is_err(), "{refused}");
        }
        let unknown: Result<fujimod_camera::Actions, _> =
            serde_json::from_value(serde_json::json!([{"at_ms": 0, "usb_enumerate": {"port": 1}}]));
        assert!(unknown.is_err());
    }

    /// ff80 actions are XP5 actions served after the enumeration: they need
    /// one, identification is given once, and a read has bytes to read, ends
    /// within the 32-bit address space, fits the dump limit and expects a
    /// whole SHA-256.
    #[test]
    fn ff80_actions_follow_an_enumeration() {
        const SHA: &str = "9ac060fa0b114fda37020c5479d0cb1ccc80e89b1f23b7c9142ba9d037a5ce4b";
        let list = |value: serde_json::Value| {
            let list: fujimod_camera::Actions = serde_json::from_value(value).unwrap();
            Actions::from_list(&list.0)
        };
        let ff80 = list(serde_json::json!([
            {"at_ms": 1000, "usb": {"connected": true}},
            {"at_ms": 1500, "usb_enumerate": {}},
            {"at_ms": 1500, "ff80_identify": {}},
            {"at_ms": 1500, "ff80_read": {"address": 4096, "size": 16}},
            {"at_ms": 1500, "ff80_read": {"address": 8192, "size": 4, "sha256": SHA}},
            {"at_ms": 1500, "ff80_read": {"address": 0xffff_ff00u32, "size": 0x100}}
        ]))
        .unwrap();
        assert!(ff80.ff80_identify);
        assert_eq!(
            ff80.ff80_reads,
            [
                (4096, 16, None),
                (8192, 4, Some(SHA.to_string())),
                (0xffff_ff00, 0x100, None)
            ]
        );
        assert!(ff80.refuse("XP5", true, false, true, false).is_ok());
        let error = ff80
            .refuse("EXR II", false, false, false, false)
            .unwrap_err();
        assert!(error.contains("ff80"), "{error}");
        let alone = list(serde_json::json!([{"at_ms": 0, "ff80_identify": {}}])).unwrap();
        let error = alone.refuse("XP5", true, false, true, false).unwrap_err();
        assert!(error.contains("usb_enumerate"), "{error}");
        for refused in [
            serde_json::json!([{"at_ms": 0, "ff80_identify": {}}, {"at_ms": 0, "ff80_identify": {}}]),
            serde_json::json!([{"at_ms": 0, "ff80_read": {"address": 0, "size": 0}}]),
            serde_json::json!([{"at_ms": 0, "ff80_read": {"address": 0xffff_ff00u32, "size": 0x200}}]),
            serde_json::json!([{"at_ms": 0, "ff80_read": {"address": 0, "size": 0x100_0001}}]),
            serde_json::json!([{"at_ms": 0, "ff80_read": {"address": 0, "size": 4, "sha256": "00"}}]),
        ] {
            assert!(list(refused.clone()).is_err(), "{refused}");
        }
    }

    #[test]
    fn xp5_admits_adc_actions_at_start_and_later_guest_times() {
        for at_ms in [0, 1, 2500] {
            let list: fujimod_camera::Actions = serde_json::from_value(serde_json::json!([
                {"at_ms": at_ms, "adc": {"channel": 2, "sample": 840}}
            ]))
            .unwrap();
            let actions = Actions::from_list(&list.0).unwrap();
            assert_eq!(actions.adcs, [(at_ms, 2, 840)]);
            assert_eq!(actions.admit_xp5(), Ok(()));
            assert!(
                actions
                    .refuse("EXR II", false, false, false, false)
                    .is_err()
            );
        }
    }

    #[test]
    fn a_boot_refuses_the_open_only_camera_fields() {
        for field in ["boot", "snapshot", "hold"] {
            let text = format!(r#"{{"body": "x70", "{field}": "stock"}}"#);
            let error = resolve_boot(&Arguments {
                camera: Source::Inline(text),
                actions: None,
                gui: false,
                run: RunFlags::default(),
            })
            .err()
            .unwrap();
            assert!(error.starts_with(field), "{field}: {error}");
        }
    }

    #[test]
    fn native_default_honors_explicit_cpu_and_policy_overrides() {
        let library = Library::without_directory().unwrap();
        let default = if cfg!(all(
            feature = "dynarmic",
            any(target_arch = "aarch64", target_arch = "x86_64"),
            any(target_os = "linux", target_os = "macos")
        )) {
            RunCpuBackend::Dynarmic
        } else {
            RunCpuBackend::Unicorn
        };
        for (body, version, expected) in [
            ("xt3", "5.11", default),
            ("xt20", "2.11", default),
            ("x70", "1.10", default),
            ("xe2", "4.11", default),
            ("xt5", "4.31", RunCpuBackend::Unicorn),
        ] {
            let mut request =
                emulator::Request::new(body, emulator::FirmwareChoice::parse(Some(version)));
            request.run_to_rec = false;
            let backend = |request: &emulator::Request| {
                emulator::plan(&library, request)
                    .unwrap()
                    .resolved
                    .configuration
                    .cpu_backend()
            };
            assert_eq!(backend(&request), expected, "{body}");
            request.cpu_backend = Some(RunCpuBackend::Unicorn);
            assert_eq!(backend(&request), RunCpuBackend::Unicorn, "{body}");
            request.cpu_backend = None;
            request.policy = ExecutionPolicy::Interactive;
            assert_eq!(backend(&request), RunCpuBackend::Unicorn, "{body}");
        }
    }

    #[test]
    fn an_open_accepts_an_explicit_cpu_backend() {
        let arguments = arguments(
            parse_command(args(&[
                "open",
                "--camera",
                r#"{"body":"x70"}"#,
                "--cpu-backend",
                "unicorn",
            ]))
            .unwrap(),
        );
        assert_eq!(arguments.run.cpu_backend.as_deref(), Some("unicorn"));
    }
}

/// An ff80 session over the emulated USB port: fujimod-usb's own protocol
/// code, with the run's USB host as its endpoints.
mod ff80_client {
    use fujimod_emulator_boot::xp5::{Run, UsbReply, UsbRequest};
    use fujimod_usb::{
        connection::{Connection, InterfaceSelection, TransferOptions},
        emulator::{
            Completion, ControlRequest, ControlType, EndpointAddress, EndpointDescriptor,
            EndpointFuture, EndpointKind, EndpointProvider, Endpoints, InterfaceDescriptor,
            PacketSize, Recipient, TransferError,
        },
        ff80::commands::{
            info::InfoSelector,
            memory::{Address, DebugMemoryLimits, MemoryRange, ReadMemory},
        },
    };
    use sha2::{Digest, Sha256};
    use std::sync::mpsc::{Sender, channel};
    use std::{num::NonZeroU32, time::Duration};

    type Link = Sender<(UsbRequest, Sender<UsbReply>)>;

    /// The X100VI/X-T5 ff80 interface as the enumeration reported it.
    const SELECTION: InterfaceSelection = InterfaceSelection {
        configuration: 1,
        interface: 0,
        alternate: 0,
    };

    fn call(link: &Link, request: UsbRequest) -> UsbReply {
        let (reply, answer) = channel();
        link.send((request, reply))
            .map_err(|_| "the run stopped serving USB".to_string())?;
        answer
            .recv()
            .map_err(|_| "the run stopped serving USB".to_string())?
    }

    fn completion(result: UsbReply, transferred: usize) -> Completion {
        match result {
            Ok(_) => Completion {
                transferred,
                status: Ok(()),
            },
            Err(error) => {
                eprintln!("FUJIMOD ff80: transfer failed: {error}");
                Completion {
                    transferred: 0,
                    status: Err(TransferError::Fault),
                }
            }
        }
    }

    struct Port(Link);
    impl Endpoints for Port {
        fn control_out<'a>(
            &'a mut self,
            request: ControlRequest,
            data: &'a [u8],
        ) -> EndpointFuture<'a, Completion> {
            Box::pin(async move {
                let kind = match request.control_type {
                    ControlType::Standard => 0,
                    ControlType::Class => 1,
                    ControlType::Vendor => 2,
                } << 5;
                let recipient = match request.recipient {
                    Recipient::Device => 0,
                    Recipient::Interface => 1,
                    Recipient::Endpoint => 2,
                    Recipient::Other => 3,
                };
                let mut setup = [kind | recipient, request.request, 0, 0, 0, 0, 0, 0];
                setup[2..4].copy_from_slice(&request.value.to_le_bytes());
                setup[4..6].copy_from_slice(&request.index.to_le_bytes());
                let result = call(
                    &self.0,
                    UsbRequest::ControlOut {
                        setup,
                        data: data.to_vec(),
                    },
                );
                completion(result, data.len())
            })
        }
        fn bulk_out<'a>(
            &'a mut self,
            endpoint: EndpointAddress,
            data: &'a [u8],
        ) -> EndpointFuture<'a, Completion> {
            Box::pin(async move {
                let result = call(
                    &self.0,
                    UsbRequest::BulkOut {
                        endpoint: endpoint.get(),
                        data: data.to_vec(),
                    },
                );
                completion(result, data.len())
            })
        }
        fn bulk_in<'a>(
            &'a mut self,
            endpoint: EndpointAddress,
            data: &'a mut [u8],
        ) -> EndpointFuture<'a, Completion> {
            Box::pin(async move {
                match call(
                    &self.0,
                    UsbRequest::BulkIn {
                        endpoint: endpoint.get(),
                        length: data.len(),
                    },
                ) {
                    Ok(bytes) => {
                        let n = bytes.len().min(data.len());
                        data[..n].copy_from_slice(&bytes[..n]);
                        Completion {
                            transferred: bytes.len(),
                            status: Ok(()),
                        }
                    }
                    Err(error) => completion(Err(error), 0),
                }
            })
        }
        fn release(&mut self) -> EndpointFuture<'_, Result<(), TransferError>> {
            Box::pin(async { Ok(()) })
        }
    }

    struct Provider {
        link: Link,
        interfaces: Vec<InterfaceDescriptor>,
    }
    impl EndpointProvider for Provider {
        fn interfaces(&self) -> &[InterfaceDescriptor] {
            &self.interfaces
        }
        fn claim(
            &mut self,
            _selection: InterfaceSelection,
        ) -> EndpointFuture<'_, Result<Box<dyn Endpoints>, TransferError>> {
            Box::pin(async move {
                // SET_CONFIGURATION 1, as the host does before claiming.
                call(
                    &self.link,
                    UsbRequest::ControlOut {
                        setup: [0, 9, SELECTION.configuration, 0, 0, 0, 0, 0],
                        data: Vec::new(),
                    },
                )
                .map_err(|error| {
                    eprintln!("FUJIMOD ff80: SET_CONFIGURATION failed: {error}");
                    TransferError::Fault
                })?;
                Ok(Box::new(Port(self.link.clone())) as Box<dyn Endpoints>)
            })
        }
    }

    fn endpoint(address: u8, kind: EndpointKind, size: u16) -> EndpointDescriptor {
        EndpointDescriptor {
            address: EndpointAddress::new(address).expect("valid endpoint"),
            kind,
            packet_size: PacketSize::new(size).expect("nonzero"),
        }
    }

    /// Bytes per ff80 read command: conservative, not a measured device limit.
    const READ_CHUNK: u32 = 256;

    async fn read_range(
        session: &mut fujimod_usb::ff80::Session,
        address: u32,
        size: u32,
        expected: Option<&str>,
    ) -> Result<(), String> {
        let limits = DebugMemoryLimits {
            read: NonZeroU32::new(READ_CHUNK).unwrap(),
            write: NonZeroU32::MIN,
        };
        // The actions refuse a size over the dump limit, so this allocation
        // is bounded.
        let mut bytes = Vec::with_capacity(size as usize);
        while (bytes.len() as u32) < size {
            let offset = bytes.len() as u32;
            let at = address
                .checked_add(offset)
                .ok_or_else(|| format!("read {address:#x}+{size:#x} passes 0xffffffff"))?;
            let length = READ_CHUNK.min(size - offset);
            let range = MemoryRange::new(Address(at), NonZeroU32::new(length).unwrap())
                .map_err(|error| error.to_string())?;
            let request = ReadMemory::new(range, limits).map_err(|error| error.to_string())?;
            match session.read_memory(request).await {
                Ok(chunk) if chunk.len() == length as usize => bytes.extend(chunk),
                Ok(chunk) => {
                    return Err(format!(
                        "read {at:#x}+{length:#x} returned {} bytes",
                        chunk.len()
                    ));
                }
                Err(error) => return Err(format!("read {at:#x}+{length:#x} failed: {error}")),
            }
        }
        let digest: String = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let head: String = bytes.iter().take(16).map(|b| format!("{b:02x}")).collect();
        let verdict = match expected {
            Some(want) if want.eq_ignore_ascii_case(&digest) => "match",
            Some(_) => "MISMATCH",
            None => "no-expectation",
        };
        eprintln!(
            "FUJIMOD ff80: read {address:#x}+{size:#x} sha256={digest} {verdict} head={head}"
        );
        if verdict == "MISMATCH" {
            return Err(format!(
                "read {address:#x}+{size:#x} has sha256 {digest}, not {}",
                expected.unwrap_or_default()
            ));
        }
        Ok(())
    }

    async fn identify(link: Link, reads: Vec<(u32, u32, Option<String>)>) -> Result<(), String> {
        let mut provider = Provider {
            link,
            interfaces: vec![InterfaceDescriptor {
                selection: SELECTION,
                endpoints: vec![
                    endpoint(0x01, EndpointKind::Bulk, 512),
                    endpoint(0x81, EndpointKind::Bulk, 512),
                    endpoint(0x82, EndpointKind::Interrupt, 8),
                ],
            }],
        };
        let connection = Connection::open_emulated(
            &mut provider,
            SELECTION,
            TransferOptions {
                // Per transfer, in wall time: the guest runs far slower than a camera.
                timeout: Duration::from_secs(1800),
                max_reply_bytes: NonZeroU32::new(4096).unwrap(),
            },
        )
        .await
        .map_err(|error| error.to_string())?;
        let mut session = connection
            .begin_session(None)
            .await
            .map_err(|error| error.to_string())?;
        {
            let info = session.info();
            eprintln!(
                "FUJIMOD ff80: session open, id 0x{:04x}, packet {}, raw {:02x?}",
                info.id, info.advertised_packet_bytes, info.raw_open_reply
            );
        }
        // Serial is left out: it is personal data on an owner's dump.
        for selector in [
            InfoSelector::Vendor,
            InfoSelector::Manufacturer,
            InfoSelector::Product,
            InfoSelector::InternalVersion,
            InfoSelector::DeviceType,
            InfoSelector::Framework,
        ] {
            match session.device_info(selector).await {
                Ok(info) => eprintln!("FUJIMOD ff80: {selector:?} = {:?}", info.text),
                Err(error) => {
                    return Err(format!("{selector:?} failed: {error}"));
                }
            }
        }
        let started = std::time::Instant::now();
        let mut total = 0u64;
        for (address, size, expected) in &reads {
            if let Err(error) = read_range(&mut session, *address, *size, expected.as_deref()).await
            {
                // A failed exchange leaves the session's completion unknown; do not close it.
                eprintln!("FUJIMOD ff80: stopping after a failed read: {error}");
                return Err(error);
            }
            total += u64::from(*size);
        }
        if !reads.is_empty() {
            eprintln!(
                "FUJIMOD ff80: read {total} bytes in {:.1} s wall",
                started.elapsed().as_secs_f64()
            );
        }
        let closed = session.close().await.map_err(|error| error.to_string())?;
        eprintln!("FUJIMOD ff80: session closed, reply {closed:02x?}");
        Ok(())
    }

    /// Give the run a USB client and start the session on its own thread.
    pub fn spawn(
        run: &mut Run,
        reads: Vec<(u32, u32, Option<String>)>,
    ) -> std::thread::JoinHandle<Result<(), String>> {
        let (link, requests) = channel();
        run.usb_client = Some(requests);
        std::thread::spawn(move || futures_lite::future::block_on(identify(link, reads)))
    }
}
