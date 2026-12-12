//! Run the public X-E5 loader path with an explicitly modeled Bluetooth controller.
//! Usage: bluetooth FWUP0036.DAT INSTRUCTIONS [--dynarmic|--hypervisor]
//! Dynarmic requires a build with that backend enabled. Hypervisor requires
//! supported macOS hardware and an executable with the required entitlement.
//! Interactive execution stops at block boundaries and can exceed a slice.
use fujimod_emulator_camera::{
    ExecutionPolicy, FirmwareChoice, FirmwareInput, Library, Request, RunCpuBackend, RunEngine,
    open_unbooted,
};
use fujimod_emulator_devices::Device;
use fujimod_emulator_ip_arm::pl011::{BluetoothConfig, BluetoothModel, Pl011};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::PathBuf};

const UART_BASE: u64 = 0xff921000;
const SLICE: u64 = 1_000_000;

fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let usage = "usage: bluetooth FWUP0036.DAT INSTRUCTIONS [--dynarmic|--hypervisor]";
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
    let backend = match args.next() {
        None => "unicorn",
        Some(flag) if flag == "--dynarmic" => "dynarmic",
        Some(flag) if flag == "--hypervisor" => "hypervisor",
        Some(_) => return Err(usage.into()),
    };
    if args.next().is_some() {
        return Err(usage.into());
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
    let mut requested = 0;
    let mut previous = Value::Null;
    let mut stop = "instruction budget exhausted".to_string();
    while requested < budget {
        let count = SLICE.min(budget - requested);
        let result = opened
            .session_mut()
            .board
            .run_for_instructions(count, quantum);
        requested += count;
        let summary = opened
            .session()
            .board
            .inspect_device::<Pl011, _>(uart, |p| {
                let diagnostic = p.save();
                Ok(json!({
                    "sent_count": p.sent_count(),
                    "bluetooth": diagnostic.get("bluetooth"),
                    "advertising": p.bluetooth_advertisement().is_some()
                }))
            })?;
        if summary != previous {
            println!(
                "{}",
                json!({"requested_instructions":requested,"uart":summary})
            );
            previous = summary;
        }
        if let Err(error) = result {
            stop = error;
            break;
        }
        if let Some(error) = opened.session().board.failure()? {
            stop = error;
            break;
        }
        if previous["advertising"] == true {
            stop = "controller advertising".into();
            break;
        }
    }
    println!(
        "{}",
        json!({"stop":stop,"requested_instructions":requested,"instruction_budget":budget,
        "backend":backend,"uart":previous})
    );
    Ok(())
}
fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
