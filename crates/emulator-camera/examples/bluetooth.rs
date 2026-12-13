//! Run the public X-E5 loader or setup path with an explicitly modeled Bluetooth controller.
//! Usage: bluetooth FWUP0036.DAT INSTRUCTIONS [--setup-start] [--as-installed] [--sd-card] [--dynarmic|--hypervisor] [--press CONTROL AT_MS HOLD_MS]... [--screen FILE.png] [--guest-profile FILE.json] [--watch-entry ADDRESS]... [--inspect-ram CORE|physical ADDRESS BYTES FILE] [--numeric-comparison] [--require-jpeg] [--join-wifi | --download-jpeg] [--restore-setup FILE] [--save-startup FILE|--restore-startup FILE] [--save-board-at-ms MS FILE|--restore-board FILE [--discover-mmio]] [--save-phone-at-ms MS FILE] [--restore-phone FILE] [--until-ms MS] [--expect startup|advertising|advertising-cycle|gatt|pairing|registration|reconnect|prompts|location|sync|shutter|geotag|wifi]
//! Dynarmic requires a build with that backend enabled. Hypervisor requires
//! supported macOS hardware and an executable with the required entitlement.
//! Interactive execution stops at block boundaries and can exceed a slice.
#[path = "bluetooth/advertising.rs"]
mod advertising;
#[path = "bluetooth/checkpoint.rs"]
mod checkpoint;
#[path = "bluetooth/import.rs"]
mod import;
#[path = "bluetooth/phone.rs"]
mod phone;
#[path = "bluetooth/ram.rs"]
mod ram;
#[path = "bluetooth/sc.rs"]
mod sc;
#[path = "bluetooth/sc_crypto.rs"]
mod sc_crypto;
#[path = "bluetooth/smp.rs"]
mod smp;
#[path = "bluetooth/stream.rs"]
mod stream;
use fujimod_emulator_camera::{
    ExecutionPolicy, FirmwareChoice, FirmwareInput, Library, Request, RunCpuBackend, RunEngine,
    open_unbooted,
};
use fujimod_emulator_devices::Device;
use fujimod_emulator_ip_arm::pl011::{BluetoothConfig, BluetoothModel, Central, Pl011};
use fujimod_emulator_parts_cyw43455::phone::Phone as WifiPhone;
use fujimod_emulator_session::contact_driver::Scheduled;
use fujimod_emulator_xp5_board::board::wifi::WifiHost;
use fujimod_fuji_bluetooth::{Advertisement, WifiAuthentication};
use serde_json::{Value, json};
use std::time::Duration;
use std::{collections::BTreeSet, path::PathBuf};

const UART_BASE: u64 = 0xff921000;
const SLICE: u64 = 1_000_000;

// An idle board can jump straight to its next device event. The simulated
// central lives outside the board, so include its next event in that limit.
fn window_end(
    until: Option<u64>,
    origin: u64,
    rate: u64,
    event: Option<Duration>,
) -> Result<Option<u64>, String> {
    let Some(event) = event else {
        return Ok(until);
    };
    // The phone samples whole milliseconds. Round up so that it sees
    // the event as due even when the board rate is not a multiple of 1000.
    let offset = event
        .as_millis()
        .checked_mul(u128::from(rate))
        .ok_or("phone event outside clock range")?
        .div_ceil(1000);
    let at = u64::try_from(offset)
        .ok()
        .and_then(|ticks| origin.checked_add(ticks))
        .ok_or("phone event outside clock range")?;
    Ok(Some(until.map_or(at, |limit| limit.min(at))))
}

fn camera_request(update: PathBuf, setup_start: bool, as_installed: bool) -> Request {
    let mut request = Request::new("xe5", FirmwareChoice::Named("xe5-112".into()));
    request.files = FirmwareInput::Files {
        update,
        boot_rom: None,
    };
    if setup_start {
        // The loader handoff begins at EL1. Let the earlier firmware stages
        // install the monitor before a radio operation can call it.
        request.overlays.push("xe5-112-setup-start".into());
    }
    if as_installed {
        // An empty settings request inherits the run preset, which normally
        // seeds a completed setup. Omit that preset's settings explicitly.
        request.overlays.push("xe5-112-as-installed".into());
    }
    request
}

