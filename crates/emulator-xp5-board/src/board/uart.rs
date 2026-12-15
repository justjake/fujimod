//! The SoC's Arm PL011 UARTs (four ports at `0xff920000 + n * 0x1000`).
//!
//! A declared `pl011` window takes a combined `irq` or five `split_irqs` and an optional
//! explicit peer: `rl78` (programming target) or `bluetooth` (standard HCI controller).
//! The two peers are mutually exclusive. Without a peer the
//! receiver stays empty. See `fujimod_emulator_ip_arm::pl011`.
use fujimod_emulator_devices::graph::DeviceWindow;
use fujimod_emulator_ip_arm::pl011::{BluetoothConfig, Pl011, Rl78Config, SplitIrqs, WINDOW};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Options {
    #[serde(default)]
    irq: Option<u32>,
    split_irqs: Option<SplitIrqs>,
    #[serde(default)]
    rl78: Option<Rl78Config>,
    #[serde(default)]
    bluetooth: Option<BluetoothConfig>,
}

/// Select a virtual controller on an otherwise unoccupied UART before board assembly.
pub fn attach_bluetooth(window: &mut DeviceWindow, config: BluetoothConfig) -> Result<(), String> {
    if window.kind != "pl011"
        || window.options.contains_key("rl78")
        || window.options.contains_key("bluetooth")
    {
        return Err("Bluetooth requires an unoccupied PL011 window".into());
    }
    let mut candidate = window.clone();
    candidate.options.insert(
        "bluetooth".into(),
        toml::Value::try_from(config).map_err(|e| e.to_string())?,
    );
    port(&candidate)?;
    *window = candidate;
    Ok(())
}

