//! An explicit SDH30 window with a soldered, initially unassociated CYW43455.
use fujimod_emulator_devices::graph::{DeviceGraph, DeviceWindow};
use fujimod_emulator_xp5_io::wifi::Options;
pub use fujimod_emulator_xp5_io::wifi::WifiHost;

fn port(window: &DeviceWindow) -> Result<WifiHost, String> {
    if window.size != 4096 {
        return Err("SDH30 requires a 4 KiB window".into());
    }
    let options: Options = toml::Value::Table(window.options.clone())
        .try_into()
        .map_err(|e| format!("sdh30-sdio options: {e}"))?;
    options.build(window.base)
}

pub(super) fn register(bus: &mut DeviceGraph, window: &DeviceWindow) -> Result<(), String> {
    bus.register(window.base, window.size, Box::new(port(window)?))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::{Cx, Device, test_host::recording::RecordingHost};
    use serde::Deserialize;

    const BASE: u64 = 0xff9b8000;
    const IRQ: u32 = 276;
    struct Rig {
        host: WifiHost,
        bus: RecordingHost,
    }
    impl Rig {
        fn new() -> Self {
            #[derive(Deserialize)]
            struct Setup {
                device: Vec<DeviceWindow>,
            }
            let setup: Setup = toml::from_str(include_str!(
                "../../../../catalog/firmware/xe5/1.12/xp5-boot/setup-handoff.toml"
            ))
            .unwrap();
            let window = setup
                .device
                .iter()
                .find(|w| w.base == BASE && w.kind == "sdh30-sdio")
                .unwrap();
            Self {
                host: port(window).unwrap(),
                bus: RecordingHost {
                    ram: vec![0; 8192],
                    ..Default::default()
                },
            }
        }
        fn read(&mut self, offset: u64, size: u8) -> u64 {
            let mut cx = Cx::new(&mut self.bus, 0, 0, 0);
            let value = self.host.read(&mut cx, BASE + offset, size);
            assert_eq!(cx.refusal(), None, "read {offset:#x}");
            value
        }
        fn write(&mut self, offset: u64, size: u8, value: u64) {
            let mut cx = Cx::new(&mut self.bus, 0, 0, 0);
            self.host.write(&mut cx, BASE + offset, size, value);
            assert_eq!(cx.refusal(), None, "write {offset:#x} = {value:#x}");
        }
        fn advance(&mut self, token: u64) {
            self.bus.now = self.host.next_deadline(self.bus.now).unwrap();
            assert!(self.bus.events.contains(&(0, self.bus.now, token)));
            let mut cx = Cx::new(&mut self.bus, 0, 0, 0);
            self.host.event(&mut cx, token);
            assert_eq!(cx.refusal(), None);
        }
        fn power(&mut self) {
            self.write(0x29, 1, 15);
            self.write(0x2c, 2, 1);
            assert_eq!(self.read(0x2c, 2), 1);
            self.advance(0);
            assert_eq!(self.read(0x2c, 2), 3);
            self.write(0x2c, 2, 7);
            self.write(0x34, 4, 0x10003);
            self.write(0x38, 4, 0x10003);
        }
        fn descriptor(&mut self, at: usize, flags: u16, length: u16, address: u32) {
            self.bus.ram[at..at + 2].copy_from_slice(&flags.to_le_bytes());
            self.bus.ram[at + 2..at + 4].copy_from_slice(&length.to_le_bytes());
            self.bus.ram[at + 4..at + 8].copy_from_slice(&address.to_le_bytes());
        }
        fn command(&mut self, word: u64, arg: u64, status: u64) -> u64 {
            self.write(8, 4, arg);
            self.write(0xc, 2, word & 0xffff);
            self.write(0xe, 2, word >> 16);
            assert_eq!(self.read(0x24, 4) & 1, 1);
            assert!(!self.bus.irq);
            self.advance(1);
            assert_eq!(self.read(0x30, 4), status);
            assert_eq!(self.bus.irqs.last(), Some(&(IRQ, true)));
            self.write(0x30, 4, status);
            assert_eq!(self.bus.irqs.last(), Some(&(IRQ, false)));
            self.read(0x10, 4)
        }
    }

    #[test]
    fn peer_input_cannot_activate_an_unconfigured_chip() {
        let mut rig = Rig::new();
        let mut cx = Cx::new(&mut rig.bus, 0, 0, 0);
        rig.host
            .endpoint_input(&mut cx, |port| {
                assert!(port.beacon()?.is_none());
                assert!(port.association_response(1, &[0; 24])?.is_none());
                assert!(!port.receive_data(1, &[0; 32])?);
                assert!(port.associated_peer().is_none());
                assert!(port.take_data().is_none());
                Ok(())
            })
            .unwrap();
        assert!(rig.bus.irqs.is_empty());
        assert!(rig.bus.events.is_empty());
    }

    #[test]
    fn diagnostic_counts_distinguish_silence_timeout_and_reply_after_acknowledgment() {
        let mut r = Rig::new();
        r.power();
        let saved = r.host.checkpoint().unwrap();
        r.command(0x341a0000, 0xc00, 0x18000);
        r.command(0, 0, 1);
        r.command(0x05020000, 0, 1);
        r.command(0x05020000, 0x200000, 1);
        r.write(0x2f, 1, 1);
        let report = r.host.diagnostic_state();
        let counts = &report["commands_since_restore"];
        assert_eq!(counts["52"]["timeouts"], 1);
        assert_eq!(counts["52"]["replies"], 0);
        assert_eq!(counts["0"]["no_response_expected"], 1);
        assert_eq!(counts["5"]["replies"], 2);
        assert_eq!(report["command"], 0);
        r.host.restore_checkpoint(&saved).unwrap();
        assert!(
            r.host.diagnostic_state()["commands_since_restore"]
                .as_object()
                .unwrap()
                .is_empty()
        );
        assert_eq!(saved, r.host.checkpoint().unwrap());
    }

    #[test]
    fn sdh30_voltage_select_output_survives_line_resets_but_not_host_reset() {
        let mut r = Rig::new();
        // linux-marble patch 0004 accesses the top half of IO_CONTROL2.
        assert_eq!(r.read(0x116, 2), 0);
        r.write(0x116, 2, 4);
        assert_eq!(r.read(0x114, 4), 1 << 18);
        assert_eq!(r.read(0x3e, 2), 0);
        let saved = r.host.checkpoint().unwrap();
        r.write(0x2f, 1, 6);
        assert_eq!(r.read(0x116, 2), 4);
        r.write(0x2f, 1, 1);
        assert_eq!(r.read(0x114, 4), 0);
        r.host.restore_checkpoint(&saved).unwrap();
        assert_eq!(r.read(0x116, 2), 4);
        r.write(0x114, 4, 0);
        assert_eq!(r.read(0x116, 2), 0);
        let mut cx = Cx::new(&mut r.bus, 0, 0, 0);
        r.host.write(&mut cx, BASE + 0x116, 2, 8);
        assert!(cx.refusal().is_some());
        assert_eq!(r.read(0x116, 2), 0);
    }

    #[test]
    fn host_probe_cold_reset_timeout_and_two_function_selection() {
        let mut r = Rig::new();
        let ahb = r.read(0x100, 2);
        r.write(0x100, 2, (ahb | 15) & !0x50);
        assert_eq!(r.read(0x100, 2) & 0x5f, 15);
        r.write(0x124, 4, 2);
        assert_eq!(r.read(0x124, 4), 2);
        assert_eq!(r.read(0xfe, 2), 2);
        r.write(0x2f, 1, 1);
        assert_eq!(r.read(0x2f, 1), 0);
        r.power();
        r.command(0x341a0000, 0xc00, 0x18000);
        r.command(0, 0, 1);
        r.command(0x081a0000, 0x1aa, 0x18000);
        assert_eq!(r.command(0x05020000, 0, 1), 0x20200000);
        assert_eq!(r.command(0x05020000, 0x200000, 1), 0xa0200000);
        assert_eq!(r.command(0x031a0000, 0, 1), 0x10000);
        // Linux requests R1, so only Command Complete is asserted.
        assert_eq!(r.command(0x071a0000, 0x10000, 1), 0x900);
        assert_eq!(r.command(0x341a0000, 0, 1), 0x32);
        // Deselect without a response, retaining the previous R5. An R1b
        // reselect additionally signals Transfer Complete at busy release.
        assert_eq!(r.command(0x07000000, 0, 1), 0x32);
        assert_eq!(r.command(0x071b0000, 0x10000, 3), 0x900);
        // Enumerate common and per-function CIS via the programmed host.
        // Follow all three pointers instead of assuming the tuple locations.
        let mut read = |address: u64| r.command(0x341a0000, address << 9, 1);
        assert_eq!(read(0), 0x32);
        for base in [0, 0x100, 0x200] {
            let at = read(base + 9) | (read(base + 10) << 8) | (read(base + 11) << 16);
            assert_eq!(read(at), 0x20);
            assert_eq!(read(at + 1), 4);
            assert_eq!(read(at + 2) | (read(at + 3) << 8), 0x02d0);
            assert_eq!(read(at + 4) | (read(at + 5) << 8), 0xa9bf);
            // X-E5 DHD reads 512 bytes per function, crossing the end
            // tuple and, for the first two functions, the next pointer.
            let bytes: Vec<_> = (0..512).map(|i| read(at + i)).collect();
            let end = if base == 0 { 16 } else { 54 };
            assert!(bytes[end..256].iter().all(|&b| b == 0xff));
            assert_eq!(bytes[256], if base == 0x200 { 0xff } else { 0x20 });
            assert_eq!(bytes[511], 0xff);
        }
        r.command(0x341a0000, 0x80000402, 1);
        assert_eq!(r.command(0x341a0000, 0x600, 1), 2);
        // Set F1's backplane window to the 4345 TCM base, then exercise
        // both SDMA directions through the same physical aperture.
        for (addr, value) in [(0x1000a, 0x80), (0x1000b, 0x19), (0x1000c, 0)] {
            r.command(0x341a0000, 0x90000000 | (addr << 9) | value, 1);
        }
        r.bus.ram[128..132].copy_from_slice(b"SDIO");
        r.write(0, 4, 128);
        r.write(4, 2, 4);
        r.write(6, 2, 1);
        r.command(0x353a0001, 0x95000004, 3);
        assert_eq!(r.read(0, 4), 132);
        r.command(0x353a0011, 0x15000004, 3);
        assert_eq!(&r.bus.ram[132..136], b"SDIO");
    }

    #[test]
    fn xe5_host_follows_the_chipcommon_enumeration_pointer_over_adma2() {
        let mut r = Rig::new();
        r.power();
        r.command(0x05020000, 0x200000, 1);
        r.command(0x031a0000, 0, 1);
        r.command(0x071a0000, 0x10000, 1);
        r.command(0x341a0000, 0x80000402, 1);
        r.write(0x28, 1, 0x10);
        r.write(0x58, 4, 256);
        r.descriptor(256, 0x23, 4, 128);
        r.write(4, 2, 4);
        r.write(6, 2, 1);

        fn select(r: &mut Rig, address: u32) {
            for i in 0..3 {
                let byte = (address >> (8 + 8 * i)) & 0xff;
                let arg = 0x90000000 | ((0x1000a + i) << 9) | byte;
                r.command(0x341a0000, u64::from(arg), 1);
            }
        }
        fn read(r: &mut Rig, offset: u32) -> u32 {
            r.command(0x353a0011, 0x15000004 | (u64::from(offset) << 9), 3);
            u32::from_le_bytes(r.bus.ram[128..132].try_into().unwrap())
        }
        select(&mut r, 0x1800_0000);
        // X-E5 1.12 DHD programs transfer mode 0x33 and a count of
        // one for its first four-byte CMD53. Compare single-block DMA.
        r.command(0x353a0033, 0x15000004, 3);
        assert_eq!(&r.bus.ram[128..132], &0x1526_4345_u32.to_le_bytes());
        r.bus.ram[128..132].fill(0);
        assert_eq!(read(&mut r, 0), 0x1526_4345);
        assert_eq!(read(&mut r, 0x04), 1 << 28);
        assert_eq!(read(&mut r, 0x2c), 1);
        assert_eq!(read(&mut r, 0xac), 0);
        assert_eq!(read(&mut r, 0x604) & 0xff, 27);
        let page = read(&mut r, 0xfc);
        assert_eq!(page, 0x1810_8000);
        select(&mut r, page);
        let saved = r.host.checkpoint().unwrap();
        select(&mut r, 0x1800_0000);
        r.host.restore_checkpoint(&saved).unwrap();
        let offset = page & 0x7fff;
        for (index, id) in [0x800, 0x812, 0x83e, 0x83c, 0x829].into_iter().enumerate() {
            let entry = offset + index as u32 * 16;
            assert_eq!((read(&mut r, entry) >> 8) & 0xfff, id);
            assert_eq!(
                read(&mut r, entry + 8) & !0xfff,
                0x1800_0000 + 0x1000 * index as u32
            );
        }
        assert_eq!(read(&mut r, offset + 80), 15);
    }

    #[test]
    fn chip_clock_settles_in_two_stages_on_host_deadlines() {
        let mut r = Rig::new();
        r.power();
        r.command(0x05020000, 0x200000, 1);
        r.command(0x031a0000, 0, 1);
        r.command(0x071a0000, 0x10000, 1);
        r.command(0x341a0000, 0x80000402, 1);
        let clock = 0x10000000 | (0x1000e << 9);
        // CMD52 with RAW returns the request without either status bit.
        assert_eq!(r.command(0x341a0000, 0x88000010 | clock, 1), 0x10);
        let saved = r.host.checkpoint().unwrap();
        let first = r.host.next_deadline(r.bus.now).unwrap();
        r.advance(2);
        assert_eq!(r.command(0x341a0000, clock, 1), 0x50);
        r.advance(2);
        assert_eq!(r.command(0x341a0000, clock, 1), 0xd0);
        assert_eq!(r.host.next_deadline(r.bus.now), None);
        r.host.restore_checkpoint(&saved).unwrap();
        r.bus.now = first - 1;
        assert_eq!(r.host.next_deadline(r.bus.now), Some(first));
        r.advance(2);
        assert_eq!(r.command(0x341a0000, clock, 1), 0x50);
        assert_eq!(r.command(0x341a0000, 0x88000000 | clock, 1), 0);
        assert_eq!(r.host.next_deadline(r.bus.now), None);
    }

    #[test]
    fn adma2_fetches_linked_descriptors_at_the_deadline_and_scatters_the_reply() {
        let mut r = Rig::new();
        assert_ne!(r.read(0x40, 4) & (1 << 19), 0);
        assert_eq!(r.read(0x40, 4) & (1 << 28), 0);
        r.power();
        r.write(0x28, 1, 0x10);
        // Selection has no data phase and needs no descriptor.
        r.command(0x05020000, 0x300000, 1);
        r.command(0x031a0000, 0, 1);
        r.command(0x071b0000, 0x10000, 3);
        r.command(0x341a0000, 0x80000402, 1);
        for (addr, value) in [(0x1000a, 0x80), (0x1000b, 0x19), (0x1000c, 0)] {
            r.command(0x341a0000, 0x90000000 | (addr << 9) | value, 1);
        }
        r.write(0, 4, 0xdeadbeef);
        r.write(0x58, 4, 256);
        r.write(4, 2, 8);
        r.write(6, 2, 1);
        r.write(8, 4, 0x95000008);
        r.write(12, 4, 0x353a0001);
        r.descriptor(256, 0x21, 3, 128);
        r.descriptor(264, 0x31, 0, 512);
        r.descriptor(512, 0x21, 5, 4092);
        r.descriptor(520, 3, 0, 0);
        r.bus.ram[128..131].copy_from_slice(b"abc");
        r.bus.ram[4092..4097].copy_from_slice(b"defgh");
        r.advance(1);
        assert_eq!(r.read(0x30, 4), 3);
        r.write(0x30, 4, 3);
        // END on the final transfer is also valid. Do not follow stale links.
        r.descriptor(256, 0x21, 2, 600);
        r.descriptor(264, 0x23, 6, 800);
        r.command(0x353a0011, 0x15000008, 3);
        assert_eq!(&r.bus.ram[599..603], b"\0ab\0");
        assert_eq!(&r.bus.ram[799..807], b"\0cdefgh\0");
        assert_eq!(r.read(0, 4), 0xdeadbeef);
    }

    #[test]
    fn reset_cancels_in_flight_command_and_restore_replays_it_once() {
        let mut r = Rig::new();
        r.power();
        r.write(0x38, 4, 0);
        r.write(12, 4, 0x05020000);
        let saved = r.host.checkpoint().unwrap();
        let report = r.host.diagnostic_state();
        assert_eq!(report["command"], 0x0502);
        assert_eq!(
            report["pending_until"],
            r.host.next_deadline(r.bus.now).unwrap()
        );
        assert_eq!(saved, r.host.checkpoint().unwrap());
        r.write(0x2f, 1, 2);
        assert_eq!(r.host.next_deadline(r.bus.now), None);
        assert_eq!(r.read(0x24, 4) & 1, 0);
        r.host.restore_checkpoint(&saved).unwrap();
        r.advance(1);
        assert_eq!(r.read(0x10, 4), 0x20200000);
        assert_eq!(r.read(0x30, 4), 1);
        assert!(!r.bus.irq);
        r.write(0x38, 4, 1);
        assert!(r.bus.irq);
        r.write(0x2f, 1, 1);
        assert!(!r.bus.irq);
        assert_eq!(r.read(0x2c, 2), 0);
        assert_eq!(r.read(0x30, 4), 0);
    }

    #[test]
    fn refuses_dma_crossing_the_programmed_boundary_before_scheduling() {
        let mut r = Rig::new();
        r.power();
        r.write(0, 4, 4094);
        r.write(4, 2, 4);
        r.write(6, 2, 1);
        r.write(8, 4, 0x15000004);
        let mut cx = Cx::new(&mut r.bus, 0, 0, 0);
        r.host.write(&mut cx, BASE + 12, 4, 0x353a0011);
        assert!(cx.refusal().unwrap().contains("exceeds transfer buffer"));
        assert_eq!(r.host.next_deadline(r.bus.now), None);
    }
}