fn run(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<(), String> {
    let usage = "usage: bluetooth FWUP0036.DAT INSTRUCTIONS [--setup-start] [--as-installed] [--sd-card] [--dynarmic|--hypervisor] [--press CONTROL AT_MS HOLD_MS]... [--screen FILE.png] [--guest-profile FILE.json] [--watch-entry ADDRESS]... [--inspect-ram CORE|physical ADDRESS BYTES FILE] [--numeric-comparison] [--require-jpeg] [--join-wifi | --download-jpeg] [--restore-setup FILE] [--save-startup FILE|--restore-startup FILE] [--save-board-at-ms MS FILE|--restore-board FILE [--discover-mmio]] [--save-phone-at-ms MS FILE] [--restore-phone FILE] [--until-ms MS] [--expect startup|advertising|advertising-cycle|gatt|pairing|registration|reconnect|prompts|location|sync|shutter|geotag|wifi]";
    let update = PathBuf::from(args.next().ok_or(usage)?);
    let budget: u64 = args
        .next()
        .ok_or(usage)?
        .to_str()
        .ok_or(usage)?
        .parse()
        .map_err(|_| "INSTRUCTIONS must be a positive integer")?;
    if budget == 0 {
        return Err("INSTRUCTIONS must be positive".into());
    }
    let mut backend = "unicorn";
    let mut setup_start = false;
    let mut as_installed = false;
    let mut sd_card = false;
    let mut presses = Vec::new();
    let mut screen = None;
    let mut dumps = Vec::new();
    let mut profile = None;
    let mut watch = BTreeSet::new();
    let mut numeric = false;
    let mut require_jpeg = false;
    let mut join_wifi = false;
    let mut download = false;
    let mut save_startup = None;
    let mut restore_setup = None;
    let mut restore_startup = None;
    let mut save_board = None;
    let mut save_phone = None;
    let mut restore_phone = None;
    let mut restore_board = None;
    let mut discover_mmio = false;
    let mut until_ms = None;
    let mut expect = None;
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--join-wifi") if !join_wifi => join_wifi = true,
            Some("--download-jpeg") if !join_wifi => {
                join_wifi = true;
                download = true;
            }
            Some("--sd-card") if !sd_card => sd_card = true,
            Some("--as-installed") if !as_installed => as_installed = true,
            Some("--setup-start") if !setup_start => setup_start = true,
            Some("--dynarmic") if backend == "unicorn" => backend = "dynarmic",
            Some("--hypervisor") if backend == "unicorn" => backend = "hypervisor",
            Some("--save-startup") if save_startup.is_none() && restore_startup.is_none() => {
                save_startup = Some(PathBuf::from(args.next().ok_or(usage)?));
            }
            Some("--restore-startup") if save_startup.is_none() && restore_startup.is_none() => {
                restore_startup = Some(PathBuf::from(args.next().ok_or(usage)?));
            }
            Some("--restore-setup") if restore_setup.is_none() => {
                restore_setup = Some(PathBuf::from(args.next().ok_or(usage)?));
            }
            Some("--restore-phone") if restore_phone.is_none() => {
                restore_phone = Some(PathBuf::from(args.next().ok_or(usage)?));
            }
            Some(flag @ ("--save-board-at-ms" | "--save-phone-at-ms")) => {
                let slot = if flag == "--save-phone-at-ms" {
                    &mut save_phone
                } else {
                    &mut save_board
                };
                if slot.is_some() || restore_board.is_some() {
                    return Err(usage.into());
                }
                let ms = args
                    .next()
                    .and_then(|s| s.to_str()?.parse::<u64>().ok())
                    .filter(|n| *n > 0)
                    .ok_or(usage)?;
                *slot = Some((ms, PathBuf::from(args.next().ok_or(usage)?)));
            }
            Some("--discover-mmio") if !discover_mmio => discover_mmio = true,
            Some("--restore-board") if restore_board.is_none() && save_board.is_none() => {
                restore_board = Some(PathBuf::from(args.next().ok_or(usage)?));
            }
            Some("--require-jpeg") if !require_jpeg => require_jpeg = true,
            Some("--numeric-comparison") if !numeric => numeric = true,
            Some("--guest-profile") if profile.is_none() => {
                profile = Some(PathBuf::from(args.next().ok_or(usage)?));
            }
            Some("--watch-entry") => {
                let arg = args.next().ok_or(usage)?;
                let text = arg.to_str().ok_or(usage)?;
                let address = match text.strip_prefix("0x") {
                    Some(hex) => u64::from_str_radix(hex, 16),
                    None => text.parse(),
                }
                .map_err(|_| "invalid --watch-entry address")?;
                watch.insert(address);
            }
            Some("--inspect-ram") => dumps.push(ram::Dump::parse(&mut args)?),
            Some("--screen") if screen.is_none() => {
                screen = Some(PathBuf::from(args.next().ok_or(usage)?))
            }
            Some("--until-ms") if until_ms.is_none() => {
                let ms = args
                    .next()
                    .and_then(|s| s.to_str()?.parse::<u64>().ok())
                    .filter(|n| *n > 0)
                    .ok_or(usage)?;
                until_ms = Some(ms);
            }
            Some("--expect") if expect.is_none() => {
                expect = Some(match args.next().as_deref().and_then(|s| s.to_str()) {
                    Some("startup") => "startup",
                    Some("advertising") => "advertising",
                    Some("advertising-cycle") => "advertising-cycle",
                    Some("gatt") => "gatt",
                    Some("pairing") => "pairing",
                    Some("registration") => "registration",
                    Some("reconnect") => "reconnect",
                    Some("prompts") => "prompts",
                    Some("location") => "location",
                    Some("sync") => "sync",
                    Some("shutter") => "shutter",
                    Some("geotag") => "geotag",
                    Some("wifi") => "wifi",
                    _ => return Err(usage.into()),
                });
            }
            Some("--press") => {
                let id = args.next().ok_or(usage)?.into_string().map_err(|_| usage)?;
                let mut millis = || {
                    args.next()
                        .and_then(|s| s.to_str()?.parse::<u64>().ok())
                        .ok_or(usage)
                };
                let start = millis()?;
                let hold = millis()?;
                if hold == 0 {
                    return Err("button hold must be positive".into());
                }
                presses.push((
                    id,
                    start,
                    start
                        .checked_add(hold)
                        .ok_or("button release time overflow")?,
                ));
            }
            _ => return Err(usage.into()),
        }
    }
    if !watch.is_empty() && profile.is_none() {
        return Err("--watch-entry requires --guest-profile".into());
    }
    if profile.is_some() && backend == "hypervisor" {
        return Err("--guest-profile requires Unicorn or Dynarmic".into());
    }
    if numeric
        && !matches!(
            expect,
            Some(
                "pairing"
                    | "registration"
                    | "reconnect"
                    | "prompts"
                    | "location"
                    | "sync"
                    | "shutter"
                    | "geotag"
                    | "wifi"
            )
        )
    {
        return Err(
            "--numeric-comparison requires --expect pairing, registration, reconnect, prompts, location, sync, shutter, geotag or wifi".into(),
        );
    }
    require_jpeg |= download;
    if require_jpeg && !matches!(expect, Some("shutter" | "wifi")) {
        return Err("--require-jpeg requires --expect shutter or wifi".into());
    }
    if join_wifi && expect != Some("wifi") {
        return Err("--join-wifi requires --expect wifi".into());
    }
    let geotag = expect == Some("geotag");
    require_jpeg |= geotag;
    if require_jpeg && presses.iter().any(|(id, _, _)| id == "shutter_button") {
        return Err("cannot combine a physical shutter press with a Bluetooth JPEG check".into());
    }
    if expect == Some("reconnect") && !numeric {
        return Err("--expect reconnect requires --numeric-comparison".into());
    }
    if save_startup.is_some() && expect != Some("startup") {
        return Err("--save-startup requires --expect startup".into());
    }
    let passive = restore_board.is_some();
    if restore_setup.is_some() && (passive || restore_startup.is_some() || restore_phone.is_some())
    {
        return Err("--restore-setup cannot be combined with another restore".into());
    }
    if discover_mmio && (!passive || until_ms.is_none()) {
        return Err("--discover-mmio requires --restore-board and --until-ms".into());
    }
    if restore_phone.is_some()
        && (expect != Some("wifi")
            || restore_startup.is_some()
            || !presses.is_empty()
            || numeric
            || passive)
    {
        return Err(
            "--restore-phone requires --expect wifi without pairing, input or another restore"
                .into(),
        );
    }
    if passive && (restore_startup.is_some() || expect.is_some() || !presses.is_empty()) {
        return Err(
            "--restore-board is passive and cannot use --restore-startup, --expect or --press"
                .into(),
        );
    }
    if save_phone
        .as_ref()
        .is_some_and(|(ms, _)| expect != Some("wifi") || until_ms.is_some_and(|end| *ms >= end))
    {
        return Err(
            "--save-phone-at-ms requires --expect wifi and a time before the run limit".into(),
        );
    }
    if save_board
        .as_ref()
        .is_some_and(|(ms, _)| until_ms.is_some_and(|end| *ms >= end))
    {
        return Err("--save-board-at-ms requires a time before the run limit".into());
    }
    let library = Library::without_directory().map_err(|e| e.to_string())?;
    let mut request = camera_request(update, setup_start, as_installed);
    // With no explicit medium, the X-E5 starts with both slots empty.
    if sd_card || require_jpeg {
        request.cards.sd_card = Some(Default::default());
    }
    request.run_to_rec = false;
    request.policy = if backend != "unicorn" {
        ExecutionPolicy::Interactive
    } else {
        ExecutionPolicy::Exact
    };
    request.engine = Some(if backend == "hypervisor" {
        RunEngine::Hypervisor
    } else {
        RunEngine::Unicorn
    });
    request.cpu_backend = Some(if backend == "dynarmic" {
        RunCpuBackend::Dynarmic
    } else {
        RunCpuBackend::Unicorn
    });
    let mut opened = open_unbooted(&library, request).map_err(|e| e.to_string())?;
    let ids: BTreeSet<_> = opened.session().nodes.values().copied().collect();
    let wifi_host = if join_wifi {
        let mut ports = ids.iter().copied().filter(|&id| {
            opened
                .session()
                .board
                .inspect_device::<WifiHost, _>(id, |_| Ok(()))
                .is_ok()
        });
        let port = ports.next().ok_or("missing Wi-Fi host")?;
        if ports.next().is_some() {
            return Err("ambiguous Wi-Fi host".into());
        }
        Some(port)
    } else {
        None
    };
    let matches: Vec<_> = ids
        .into_iter()
        .filter(|&id| {
            opened
                .session()
                .board
                .inspect_device::<Pl011, _>(id, |p| Ok(p.base()))
                .is_ok_and(|base| base == UART_BASE)
        })
        .collect();
    let [uart] = matches.as_slice() else {
        return Err("expected one declared PL011 at 0xff921000".into());
    };
    let uart = *uart;
    opened
        .session_mut()
        .board
        .edit_device::<Pl011, _>(uart, |p| {
            p.attach_bluetooth(BluetoothConfig {
                address: [1, 2, 3, 4, 5, 6],
                model: BluetoothModel::Broadcom,
            })
        })?;
    opened.release_holds().map_err(|e| e.to_string())?;
    let mut handoff = None;
    if let Some(path) = restore_phone {
        handoff = Some(checkpoint::Handoff::load(opened.session_mut(), &path)?);
        let (summary, _) = opened
            .session()
            .board
            .inspect_device::<Pl011, _>(uart, uart_summary)?;
        if summary["bluetooth"]["connected"] != true || summary["bluetooth"]["encrypted"] != true {
            return Err("phone checkpoint requires an encrypted connection".into());
        }
    } else if let Some(path) = restore_board {
        fujimod_emulator_boot::load_snapshot(opened.session_mut(), &path)?;
        if discover_mmio {
            opened.session_mut().board.enable_mmio_discovery()?;
            println!(
                "{}",
                json!({"passive_board_replay":true, "discover_mmio":true,
                "execution_mode":"discovery", "counts_as_boot":false})
            );
        } else {
            println!("{}", json!({"passive_board_replay":true}));
        }
    } else if let Some(path) = restore_setup {
        fujimod_emulator_boot::load_snapshot(opened.session_mut(), &path)?;
        // Before the first HCI byte there is no phone state to reconstruct.
        // Never turn a connected board-only archive into a fresh phone run.
        let idle = opened
            .session()
            .board
            .inspect_device::<Pl011, _>(uart, |port| {
                let (summary, _) = uart_summary(port)?;
                Ok(summary["sent_count"] == 0
                    && summary["rx_bytes"] == 0
                    && summary["bluetooth"]["connected"] == false)
            })?;
        if !idle {
            return Err("--restore-setup requires a board saved before Bluetooth startup".into());
        }
    } else if let Some(path) = restore_startup {
        fujimod_emulator_boot::load_snapshot(opened.session_mut(), &path)?;
        let (summary, _) = opened
            .session()
            .board
            .inspect_device::<Pl011, _>(uart, uart_summary)?;
        if !startup_complete(&summary) || summary["bluetooth"]["connected"] != false {
            return Err("expected a disconnected controller after startup".into());
        }
    }
    if sd_card || require_jpeg {
        // Check after restore too. A startup checkpoint can carry empty slots.
        check_storage(opened.session())?;
    }
    let profile = profile
        .map(std::fs::File::create_new)
        .transpose()
        .map_err(|e| format!("create guest profile: {e}"))?;
    if profile.is_some() {
        opened
            .session()
            .board
            .start_guest_profile_watching(&watch.into_iter().collect::<Vec<_>>())?;
    }
    let mut originals = None;
    let mut verified_capture = false;
    let mut captured = None;
    let mut transfer = None;
    let mut received = 0usize;
    // A resumed run has its own instruction and guest-time budgets. The
    // session keeps any previously scheduled physical inputs.
    let baseline = opened
        .session()
        .board
        .instruction_counts()
        .into_iter()
        .try_fold(0u64, u64::checked_add)
        .ok_or("instruction counter overflow")?;
    let quantum = opened.camera.quantum;
    let rate = opened.camera.ticks_per_second;
    let origin = opened.session().board.now();
    let tick = |ms: u64| {
        let dt = u128::from(ms) * u128::from(rate) / 1000;
        u64::try_from(dt)
            .ok()
            .and_then(|d| origin.checked_add(d))
            .ok_or("input outside clock range")
    };
    for (id, start, end) in presses {
        opened.session_mut().schedule_input(
            tick(start)?,
            Scheduled::Press {
                id: id.clone(),
                stage: None,
            },
        )?;
        opened
            .session_mut()
            .schedule_input(tick(end)?, Scheduled::Release { id })?;
    }
    let until = until_ms.map(tick).transpose()?;
    let mut last_frame = None;
    let mut frames = 0u64;
    let mut failure = None;
    let mut executed = 0u64;
    let mut guest_ms = 0u64;
    let mut next_report = 0u64;
    let mut previous = Value::Null;
    let mut phone = None;
    let mut wifi: Option<WifiPhone> = None;
    let mut next_scan_ms = 0;
    let goal = match expect {
        Some("gatt") => Some(phone::Goal::Discover),
        Some("pairing") => Some(phone::Goal::Pair),
        Some("registration" | "reconnect") => Some(phone::Goal::Register),
        Some("prompts") => Some(phone::Goal::Prompts),
        Some("location") => Some(phone::Goal::Location),
        Some("sync") => Some(phone::Goal::Sync),
        Some("shutter") => Some(phone::Goal::Shutter),
        Some("geotag") => Some(phone::Goal::Geotag),
        Some("wifi") if require_jpeg => Some(phone::Goal::WifiAfterCapture),
        Some("wifi") => Some(phone::Goal::Wifi),
        _ => None,
    };
    // Never serialize the simulated phone bond or include it in diagnostics.
    let mut tag = Vec::new();
    let mut link_key = None;
    let mut identity: Option<sc::Identity> = None;
    let mut resuming = false;
    let mut disconnected = None;
    let mut peripheral: Option<phone::Peer> = None;
    let mut link: Option<advertising::ConnectionEvents> = None;
    let phone_origin = handoff.as_ref().map_or(origin, |saved| saved.origin);
    if let Some(saved) = handoff {
        verified_capture = saved.captured;
        if download && verified_capture {
            // Older checkpoints record the capture boundary, not the name.
            // Only a unique original can be identified after restore.
            captured = Some(new_jpeg(opened.session(), &Photos::new(), false)?);
        }
        link = Some(saved.events);
        phone = Some(saved.resume(
            origin,
            rate,
            goal.ok_or("missing Wi-Fi goal")?,
            save_phone.is_some(),
        )?);
        println!(
            "{}",
            json!({"restored_phone_ms":checkpoint::elapsed(phone_origin, origin, rate)?.as_millis()})
        );
    }
    let mut initiator = advertising::Initiator::default();
    let mut cycle = advertising::Cycle::default();
    let mut reached = false;
    let mut stop = "instruction budget exhausted".to_string();
    while executed < budget {
        let count = SLICE.min(budget - executed);
        let before = opened.session().board.now();
        let frame_limit = disconnected.map(|(at, _)| at + Duration::from_millis(500));
        let expiry = opened
            .session()
            .board
            .inspect_device::<Pl011, _>(uart, |p| p.bluetooth_link_deadline(rate))?;
        let end = window_end(until, phone_origin, rate, frame_limit)?
            .into_iter()
            .chain(initiator.deadline())
            .chain(
                link.as_ref()
                    .filter(|_| disconnected.is_none())
                    .map(|events| events.deadline()),
            )
            .chain(expiry)
            // The phone is outside the board. During TCP, poll it on a
            // millisecond clock so an idle guest cannot jump past its ACKs.
            .chain(
                transfer
                    .is_some()
                    .then(|| before.saturating_add(rate.div_ceil(1000))),
            )
            .min();
        let result = opened
            .session_mut()
            .run_with_limits(count, quantum, None, end);
        if result.is_ok() && expiry.is_some_and(|tick| opened.session().board.now() >= tick) {
            opened
                .session_mut()
                .board
                .device_input::<Pl011, _>(uart, |p, cx| p.bluetooth_poll_link(cx, rate))?;
        }
        let mut drawn = opened.session_mut().board.take_frames();
        frames += drawn.len() as u64;
        if screen.is_some() && !drawn.is_empty() {
            last_frame = drawn.pop();
        }
        let elapsed = opened.session().board.now().saturating_sub(origin);
        guest_ms = (u128::from(elapsed) * 1000 / u128::from(rate)) as u64;
        let counts = opened.session().board.instruction_counts();
        let instructions = counts
            .iter()
            .copied()
            .try_fold(0u64, u64::checked_add)
            .ok_or("instruction counter overflow")?
            .checked_sub(baseline)
            .ok_or("instruction counter moved backwards")?;
        let stalled = instructions <= executed && opened.session().board.now() == before;
        executed = instructions;
        let (summary, advertisement) = opened
            .session()
            .board
            .inspect_device::<Pl011, _>(uart, uart_summary)?;
        if executed >= next_report {
            // Diagnostic sampling only. Never use program state to advance a
            // device, inject an input or decide if the camera passed a check.
            let board = &opened.session().board;
            use fujimod_emulator_cpu::Register;
            let cores: Vec<_> = counts
                .iter()
                .enumerate()
                .map(|(index, count)| {
                    let sample = |reg| {
                        board
                            .read_register(index, reg)
                            .ok()
                            .map(|v| format!("{v:#x}"))
                    };
                    let mut entry = json!({"pc":sample(Register::Pc), "instructions":count});
                    if matches!(
                        board.cpu(index).map(|c| c.model()),
                        Ok(fujimod_emulator_cpu::Model::ArmV8A)
                    ) {
                        entry["lr"] = json!(sample(Register::X(30)));
                        entry["pstate"] = json!(sample(Register::Pstate));
                    }
                    entry
                })
                .collect();
            println!("{}", json!({"guest_ms":guest_ms,"cores":cores}));
        }
        if summary != previous || executed >= next_report {
            next_report = executed.saturating_add(100 * SLICE);
            if transfer.is_some() {
                println!(
                    "{}",
                    json!({"guest_ms":guest_ms,"ptp_received_bytes":received})
                );
            }
            println!(
                "{}",
                json!({"instructions":executed,"guest_ms":guest_ms,"frames":frames,"uart":summary})
            );
            previous = summary;
        }
        if let Some(error) = result.err().or(opened.session().board.failure()?) {
            failure = Some(error);
            stop = "emulation stopped".into();
            break;
        }
        // Sample at an existing slice boundary. Introducing an extra deadline
        // would change the scheduling of the run being measured.
        if save_board.as_ref().is_some_and(|(ms, _)| guest_ms >= *ms)
            && let Some((_, path)) = save_board.take()
        {
            save_snapshot(opened.session(), &path)?;
            println!(
                "{}",
                json!({"saved_board_ms":guest_ms,"instructions":executed})
            );
        }
        // Check only externally observable UART/controller state. The final
        // baud change follows launch and the post-download HCI reset.
        if expect == Some("startup") && startup_complete(&previous) {
            reached = true;
            if let Some(path) = save_startup.as_ref() {
                save_snapshot(opened.session(), path)?;
            }
            stop = "controller startup complete".into();
            break;
        }
        if let (Some(host), Some(station)) = (wifi_host, &mut wifi) {
            if station.associated() || guest_ms >= next_scan_ms {
                let associated = station.associated();
                let installed = station.installed();
                let board = &mut opened.session_mut().board;
                if let Err(error) = board.device_input::<WifiHost, _>(host, |host, cx| {
                    host.endpoint_input(cx, |port| station.poll_network(port, guest_ms))
                }) {
                    failure = Some(error);
                    stop = "simulated Wi-Fi join failed".into();
                    break;
                }
                next_scan_ms = guest_ms + 100;
                if associated != station.associated() || installed != station.installed() {
                    println!(
                        "{}",
                        json!({"guest_ms":guest_ms, "wifi_associated":station.associated(),
                        "phone_keys_installed":station.installed()})
                    );
                }
                if let Some(local) = station.address() {
                    if transfer.is_none() {
                        let hosts = board.device_states("sdh30-sdio")?;
                        let ap = &hosts[0]["protocol_since_restore"]["access_point"];
                        if ap["associated"] != true
                            || ap["pairwise_key_installed"] != true
                            || ap["group_key_installed"] != true
                        {
                            return Err("lease without an active protected association".into());
                        }
                        if !download {
                            reached = true;
                            stop = "phone obtained a DHCP lease over protected Wi-Fi".into();
                            break;
                        }
                        println!("{}", json!({"guest_ms":guest_ms,"protected_lease":true}));
                        let (stream, driver) = stream::pipe();
                        transfer = Some((Box::pin(import::download(stream, local)), driver));
                    }
                    let (future, driver) = transfer.as_mut().ok_or("missing PTP session")?;
                    let incoming = station.exchange(&driver.outgoing())?;
                    received += incoming.len();
                    driver.incoming(&incoming)?;
                    if let Some(result) = futures_lite::future::block_on(
                        futures_lite::future::poll_once(future.as_mut()),
                    ) {
                        match result {
                            Ok(bytes) if captured.as_ref() == Some(&bytes) => {
                                reached = true;
                                stop = "downloaded original matches captured JPEG".into();
                                println!(
                                    "{}",
                                    json!({"guest_ms":guest_ms,"matching_jpeg_bytes":bytes.len()})
                                );
                            }
                            Ok(_) => {
                                failure = Some("download differs from the captured JPEG".into());
                                stop = "JPEG comparison failed".into();
                            }
                            Err(error) => {
                                failure = Some(error);
                                stop = "SDK photo import failed".into();
                            }
                        }
                        break;
                    }
                }
            }
        } else if expect == Some("advertising-cycle") {
            if let Some(event) = cycle.sample(advertisement) {
                println!("{}", json!({"guest_ms":guest_ms,"advertising_event":event}));
                if event == advertising::Event::Restored {
                    reached = true;
                    stop = "original advertisement restored".into();
                    break;
                }
            }
        } else if let Some(goal) = goal {
            let now = checkpoint::elapsed(phone_origin, opened.session().board.now(), rate)?;
            let board = &mut opened.session_mut().board;
            let discovery = if link.is_some() || advertisement.is_none() {
                initiator = advertising::Initiator::default();
                None
            } else {
                board.device_input::<Pl011, _>(uart, |p, cx| {
                    initiator.poll(p, cx, rate, phone::ADDRESS)
                })?
            };
            if let Some(advertising::Discovery::Scanned(adv)) = discovery {
                let camera = Advertisement::parse_legacy(&adv.data, &adv.scan_response)
                    .map_err(|e| e.to_string())?
                    .ok_or("SDK did not recognize the advertisement")?;
                println!("{}", json!({"advertisement":format!("{:?}",camera.kind)}));
                if resuming {
                    let peer = peripheral.as_ref().ok_or("missing previous peripheral")?;
                    let resolved = identity
                        .as_ref()
                        .is_some_and(|id| id.matches(adv.address, adv.address_type));
                    let unchanged = peer.address == adv.address && peer.kind == adv.address_type;
                    println!(
                        "{}",
                        json!({
                            "same_address": unchanged,
                            "resolved_identity": resolved,
                            "same_tag": camera.matches_saved_identity(&tag),
                        })
                    );
                    if camera.kind != fujimod_fuji_bluetooth::AdvertKind::Reconnect
                        || !camera.matches_saved_identity(&tag)
                        || !(resolved || unchanged)
                    {
                        failure =
                            Some("no matching reconnect advertisement after disconnect".into());
                        stop = "unmatched advertisement".into();
                        break;
                    }
                } else if goal != phone::Goal::Discover {
                    if camera.kind != fujimod_fuji_bluetooth::AdvertKind::SecurePairing {
                        return Err("expected secure pairing advertisement".into());
                    }
                    if expect == Some("reconnect") {
                        if camera.tag.is_empty() {
                            return Err("empty secure camera tag".into());
                        }
                        tag = camera.tag;
                    }
                    peripheral = Some(phone::Peer {
                        address: adv.address,
                        kind: adv.address_type,
                        numeric,
                    });
                }
            } else if let Some(advertising::Discovery::Connected) = discovery {
                // The connection complete event declares a 24 x 1.25 ms
                // interval. The first ATT request arrives on the next event.
                let first = window_end(None, origin, rate, Some(now + Duration::from_millis(30)))?
                    .ok_or("missing first phone event")?;
                link = Some(advertising::ConnectionEvents::new(first));
            } else if link.is_some() && previous["bluetooth"]["connected"] != true {
                // Preserve the next display frame when the camera drops the link.
                let (at, count) = *disconnected.get_or_insert((now, frames));
                if screen.is_none() || frames > count || now >= at + Duration::from_millis(500) {
                    failure = Some("camera disconnected during the SDK session".into());
                    stop = "disconnected".into();
                    break;
                }
            }
            let received = if disconnected.is_none()
                && let Some(events) = &mut link
                && board.now() >= events.deadline()
            {
                board.device_input::<Pl011, _>(uart, |p, cx| events.poll(p, cx, rate))?
            } else {
                false
            };
            if received && phone.is_none() {
                phone = Some(if resuming {
                    phone::Phone::resume(now, goal, link_key.take().ok_or("missing link key")?)
                } else {
                    let first = if expect == Some("reconnect") {
                        phone::Goal::Prompts
                    } else {
                        goal
                    };
                    let mut central = phone::Phone::new(now, first, peripheral);
                    if save_phone.is_some() {
                        central.record(now);
                    }
                    central
                });
            }
            // Deliver responses to the central on connection events. A new
            // request can share an event with the previous response, but the
            // host cannot complete another round trip within the same event.
            if received && let Some(central) = &mut phone {
                loop {
                    let board = &mut opened.session_mut().board;
                    match central.step(now, previous["bluetooth"]["encrypted"] == true, || {
                        let frame =
                            board.edit_device::<Pl011, _>(uart, |p| Ok(p.take_bluetooth_acl()))?;
                        if let Some([_, _, 4, 0, op @ (0x1b | 0x1d), lo, hi, value @ ..]) =
                            frame.as_deref()
                        {
                            println!(
                                "{}",
                                json!({
                                    "guest_ms": guest_ms,
                                    "event_opcode": op,
                                    "handle": u16::from_le_bytes([*lo, *hi]),
                                    "bytes": value.len()
                                })
                            );
                        }
                        Ok(frame)
                    }) {
                        Ok(phone::Step::BeforeShutter) => {
                            if require_jpeg {
                                if originals.is_some() || verified_capture {
                                    return Err(
                                        "multiple shutter pulses during one JPEG check".into()
                                    );
                                }
                                check_storage(opened.session())?;
                                originals = Some(dcim_jpegs(opened.session())?);
                            }
                        }
                        Ok(phone::Step::BeforeImport) => {
                            let before = originals
                                .take()
                                .ok_or("missing pre-shutter SD card baseline")?;
                            match check_storage(opened.session())
                                .and_then(|()| new_jpeg(opened.session(), &before, false))
                            {
                                Ok(bytes) => {
                                    verified_capture = true;
                                    println!(
                                        "{}",
                                        json!({"new_jpeg_bytes":bytes.len(),"guest_ms":guest_ms})
                                    );
                                    if download {
                                        captured = Some(bytes);
                                    }
                                }
                                Err(error) => {
                                    failure = Some(error);
                                    stop = "capture check failed before Wi-Fi wake".into();
                                    break;
                                }
                            }
                        }
                        Ok(phone::Step::Send(frame)) => {
                            if let [_, _, 4, 0, op @ (0x0a | 0x12), lo, hi, ..] = frame.as_slice() {
                                println!(
                                    "{}",
                                    json!({"guest_ms":guest_ms,"att_opcode":op,"handle":u16::from_le_bytes([*lo,*hi])})
                                );
                            }
                            board.device_input::<Pl011, _>(uart, |p, cx| {
                                p.bluetooth_input(cx, Central::Acl(frame))
                            })?;
                        }
                        Ok(phone::Step::Encrypt(key)) => {
                            if expect == Some("reconnect") && !resuming {
                                link_key = Some(key);
                            }
                            board.device_input::<Pl011, _>(uart, |p, cx| {
                                p.bluetooth_input(
                                    cx,
                                    Central::StartEncryption {
                                        key,
                                        diversifier: 0,
                                        random: [0; 8],
                                    },
                                )
                            })?
                        }
                        Ok(phone::Step::Compare(number)) => {
                            // The selected virtual phone confirms its side. The camera
                            // still requires a separate, scheduled physical OK press.
                            println!(
                                "{}",
                                json!({"guest_ms":guest_ms,"phone_comparison":format!("{number:06}")})
                            );
                            central.confirm()?;
                        }
                        Ok(phone::Step::Credentials(credentials)) => {
                            if join_wifi {
                                use ring::rand::{SecureRandom, SystemRandom};
                                let WifiAuthentication::Passphrase(passphrase) =
                                    credentials.authentication
                                else {
                                    return Err("expected protected Wi-Fi credentials".into());
                                };
                                let mut nonce = [0; 32];
                                SystemRandom::new()
                                    .fill(&mut nonce)
                                    .map_err(|_| "station nonce unavailable")?;
                                let mut station = WifiPhone::new(
                                    &credentials.ssid,
                                    &passphrase,
                                    [0x02, 7, 8, 9, 10, 11],
                                    nonce,
                                )?;
                                if download {
                                    station.connect_after_lease(fujimod_fuji_wireless::PTP_PORT)?;
                                }
                                wifi = Some(station);
                            }
                        }
                        Ok(phone::Step::Wait) => break,
                        Ok(phone::Step::Finished) => {
                            reached = true;
                            stop = match goal {
                                phone::Goal::Register if resuming => "SDK registered again on the bonded link",
                                phone::Goal::Register => "SDK registered with the camera",
                                phone::Goal::Shutter | phone::Goal::Geotag => "camera acknowledged focus, shutter and release commands",
                                phone::Goal::WifiAfterCapture if !verified_capture => return Err("missing pre-import JPEG check".into()),
                                phone::Goal::Wifi | phone::Goal::WifiAfterCapture => "camera reported Wi-Fi ready and supplied credentials",
                                phone::Goal::Prompts => "camera requested clock and location updates",
                                phone::Goal::Sync => "camera acknowledged clock and location writes with sync enabled",
                                phone::Goal::Location => {
                                    "camera acknowledged the SDK location write and reported sync enabled"
                                }
                                phone::Goal::Pair => "SMP pairing and key distribution complete",
                                phone::Goal::Discover => {
                                    "SDK discovered Fujifilm identity characteristic"
                                }
                            }
                            .into();
                            break;
                        }
                        Err(e) => {
                            failure = Some(e);
                            stop = match goal {
                                phone::Goal::Register => "registration failed",
                                phone::Goal::Location => "location session failed",
                                phone::Goal::Prompts => "sync prompts failed",
                                phone::Goal::Sync => "clock and location sync failed",
                                phone::Goal::Shutter => "remote shutter session failed",
                                phone::Goal::Geotag => "GPS sync or remote shutter session failed",
                                phone::Goal::Wifi | phone::Goal::WifiAfterCapture => {
                                    "Wi-Fi wake failed"
                                }
                                phone::Goal::Pair => "pairing failed",
                                phone::Goal::Discover => "GATT discovery failed",
                            }
                            .into();
                            break;
                        }
                    }
                }
                // Save only after an existing connection event. The worker
                // is blocked on a receive and no SMP operation is pending.
                if !reached
                    && failure.is_none()
                    && previous["bluetooth"]["encrypted"] == true
                    && (!require_jpeg || verified_capture)
                    && save_phone.as_ref().is_some_and(|(at, _)| guest_ms >= *at)
                    && let Some(pending) = central.take_pending()
                    && let Some((_, path)) = save_phone.take()
                {
                    checkpoint::Handoff {
                        origin: phone_origin,
                        events: link.ok_or("missing phone event clock")?,
                        pending,
                        captured: verified_capture,
                    }
                    .save(opened.session(), &path, rate)?;
                    println!(
                        "{}",
                        json!({"saved_phone_ms":guest_ms, "instructions":executed})
                    );
                }
                if reached && join_wifi {
                    if wifi.is_none() {
                        return Err("Wi-Fi wake ended without credentials".into());
                    }
                    println!(
                        "{}",
                        json!({"guest_ms":guest_ms,"wifi_credentials_received":true})
                    );
                    reached = false;
                    link = None;
                    phone = None;
                    stop = "waiting for protected Wi-Fi join".into();
                } else if reached && expect == Some("reconnect") && !resuming {
                    if link_key.is_none() || previous["bluetooth"]["encrypted"] != true {
                        return Err("first registration did not secure the link".into());
                    }
                    identity = central.take_identity();
                    opened
                        .session_mut()
                        .board
                        .device_input::<Pl011, _>(uart, |p, cx| {
                            p.bluetooth_input(cx, Central::Disconnect)
                        })?;
                    println!(
                        "{}",
                        json!({"guest_ms":guest_ms,"registered_disconnect":true})
                    );
                    reached = false;
                    resuming = true;
                    phone = None;
                    link = None;
                    initiator = advertising::Initiator::default();
                    stop = "waiting for a bonded reconnect".into();
                } else if reached || failure.is_some() {
                    break;
                }
            }
        } else if !passive && previous["advertising"] == true {
            reached = expect == Some("advertising");
            stop = "controller advertising".into();
            break;
        }
        if until.is_some_and(|t| opened.session().board.now() >= t) {
            stop = "guest time limit".into();
            break;
        }
        if stalled {
            failure = Some("no instruction or clock progress".into());
            stop = "quiescent".into();
            break;
        }
    }
    if discover_mmio {
        let status = opened.session().board.status_observation()?;
        println!(
            "{}",
            json!({"discover_mmio":true,
            "execution_mode":status["execution_mode"], "counts_as_boot":status["counts_as_boot"],
            "continue_refusals":status["bus"]["continue_refusals"],
            "frontier":status["bus"]["frontier"]})
        );
    }
    if screen.is_some() && last_frame.is_none() && failure.is_none() {
        failure = Some("no display frame available to save".into());
    }
    if let (Some(path), Some(frame)) = (screen, last_frame) {
        let file = std::fs::File::create_new(path).map_err(|e| format!("screen: {e}"))?;
        let mut encoder =
            png::Encoder::new(std::io::BufWriter::new(file), frame.width, frame.height);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer
            .write_image_data(&frame.rgba)
            .map_err(|e| e.to_string())?;
        writer.finish().map_err(|e| e.to_string())?;
    }
    if transfer.is_some() {
        println!("{}", json!({"ptp_received_bytes":received}));
    }
    if reached && require_jpeg && expect != Some("wifi") {
        let before = originals.ok_or("missing pre-shutter SD card baseline")?;
        match check_storage(opened.session())
            .and_then(|()| new_jpeg(opened.session(), &before, geotag))
        {
            Ok(bytes) => {
                println!(
                    "{}",
                    json!({"new_jpeg_bytes":bytes.len(),"gps_verified":geotag})
                );
                stop = "camera acknowledged the shutter sequence and wrote one new JPEG".into();
            }
            Err(e) => {
                failure = Some(e);
                stop = "shutter acknowledged but SD card capture check failed".into();
            }
        }
    }
    // UART1 has four sources in the X-E5 interrupt table.
    let gic = opened.session().board.gic_state()?;
    if passive || expect == Some("wifi") {
        // X-E5 1.12 device tree. SPI numbers are relative to INTID 32.
        let lines = [0xf4usize, 0x7f].map(|spi| {
            let id = 32 + spi;
            json!({"line":id,"state":gic["shared"][id],"route":gic["routes"][id]})
        });
        let mut timers = Vec::new();
        if let Some(interfaces) = gic["interfaces"].as_array() {
            for (index, interface) in interfaces.iter().enumerate() {
                let private = &gic["private"][index];
                // Retained EL1 exception state can outlive the faulting
                // instruction. Capture it alongside the stopped call stack.
                let mut el1 = json!({});
                for name in ["MPIDR_EL1", "ESR_EL1", "FAR_EL1", "ELR_EL1", "SPSR_EL1"] {
                    let register = fujimod_emulator_cpu::arm64::system_register(name)?;
                    if let Ok(value) = opened
                        .session()
                        .board
                        .read_register(index, fujimod_emulator_cpu::Register::Arm64System(register))
                    {
                        el1[name] = json!(format!("{value:#x}"));
                    }
                }
                // A stopped kernel can be waiting for a lock in an interrupt.
                // Retain the argument and scratch registers for offline comparison.
                let mut args = json!({});
                if el1.get("MPIDR_EL1").is_some() {
                    for n in 0..4 {
                        if let Ok(value) = opened
                            .session()
                            .board
                            .read_register(index, fujimod_emulator_cpu::Register::X(n))
                        {
                            args[format!("x{n}")] = json!(format!("{value:#x}"));
                        }
                    }
                }
                let returns: Vec<_> = opened
                    .session()
                    .board
                    .saved_return_addresses(index)?
                    .iter()
                    .map(|pc| format!("{pc:#x}"))
                    .collect();
                timers.push(json!({
                    "interface":interface, "physical":private[30], "virtual":private[27],
                    "sgi14":private[14], "sgi15":private[15],
                    "saved_returns":returns, "el1":el1, "args":args
                }));
            }
        }
        let hosts = opened.session().board.device_states("sdh30-sdio")?;
        println!(
            "{}",
            json!({"wifi_interrupts":lines, "timers":timers, "sdh30":hosts,
                "gic_security_states":gic["security_states"], "gic_distributor":gic["distributor"]})
        );
    }
    let interrupts: Vec<_> = (297..=300usize)
        .map(|line| json!({"line": line, "state": gic["shared"][line], "route": gic["routes"][line]}))
        .collect();
    println!(
        "{}",
        json!({
            "uart_interrupts": interrupts,
            "stop":stop, "guest_ms":guest_ms, "instruction_budget":budget, "instructions":executed,
            "backend":backend,"uart":previous,"frames":frames
        })
    );
    if let Some(file) = profile {
        use std::io::{BufWriter, Write};
        let mut writer = BufWriter::new(file);
        let counts = opened.session().board.guest_profile();
        if let Err(error) = serde_json::to_writer(&mut writer, &counts)
            .map_err(std::io::Error::other)
            .and_then(|()| writer.flush())
        {
            failure = Some(match failure {
                Some(original) => format!("{original}\nguest profile: {error}"),
                None => format!("guest profile: {error}"),
            });
        }
    }
    for dump in dumps {
        if let Err(error) = dump.save(opened.session()) {
            // Inspection must never hide why the guest stopped.
            failure = Some(match failure {
                Some(original) => format!("{original}\nRAM inspection: {error}"),
                None => format!("RAM inspection: {error}"),
            });
        }
    }
    if let Some(goal) = expect
        && !reached
        && failure.is_none()
    {
        return Err(format!("did not reach {goal}: {stop}"));
    }
    if failure.is_none() && save_phone.is_some() {
        return Err("run ended before a secure phone receive could be saved".into());
    }
    if failure.is_none() && save_board.is_some() {
        return Err("run ended before the requested board checkpoint".into());
    }
    match failure {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

// Only the emulated board is exported. Guest RAM can contain link secrets.
fn save_snapshot(
    session: &fujimod_emulator_session::Session,
    path: &std::path::Path,
) -> Result<(), String> {
    write_private(path, &session.checkpoint(None)?.export()?)
}

fn write_private(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .map_err(|e| format!("board checkpoint: {e}"))
}

fn check_storage(session: &fujimod_emulator_session::Session) -> Result<(), String> {
    let mut writable = false;
    for slot in session.contacts.keys() {
        let state = session.card_state(slot)?;
        println!(
            "{}",
            json!({"sd_slot": slot, "present": state.present,
            "protected": state.protected, "revision": state.revision, "busy": state.busy})
        );
        writable |= state.present && !state.protected;
    }
    if !writable {
        return Err(
            "no writable SD card, start with --sd-card and recreate the startup checkpoint".into(),
        );
    }
    Ok(())
}

// Observe only the FAT directory and the bytes published to the SD card.
// Do not log filenames or accept a file that was present before the run.
type Photos = BTreeSet<(String, String)>;
fn dcim_jpegs(session: &fujimod_emulator_session::Session) -> Result<Photos, String> {
    let mut photos = Photos::new();
    for slot in session.contacts.keys() {
        let state = session.card_state(slot)?;
        if !state.present {
            continue;
        }
        let tree = session.card_tree(slot, state.revision)?;
        for root in tree.entries {
            if root.name.eq_ignore_ascii_case("DCIM") {
                for folder in root.children {
                    for file in folder.children {
                        if file.name.to_ascii_lowercase().ends_with(".jpg") {
                            photos.insert((slot.clone(), file.path));
                        }
                    }
                }
            }
        }
    }
    Ok(photos)
}
fn new_jpeg(
    session: &fujimod_emulator_session::Session,
    before: &Photos,
    geotag: bool,
) -> Result<Vec<u8>, String> {
    let after = dcim_jpegs(session)?;
    let mut new = after.difference(before);
    let (slot, path) = new.next().ok_or("no new JPEG in DCIM")?;
    if new.next().is_some() {
        return Err("more than one new JPEG after a single shutter pulse".into());
    }
    let revision = session.card_state(slot)?.revision;
    let bytes = session.card_read(slot, path, revision, 96 * 1024 * 1024)?;
    if !bytes.starts_with(&[0xff, 0xd8, 0xff])
        || !bytes.ends_with(&[0xff, 0xd9])
        || bytes.len() <= 5
    {
        return Err("new file lacks complete JPEG framing".into());
    }
    if geotag {
        verify_geotag(&bytes)?;
    }
    Ok(bytes)
}

fn verify_geotag(bytes: &[u8]) -> Result<(), String> {
    let location = fujimod_photo_metadata::read(bytes)
        .and_then(|metadata| metadata.location())
        .map_err(|e| format!("reading JPEG GPS metadata: {e}"))?
        .ok_or("new JPEG contains no GPS coordinates")?;
    // Allow EXIF degrees/minutes/seconds rounding up to 0.00001 degrees.
    for (degrees, expected) in [
        (location.latitude, phone::FIX.latitude_e7),
        (location.longitude, phone::FIX.longitude_e7),
    ] {
        if (degrees - f64::from(expected) / 1e7).abs() > 1e-5 {
            return Err("JPEG GPS coordinates differ from the simulated fix".into());
        }
    }
    Ok(())
}

#[test]
fn geotag_requires_both_signed_coordinates_from_the_sent_fix() {
    use fujimod_photo_metadata::{Location, write_jpeg_gps};
    let jpeg = b"\xff\xd8\xff\xd9";
    let mut location = Location {
        latitude: 12.345679,
        longitude: -23.456789,
        altitude_meters: None,
    };
    assert!(verify_geotag(jpeg).is_err());
    assert!(verify_geotag(&write_jpeg_gps(jpeg, location).unwrap()).is_ok());
    location.longitude *= -1.0;
    assert!(verify_geotag(&write_jpeg_gps(jpeg, location).unwrap()).is_err());
    location.longitude *= -1.0;
    location.latitude += 0.001;
    assert!(verify_geotag(&write_jpeg_gps(jpeg, location).unwrap()).is_err());
}

fn uart_summary(
    p: &Pl011,
) -> Result<(Value, Option<fujimod_emulator_ip_arm::pl011::Advertisement>), String> {
    let diagnostic = p.save();
    let advertisement = p.bluetooth_advertisement();
    Ok((
        json!({
            "sent_count": p.sent_count(),
            "first_command": match p.sent() {
                [1,lo,hi,..]=>Some(format!("{:#06x}",u16::from_le_bytes([*lo,*hi]))),
                _=>None,
            },
            "rx_bytes": diagnostic["rx"]["bytes"].as_u64().unwrap_or(0),
            "interrupt_mask": diagnostic["imsc"],
            "raw_interrupts": diagnostic["ris"],
            "fifo_levels": diagnostic["ifls"],
            "control": diagnostic["cr"],
            "bluetooth": diagnostic.get("bluetooth"),
            "advertising": advertisement.is_some()
        }),
        advertisement,
    ))
}

fn startup_complete(uart: &Value) -> bool {
    let chip = &uart["bluetooth"]["broadcom"];
    uart["first_command"] == "0x0c03"
        && chip["writes"] == 285
        && chip["bytes"] == 54_539
        && chip["launched"] == true
        && chip["baud"] == 1_500_000
        && uart["rx_bytes"] == 0
}

fn main() {
    if let Err(error) = run(std::env::args_os().skip(1)) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // This test runs the same stock setup, pairing and gallery transfer as
    // the CLI in one session. No previously saved state or host sockets.
    #[test]
    #[ignore = "requires the X-E5 1.12 update and a long release-mode firmware run"]
    fn xe5_protected_original_from_setup() {
        let update =
            std::env::var_os("FUJIMOD_XE5_DAT").expect("set FUJIMOD_XE5_DAT to FWUP0036.DAT");
        let options = "
            16000000000 --setup-start --as-installed --sd-card
            --numeric-comparison --expect wifi --download-jpeg --until-ms 65000
            --press disp_back_button 3250 150 --press disp_back_button 4100 150
            --press disp_back_button 4900 150 --press menu_ok_button 5905 150
            --press disp_back_button 8405 150 --press bluetooth_button 11355 1650
            --press menu_ok_button 13505 150 --press menu_ok_button 16383 150";
        run(std::iter::once(update).chain(options.split_whitespace().map(Into::into))).unwrap();
    }

    #[test]
    fn as_installed_leaves_flash_unseeded_for_both_start_paths() {
        let library = Library::without_directory().unwrap();
        for setup in [false, true] {
            let preset = |as_installed| {
                let request = camera_request("unused.dat".into(), setup, as_installed);
                assert!(request.settings.is_empty());
                fujimod_emulator_camera::plan(&library, &request)
                    .unwrap()
                    .resolved
                    .configuration
                    .preset
                    .unwrap()
            };
            let mut configured = preset(false);
            let settings = configured.settings.take().unwrap();
            assert_eq!(settings.requested["setup"], "done");
            assert_eq!(settings.requested["language"], "en");
            assert_eq!(preset(true), configured);
        }
    }

    #[test]
    fn protected_join_requires_sdk_wifi_handoff() {
        for goal in ["startup", "registration", "shutter"] {
            let error = run(["unused.dat", "100", "--join-wifi", "--expect", goal]
                .into_iter()
                .map(Into::into))
            .unwrap_err();
            assert!(error.contains("--join-wifi requires --expect wifi"));
        }
    }

    #[test]
    fn mmio_discovery_requires_a_bounded_passive_replay() {
        let reject = |options: &str| {
            run(["unused.dat", "100", "--discover-mmio"]
                .into_iter()
                .chain(options.split_whitespace())
                .map(std::ffi::OsString::from))
            .unwrap_err()
        };
        for flags in ["--until-ms 1", "--restore-board snapshot"] {
            assert!(reject(flags).contains("--discover-mmio requires"));
        }
        for flags in [
            "--expect startup",
            "--expect wifi",
            "--press ok 1 2",
            "--restore-startup file",
        ] {
            assert!(
                reject(&format!("--restore-board snapshot --until-ms 5 {flags}"))
                    .contains("is passive")
            );
        }
        assert!(
            reject("--restore-board snapshot --until-ms 5 --save-startup file")
                .contains("--save-startup requires")
        );
        assert!(
            reject("--restore-board snapshot --until-ms 5 --save-board-at-ms 1 file")
                .starts_with("usage:")
        );
    }

    #[test]
    fn setup_replay_has_one_source_and_uses_strict_execution() {
        let reject = |options: &str| {
            run(["unused.dat", "100", "--restore-setup", "state"]
                .into_iter()
                .chain(options.split_whitespace())
                .map(Into::into))
            .unwrap_err()
        };
        for other in [
            "--restore-board file",
            "--restore-startup file",
            "--restore-phone file",
        ] {
            assert!(reject(other).contains("another restore"));
        }
        assert!(reject("--discover-mmio --until-ms 1").contains("--discover-mmio requires"));
        assert!(
            reject("--save-board-at-ms 100 file --until-ms 100").contains("before the run limit")
        );
    }

    #[test]
    fn phone_restore_requires_its_existing_secure_session() {
        let reject = |options: &str| {
            run(["unused.dat", "100", "--restore-phone", "state"]
                .into_iter()
                .chain(options.split_whitespace())
                .map(Into::into))
            .unwrap_err()
        };
        for flags in [
            "",
            "--expect pairing",
            "--expect wifi --press menu_ok_button 5 1",
            "--expect wifi --numeric-comparison",
            "--expect wifi --restore-startup state",
            "--expect wifi --restore-board state",
        ] {
            assert!(reject(flags).contains("--restore-phone requires"));
        }
        assert!(
            reject("--expect wifi --save-phone-at-ms 10 state2 --until-ms 10")
                .contains("--save-phone-at-ms requires")
        );
    }

    #[test]
    fn idle_camera_respects_connection_events_and_the_run_limit() {
        let event = Some(Duration::from_millis(30));
        let end = |until, event| window_end(until, 500, 32_768, event).unwrap();
        assert_eq!(end(None, event), Some(1484));
        assert_eq!(end(Some(90_000), event), Some(1484));
        assert_eq!(end(Some(750), event), Some(750));
        assert_eq!(end(Some(90_000), None), Some(90_000));
        assert_eq!(end(None, None), None);
        assert!(window_end(None, u64::MAX, 1000, event).is_err());
        assert!(window_end(None, 0, u64::MAX, Some(Duration::MAX)).is_err());
    }
}