pub fn port(window: &DeviceWindow) -> Result<Pl011, String> {
    if window.size != WINDOW {
        return Err("a pl011 window is one 4 KiB page".into());
    }
    let options: Options = toml::Value::Table(window.options.clone())
        .try_into()
        .map_err(|e| format!("pl011 options: {e}"))?;
    let uart = match (options.rl78, options.bluetooth) {
        (Some(_), Some(_)) => Err("pl011 accepts only one of rl78 or bluetooth".into()),
        (None, Some(config)) => Pl011::with_bluetooth(window.base, options.irq, config),
        (rl78, None) => Pl011::with_rl78(window.base, options.irq, rl78),
    }?;
    match options.split_irqs {
        Some(lines) => uart.with_split_irqs(lines),
        None => Ok(uart),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::recording::RecordingHost;
    use fujimod_emulator_devices::{Cx, Device};
    use fujimod_emulator_ip_arm::pl011::BluetoothModel;

    const BASE: u64 = 0xff920000;
    const DR: u64 = 0;
    const FR: u64 = 0x18;
    const IMSC: u64 = 0x38;
    const MIS: u64 = 0x40;
    const ICR: u64 = 0x44;

    /// The X-T5 4.31 window of port 0.
    fn xt5_window() -> DeviceWindow {
        let mut windows = crate::boot::xt5_windows(&["pl011"]);
        windows.retain(|window| window.base == BASE);
        assert_eq!(windows.len(), 1);
        windows.remove(0)
    }
    fn write(u: &mut Pl011, h: &mut RecordingHost, offset: u64, value: u64) {
        let mut cx = Cx::new(h, 0, 0, 0);
        u.write(&mut cx, u.base() + offset, 4, value);
        assert_eq!(cx.refusal(), None, "write {offset:#x} = {value:#x}");
    }
    fn read(u: &mut Pl011, h: &mut RecordingHost, offset: u64) -> u64 {
        let mut cx = Cx::new(h, 0, 0, 0);
        let value = u.read(&mut cx, u.base() + offset, 4);
        assert_eq!(cx.refusal(), None, "read {offset:#x}");
        value
    }

    /// The update program's first frame (0x13d4e8c: baud rate set, 115200 baud, 3.3 V) is
    /// transmitted on the transmit interrupt of INTID 293 and answered by the declared peer.
    #[test]
    fn xt5_port_0_sends_on_its_interrupt_and_the_declared_peer_answers() {
        let window = xt5_window();
        assert_eq!((window.base, window.size), (BASE, 0x1000));
        let mut uart = port(&window).unwrap();
        let mut h = RecordingHost::default();
        // Transmit, receive and receive-timeout interrupts.
        write(&mut uart, &mut h, IMSC, 0x70);
        for byte in [1, 3, 0x9a, 0, 0x21, 0x42, 3] {
            write(&mut uart, &mut h, DR, byte);
            assert_eq!(h.irqs.last(), Some(&(293, true)));
            assert_ne!(read(&mut uart, &mut h, MIS) & 0x20, 0);
            write(&mut uart, &mut h, ICR, 0x20);
        }
        assert_eq!(read(&mut uart, &mut h, FR) & 0x10, 0, "a reply is waiting");
        let reply: Vec<u8> = (0..7).map(|_| read(&mut uart, &mut h, DR) as u8).collect();
        assert_eq!(reply, [2, 3, 6, 32, 0, 0xd7, 3]);
        assert_eq!(read(&mut uart, &mut h, MIS), 0);
        assert_eq!(h.irqs.last(), Some(&(293, false)));
    }

    #[test]
    fn a_window_of_another_size_or_an_unknown_option_is_refused() {
        let mut window = xt5_window();
        window.size = 0x2000;
        assert!(port(&window).is_err());
        let mut window = xt5_window();
        window
            .options
            .insert("baud".into(), toml::Value::Integer(115200));
        assert!(port(&window).is_err());
    }

    #[test]
    fn xe5_uart3_identification_and_separate_tx_interrupt() {
        use crate::boot::{catalog_dram, device_windows};
        use fujimod_catalog_resolution::ResolvedConfiguration;
        let resolved = ResolvedConfiguration::bundled("xe5-112").unwrap();
        let windows = device_windows(&resolved, &catalog_dram(&resolved)).unwrap();
        let mut window = windows.into_iter().find(|w| w.base == 0xff923000).unwrap();
        assert_eq!(window.kind, "pl011");
        let mut uart = port(&window).unwrap();
        let mut host = RecordingHost::default();
        assert_eq!(read(&mut uart, &mut host, 0xfe0), 0x11);
        assert_eq!(read(&mut uart, &mut host, 0xffc), 0xb1);
        write(&mut uart, &mut host, IMSC, 0x7ff);
        host.irqs.clear();
        write(&mut uart, &mut host, DR, 65);
        assert_eq!(uart.sent(), b"A");
        assert_eq!(
            host.irqs,
            [
                (307, false),
                (308, false),
                (309, true),
                (310, false),
                (311, false)
            ]
        );
        write(&mut uart, &mut host, ICR, 0x20);
        assert_eq!(read(&mut uart, &mut host, MIS), 0);
        assert!(host.irqs.contains(&(309, false)));
        window
            .options
            .insert("irq".into(), toml::Value::Integer(309));
        assert!(port(&window).is_err());
        window.options.remove("irq");
        window.options.get_mut("split_irqs").unwrap()["rx"] = toml::Value::Integer(309);
        assert!(port(&window).is_err());
    }

    fn xe5_uart1_window() -> DeviceWindow {
        use crate::boot::{catalog_dram, device_windows};
        use fujimod_catalog_resolution::ResolvedConfiguration;
        let resolved = ResolvedConfiguration::bundled("xe5-112").unwrap();
        let windows = device_windows(&resolved, &catalog_dram(&resolved)).unwrap();
        let port = windows.into_iter().find(|w| w.base == 0xff921000).unwrap();
        assert_eq!(port.kind, "pl011");
        assert_eq!(port.size, WINDOW);
        assert_eq!(port.options["irq"].as_integer(), Some(298));
        assert!(!port.options.contains_key("rl78"));
        port
    }
    fn config() -> BluetoothConfig {
        BluetoothConfig {
            model: BluetoothModel::Standard,
            address: [1, 2, 3, 4, 5, 6],
        }
    }
    fn uart1_drain(u: &mut Pl011, h: &mut RecordingHost) -> Vec<u8> {
        let mut bytes = Vec::new();
        for _ in 0..256 {
            if read(u, h, FR) & 0x10 != 0 {
                return bytes;
            }
            bytes.push(read(u, h, DR) as u8);
        }
        panic!("synthetic UART response exceeded bound");
    }
    fn uart1_send(u: &mut Pl011, h: &mut RecordingHost, bytes: &[u8]) {
        for &byte in bytes {
            write(u, h, DR, u64::from(byte));
        }
    }

    #[test]
    fn xe5_active_scan_delivers_separate_uart_reports_across_a_checkpoint() {
        let mut window = xe5_uart1_window();
        attach_bluetooth(&mut window, config()).unwrap();
        let mut uart = port(&window).unwrap();
        const START: u64 = 7_000_000;
        let mut host = RecordingHost {
            now: START,
            ..Default::default()
        };
        write(&mut uart, &mut host, IMSC, 0x50);
        for command in [
            &[1, 1, 12, 8, 0, 0, 0, 0, 0, 0, 0, 0x20][..],
            &[1, 1, 32, 8, 2, 0, 0, 0, 0, 0, 0, 0],
            &[1, 11, 32, 7, 1, 16, 0, 8, 0, 0, 0],
            &[1, 12, 32, 2, 1, 1],
        ] {
            uart1_send(&mut uart, &mut host, command);
            assert_eq!(
                uart1_drain(&mut uart, &mut host),
                [4, 14, 4, 1, command[1], command[2], 0]
            );
        }
        let ad = [0, 9, 7, 8, 9, 10, 11, 12, 2, 1, 6];
        const RATE: u64 = 1_000_000_000;
        // 5 ms windows every 10 ms. Only the packet on channel 38 in
        // the second window reaches HCI. The scan began at a nonzero tick.
        for (offset, channel) in [(5_000_000, 37), (10_000_000, 37)] {
            host.now = START + offset;
            let mut cx = Cx::new(&mut host, 0, 0, 0);
            assert_eq!(
                uart.bluetooth_scan_pdu(&mut cx, RATE, channel, &ad, -42)
                    .unwrap(),
                None
            );
            assert!(uart1_drain(&mut uart, &mut host).is_empty());
        }
        let request = uart
            .bluetooth_scan_pdu(&mut Cx::new(&mut host, 0, 0, 0), RATE, 38, &ad, -42)
            .unwrap()
            .unwrap();
        assert_eq!(request, [3, 12, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
        assert_eq!(host.irqs.last(), Some(&(298, true)));
        assert_eq!(
            uart1_drain(&mut uart, &mut host),
            [4, 62, 15, 2, 1, 0, 0, 7, 8, 9, 10, 11, 12, 3, 2, 1, 6, 214]
        );
        assert_eq!(host.irqs.last(), Some(&(298, false)));
        let saved = uart.checkpoint().unwrap();
        let mut restored = port(&window).unwrap();
        restored.restore_checkpoint(&saved).unwrap();
        let response = [4, 9, 7, 8, 9, 10, 11, 12, 2, 9, b'P'];
        host.now += 604_000;
        for _ in 0..2 {
            assert_eq!(
                restored
                    .bluetooth_scan_pdu(&mut Cx::new(&mut host, 0, 0, 0), RATE, 38, &response, -41)
                    .unwrap(),
                None
            );
        }
        assert_eq!(host.irqs.last(), Some(&(298, true)));
        assert_eq!(
            uart1_drain(&mut restored, &mut host),
            [
                4, 62, 15, 2, 1, 4, 0, 7, 8, 9, 10, 11, 12, 3, 2, 9, b'P', 215
            ]
        );
        assert_eq!(host.irqs.last(), Some(&(298, false)));
    }

    /// Synthetic host bytes exercise the UART/controller boundary. No camera
    /// firmware executes, and this does not model any vendor initialization.
    #[test]
    fn xe5_uart1_explicit_bluetooth_hci_and_bidirectional_att() {
        use fujimod_emulator_ip_arm::pl011::Central;
        let mut window = xe5_uart1_window();
        attach_bluetooth(&mut window, config()).unwrap();
        let mut uart = port(&window).unwrap();
        let mut host = RecordingHost::default();
        write(&mut uart, &mut host, IMSC, 0x50);
        uart1_send(&mut uart, &mut host, &[1, 3, 12, 0]);
        assert!(host.irqs.contains(&(298, true)));
        assert_eq!(uart1_drain(&mut uart, &mut host), [4, 14, 4, 1, 3, 12, 0]);
        // Explicitly enable LE Meta (bit 61) and Disconnection Complete (bit 4).
        uart1_send(
            &mut uart,
            &mut host,
            &[1, 1, 12, 8, 0x10, 0, 0, 0, 0, 0, 0, 0x20],
        );
        assert_eq!(uart1_drain(&mut uart, &mut host), [4, 14, 4, 1, 1, 12, 0]);
        let mut advertising = vec![1, 8, 32, 32, 3, 2, 1, 6];
        advertising.resize(36, 0); // 32 parameters: data length and 31 data octets.
        uart1_send(&mut uart, &mut host, &advertising);
        assert_eq!(uart1_drain(&mut uart, &mut host), [4, 14, 4, 1, 8, 32, 0]);
        uart1_send(&mut uart, &mut host, &[1, 10, 32, 1, 1]);
        assert_eq!(uart1_drain(&mut uart, &mut host), [4, 14, 4, 1, 10, 32, 0]);
        let advertisement = uart.bluetooth_advertisement().unwrap();
        assert_eq!(advertisement.address, [1, 2, 3, 4, 5, 6]);
        assert_eq!(advertisement.data, [2, 1, 6]);
        assert!(advertisement.scan_response.is_empty());
        {
            let mut cx = Cx::new(&mut host, 0, 0, 0);
            uart.bluetooth_input(
                &mut cx,
                Central::Connect {
                    address: [7, 8, 9, 10, 11, 12],
                },
            )
            .unwrap();
            assert_eq!(cx.refusal(), None);
        }
        assert_eq!(
            uart1_drain(&mut uart, &mut host),
            [
                4, 62, 19, 1, 0, 1, 0, 1, 0, 7, 8, 9, 10, 11, 12, 24, 0, 0, 0, 200, 0, 0
            ]
        );
        // Central ATT Exchange MTU Request (MTU 64), CID 4; UART H4 ACL PB=2.
        {
            let mut cx = Cx::new(&mut host, 0, 0, 0);
            uart.bluetooth_input(&mut cx, Central::Acl(vec![3, 0, 4, 0, 2, 64, 0]))
                .unwrap();
            assert_eq!(cx.refusal(), None);
        }
        assert_eq!(
            uart1_drain(&mut uart, &mut host),
            [2, 1, 32, 7, 0, 3, 0, 4, 0, 2, 64, 0]
        );
        // Synthetic camera host ATT Exchange MTU Response, PB=0, handle 1.
        uart1_send(&mut uart, &mut host, &[2, 1, 0, 7, 0, 3, 0, 4, 0, 3, 64, 0]);
        assert_eq!(uart.take_bluetooth_acl(), Some(vec![3, 0, 4, 0, 3, 64, 0]));
        assert_eq!(uart.take_bluetooth_acl(), None);
        assert_eq!(uart1_drain(&mut uart, &mut host), [4, 19, 5, 1, 1, 0, 1, 0]);
        assert_eq!(host.irqs.last(), Some(&(298, false)));
    }

    #[test]
    fn bluetooth_is_explicit_and_cannot_share_the_rl78_port() {
        let mut window = xe5_uart1_window();
        let mut uart = port(&window).unwrap();
        let mut host = RecordingHost::default();
        uart1_send(&mut uart, &mut host, &[1, 3, 12, 0]);
        assert!(uart1_drain(&mut uart, &mut host).is_empty());
        assert!(uart.bluetooth_advertisement().is_none());
        assert!(attach_bluetooth(&mut xt5_window(), config()).is_err());
        assert!(
            attach_bluetooth(
                &mut window,
                BluetoothConfig {
                    address: [0; 6],
                    ..config()
                }
            )
            .is_err()
        );
        attach_bluetooth(&mut window, config()).unwrap();
        assert!(attach_bluetooth(&mut window, config()).is_err());
        window
            .options
            .insert("rl78".into(), xt5_window().options["rl78"].clone());
        assert!(port(&window).is_err());
    }
}
