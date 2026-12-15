//! Run the public X-E5 loader path with an explicitly modeled Bluetooth controller.
//! Usage: bluetooth FWUP0036.DAT INSTRUCTIONS [--dynarmic|--hypervisor] [--press CONTROL AT_MS HOLD_MS]... [--screen FILE.png] [--until-ms MS] [--expect startup|advertising|advertising-cycle|gatt]
//! Dynarmic requires a build with that backend enabled. Hypervisor requires
//! supported macOS hardware and an executable with the required entitlement.
//! Interactive execution stops at block boundaries and can exceed a slice.
#[path = "bluetooth/advertising.rs"]
mod advertising;
#[path = "bluetooth/phone.rs"]
mod phone;
use fujimod_emulator_camera::{
    ExecutionPolicy, FirmwareChoice, FirmwareInput, Library, Request, RunCpuBackend, RunEngine,
    open_unbooted,
};
use fujimod_emulator_devices::Device;
use fujimod_emulator_ip_arm::pl011::{BluetoothConfig, BluetoothModel, Central, Pl011};
use fujimod_emulator_session::contact_driver::Scheduled;
use fujimod_fuji_bluetooth::Advertisement;
use serde_json::{Value, json};
use std::time::Duration;
use std::{collections::BTreeSet, path::PathBuf};

const UART_BASE: u64 = 0xff921000;
const SLICE: u64 = 1_000_000;

fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let usage = "usage: bluetooth FWUP0036.DAT INSTRUCTIONS [--dynarmic|--hypervisor] [--press CONTROL AT_MS HOLD_MS]... [--screen FILE.png] [--until-ms MS] [--expect startup|advertising|advertising-cycle|gatt]";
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
    let mut presses = Vec::new();
    let mut screen = None;
    let mut until_ms = None;
    let mut expect = None;
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--dynarmic") if backend == "unicorn" => backend = "dynarmic",
            Some("--hypervisor") if backend == "unicorn" => backend = "hypervisor",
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
    let library = Library::without_directory().map_err(|e| e.to_string())?;
    let mut request = Request::new("xe5", FirmwareChoice::Named("xe5-112".into()));
    request.files = FirmwareInput::Files {
        update,
        boot_rom: None,
    };
    request.run_to_rec = false;
    request.settings.insert("setup".into(), "done".into());
    request.settings.insert("language".into(), "en".into());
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
    let mut cycle = advertising::Cycle::default();
    let mut reached = false;
    let mut stop = "instruction budget exhausted".to_string();
    while executed < budget {
        let count = SLICE.min(budget - executed);
        let before = opened.session().board.now();
        let result = opened
            .session_mut()
            .run_with_limits(count, quantum, None, until);
        let mut drawn = opened.session_mut().board.take_frames();
        frames += drawn.len() as u64;
        if screen.is_some() && !drawn.is_empty() {
            last_frame = drawn.pop();
        }
        let elapsed = opened.session().board.now().saturating_sub(origin);
        guest_ms = (u128::from(elapsed) * 1000 / u128::from(rate)) as u64;
        let instructions = opened
            .session()
            .board
            .instruction_counts()
            .into_iter()
            .try_fold(0u64, u64::checked_add)
            .ok_or("instruction counter overflow")?;
        let stalled = instructions <= executed && opened.session().board.now() == before;
        executed = instructions;
        let (summary, advertisement) = opened.session().board.inspect_device::<Pl011, _>(
            uart,
            |p| {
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
            },
        )?;
        if summary != previous || executed >= next_report {
            next_report = executed.saturating_add(100 * SLICE);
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
        // Check only externally observable UART/controller state. The final
        // baud change follows launch and the post-download HCI reset.
        if expect == Some("startup") && startup_complete(&previous) {
            reached = true;
            stop = "controller startup complete".into();
            break;
        }
        if expect == Some("advertising-cycle") {
            if let Some(event) = cycle.sample(advertisement) {
                println!("{}", json!({"guest_ms":guest_ms,"advertising_event":event}));
                if event == advertising::Event::Restored {
                    reached = true;
                    stop = "original advertisement restored".into();
                    break;
                }
            }
        } else if expect == Some("gatt") {
            let now = Duration::from_millis(guest_ms);
            let board = &mut opened.session_mut().board;
            if phone.is_none()
                && let Some(adv) = advertisement
            {
                let camera = Advertisement::parse_legacy(&adv.data, &adv.scan_response)
                    .map_err(|e| e.to_string())?
                    .ok_or("SDK did not recognize the advertisement")?;
                println!("{}", json!({"advertisement":format!("{:?}",camera.kind)}));
                board.device_input::<Pl011, _>(uart, |p, cx| {
                    p.bluetooth_input(
                        cx,
                        Central::Connect {
                            address: [7, 8, 9, 10, 11, 12],
                        },
                    )
                })?;
                phone = Some(phone::Phone::new(now));
            } else if phone.is_some() && previous["bluetooth"]["connected"] != true {
                failure = Some("camera disconnected during discovery".into());
                stop = "disconnected".into();
                break;
            }
            if let Some(phone) = &mut phone {
                loop {
                    match phone.step(now, || {
                        board.edit_device::<Pl011, _>(uart, |p| Ok(p.take_bluetooth_acl()))
                    }) {
                        Ok(phone::Step::Send(frame)) => board
                            .device_input::<Pl011, _>(uart, |p, cx| {
                                p.bluetooth_input(cx, Central::Acl(frame))
                            })?,
                        Ok(phone::Step::Wait) => break,
                        Ok(phone::Step::Discovered) => {
                            reached = true;
                            stop = "SDK discovered Fujifilm identity characteristic".into();
                            break;
                        }
                        Err(e) => {
                            failure = Some(e);
                            stop = "GATT discovery failed".into();
                            break;
                        }
                    }
                }
                if reached || failure.is_some() {
                    break;
                }
            }
        } else if previous["advertising"] == true {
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
    // UART1 has four sources in the X-E5 interrupt table.
    let gic = opened.session().board.gic_state()?;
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
    if let Some(goal) = expect
        && !reached
        && failure.is_none()
    {
        return Err(format!("did not reach {goal}: {stop}"));
    }
    match failure {
        Some(error) => Err(error),
        None => Ok(()),
    }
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
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
