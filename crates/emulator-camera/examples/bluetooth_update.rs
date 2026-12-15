//! Identify the shared USI module patch or qualify X-E5 1.12 startup. Decode the caller's update and
//! replay the initializer's HCI commands through a fresh UART. No CPUs run.
//! The separate bluetooth example boots the actual camera firmware.
use fujimod_catalog::ReferenceCatalog;
use fujimod_emulator_devices::{Cx, Device, test_host::recording::RecordingHost};
use fujimod_emulator_ip_arm::pl011::{BluetoothConfig, BluetoothModel, Pl011};
use fujimod_firmware::{Encoding, Mapping, decode, inner_header, sha256};
use std::{error::Error, fs};

const UART: u64 = 0xff921000;
const IRQ: u32 = 298;

fn command(port: &mut Pl011, host: &mut RecordingHost, hci: &[u8]) -> Result<(), String> {
    if hci.len() < 3 || hci.len() != 3 + usize::from(hci[2]) {
        return Err("bad HCI command length".into());
    }
    let mut cx = Cx::new(host, 0, 0, 0);
    for byte in std::iter::once(1).chain(hci.iter().copied()) {
        port.write(&mut cx, UART, 4, u64::from(byte));
        if cx.refusal().is_some() {
            return Err(format!(
                "refused opcode {:#06x}",
                u16::from_le_bytes([hci[0], hci[1]])
            ));
        }
    }
    for expected in [4, 0x0e, 4, 1, hci[0], hci[1], 0] {
        if port.read(&mut cx, UART + 0x18, 4) & 0x10 != 0
            || port.read(&mut cx, UART, 4) != u64::from(expected)
        {
            return Err("expected a successful H4 Command Complete".into());
        }
    }
    if port.read(&mut cx, UART + 0x18, 4) & 0x10 == 0 || cx.refusal().is_some() {
        return Err("unexpected UART reply".into());
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);
    let usage = "usage: bluetooth_update [--identify] UPDATE.DAT";
    let first = args.next().ok_or(usage)?;
    let identify = first == "--identify";
    let path = if identify {
        args.next().ok_or(usage)?
    } else {
        first
    };
    if args.next().is_some() {
        return Err(usage.into());
    }
    let catalog = ReferenceCatalog::bundled()?;
    let source = fs::read(path)?;
    let digest = sha256(&source);
    let id = catalog
        .firmware_versions()
        .iter()
        .find(|v| v.update_sha256 == digest)
        .ok_or("unrecognized update SHA-256")?
        .firmware_id
        .as_str();
    // Method 4 stream offset, decoded image base, patch offset within the image.
    let (offset, base, patch) = match id {
        "xe5-112" => (0x9c02bc, 0x11c1000, 0xbd6104),
        "xt5-431" => (0x300274, 0x1101000, 0xa9e104),
        "xt50-132" => (0x9c02bc, 0x11c1000, 0xb21104),
        "x100vi-131" => (0x9c02bc, 0x11c1000, 0xa8d104),
        _ => return Err("no verified Bluetooth patch location for this update".into()),
    };
    if !identify && id != "xe5-112" {
        return Err("use --identify for updates other than X-E5 1.12".into());
    }
    let section = catalog
        .firmware(id)
        .and_then(|f| f.installation.as_ref())
        .and_then(|i| i.image_sections.iter().find(|s| s.name == "camera-app"));
    let image = decode(
        &source,
        &[Mapping {
            name: "camera-app".into(),
            offset,
            size: section.map_or((patch + 0xdcdd) as u64, |s| s.size),
            base,
            executable: true,
            encoding: Encoding::Method4,
        }],
    )?;
    let app = &image.units[0].bytes;
    let header = inner_header(app).ok_or("camera-app header")?;
    if header.base != base {
        return Err("camera-app base mismatch".into());
    }
    let mut records = app.get(patch..patch + 0xdcdd).ok_or("truncated patch")?;
    let digest = sha256(records);
    if digest != "943e39ed5e4b5e8230f611d9856ca75e8e8fe6503365c9357fd70ecd69c7f3a3"
        || !records[0x63..].starts_with(b"4345C0 UART 37.4 MHz")
        || !records
            .windows(b"USI-WM-BAC-BM-25".len())
            .any(|w| w == b"USI-WM-BAC-BM-25")
    {
        return Err("controller image identity mismatch".into());
    }
    if identify {
        println!(
            "{}",
            serde_json::json!({"firmware":id,"module":"USI WM-BAC-BM-25",
            "controller":"4345C0","patch_address":format!("{:#x}",base + patch as u64),
            "records_sha256":digest})
        );
        return Ok(());
    }
    let section = section.ok_or("missing camera-app")?;
    if header.base != section.address
        || app.len() as u64 != section.size
        || sha256(app) != section.sha256
    {
        return Err("camera-app identity mismatch".into());
    }
    let at = |addr: usize, n: usize| {
        let start = addr - header.base as usize;
        &app[start..start + n]
    };
    // 0x1535af4 sends H4 constants with 0x149b154. The second send
    // at 0x1535cd4 takes ten bytes from 0x1af30a8 (ADRP plus ADD).
    if at(0x1535cc4, 8) != [0xe1, 0x2d, 0x00, 0xd0, 0x21, 0xa0, 0x02, 0x91] {
        return Err("unexpected baud command reference".into());
    }
    let reset = at(0x1af3090, 4);
    let baud = at(0x1af30a8, 10);
    let download = at(0x1af3078, 4);
    if reset != [1, 3, 12, 0]
        || baud != [1, 0x18, 0xfc, 6, 0, 0, 0x60, 0xe3, 0x16, 0]
        || download != [1, 0x2e, 0xfc, 0]
    {
        return Err("unexpected H4 constants".into());
    }
    let mut port = Pl011::with_bluetooth(
        UART,
        Some(IRQ),
        BluetoothConfig {
            model: BluetoothModel::Broadcom,
            address: [1, 2, 3, 4, 5, 6],
        },
    )?;
    let mut host = RecordingHost::default();
    port.write(&mut Cx::new(&mut host, 0, 0, 0), UART + 0x38, 4, 0x50);
    for h4 in [reset, baud, download] {
        command(&mut port, &mut host, &h4[1..])?;
    }
    // 0x1535da8..0x1535e0c prefixes each length-delimited record with H4 type 1.
    let mut count = 0;
    while !records.is_empty() {
        let size = 3 + usize::from(*records.get(2).ok_or("short HCI record")?);
        let (record, rest) = records
            .split_at_checked(size)
            .ok_or("truncated HCI record")?;
        command(&mut port, &mut host, record)?;
        count += 1;
        records = rest;
    }
    let state = port.save();
    let controller = &state["bluetooth"]["broadcom"];
    if count != 286
        || controller["launched"] != true
        || controller["writes"] != 285
        || controller["bytes"] != 54539
        || controller["baud"] != 115200
    {
        return Err("unexpected controller image transfer".into());
    }
    for h4 in [reset, baud] {
        command(&mut port, &mut host, &h4[1..])?;
    }
    let state = port.save();
    let controller = &state["bluetooth"]["broadcom"];
    if controller["baud"] != 1500000
        || controller["launched"] != true
        || !host.irqs.contains(&(IRQ, true))
        || host.irqs.last() != Some(&(IRQ, false))
    {
        return Err("unexpected post-launch controller or IRQ state".into());
    }
    println!(
        "{}",
        serde_json::json!({"firmware":id,"records":count,"records_sha256":digest,"controller":controller,"commands":count+5})
    );
    Ok(())
}
