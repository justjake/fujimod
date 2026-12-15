//! Passive observation at execution slice boundaries. A different payload
//! can be unrelated to the camera SDK, so never parse or connect to it here.
use fujimod_emulator_ip_arm::pl011::Advertisement;
use serde::Serialize;

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    Original,
    Changed,
    Disabled,
    Resumed,
    Restored,
}

#[derive(Default)]
pub struct Cycle {
    original: Option<Advertisement>,
    last: Option<Advertisement>,
    changed: bool,
}

impl Cycle {
    pub fn sample(&mut self, current: Option<Advertisement>) -> Option<Event> {
        if current == self.last {
            return None;
        }
        self.last = current;
        let Some(report) = &self.last else {
            return Some(Event::Disabled);
        };
        let Some(original) = &self.original else {
            self.original = Some(report.clone());
            return Some(Event::Original);
        };
        if report == original {
            return Some(if self.changed {
                self.changed = false;
                Event::Restored
            } else {
                Event::Resumed
            });
        }
        // Rotating the address alone doesn't demonstrate a payload change.
        self.changed |=
            report.data != original.data || report.scan_response != original.scan_response;
        Some(Event::Changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::{Cx, Device, test_host::recording::RecordingHost};
    use fujimod_emulator_ip_arm::pl011::{BluetoothConfig, BluetoothModel, Pl011};

    #[test]
    fn uart_observes_replacement_and_exact_restoration_without_a_connection() {
        let mut uart = Pl011::with_bluetooth(
            super::super::UART_BASE,
            None,
            BluetoothConfig {
                model: BluetoothModel::Standard,
                address: [1, 2, 3, 4, 5, 6],
            },
        )
        .unwrap();
        let mut host = RecordingHost::default();
        let mut cycle = Cycle::default();
        let mut command = |opcode: u8, args: &[u8]| {
            let mut cx = Cx::new(&mut host, 0, 0, 0);
            let base = uart.base();
            for b in [1, opcode, 0x20, args.len() as u8]
                .into_iter()
                .chain(args.iter().copied())
            {
                uart.write(&mut cx, base, 1, b.into());
            }
            for value in [4, 14, 4, 1, opcode, 0x20, 0] {
                assert_eq!(uart.read(&mut cx, base, 1), u64::from(value));
            }
            assert!(!cx.is_unmodeled());
            cycle.sample(uart.bluetooth_advertisement())
        };
        let field = |tag| {
            let mut bytes = [0; 32];
            bytes[..4].copy_from_slice(&[3, 2, 9, tag]);
            bytes
        };
        assert_eq!(command(8, &field(b'A')), None);
        assert_eq!(command(10, &[1]), Some(Event::Original));
        assert_eq!(command(8, &field(b'A')), None);
        assert_eq!(command(10, &[0]), Some(Event::Disabled));
        assert_eq!(command(10, &[1]), Some(Event::Resumed));
        assert_eq!(command(8, &field(b'B')), Some(Event::Changed));
        assert_eq!(command(9, &field(b'C')), Some(Event::Changed));
        assert_eq!(command(10, &[0]), Some(Event::Disabled));
        assert_eq!(command(8, &field(b'A')), None);
        assert_eq!(command(10, &[1]), Some(Event::Changed));
        assert_eq!(command(9, &[0; 32]), Some(Event::Restored));
    }

    #[test]
    fn changing_only_the_address_cannot_complete_a_cycle() {
        let mut cycle = Cycle::default();
        let mut report = Advertisement {
            address_type: 0,
            address: [1; 6],
            data: vec![2, 1, 6],
            scan_response: vec![],
        };
        assert_eq!(cycle.sample(Some(report.clone())), Some(Event::Original));
        report.address[0] = 2;
        assert_eq!(cycle.sample(Some(report.clone())), Some(Event::Changed));
        report.address[0] = 1;
        assert_eq!(cycle.sample(Some(report)), Some(Event::Resumed));
    }
}
