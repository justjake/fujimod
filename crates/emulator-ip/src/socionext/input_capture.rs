//! Idle MMIO for a Socionext input-capture bank.
//!
//! Channels occupy 0x20 bytes each. A disabled channel has no capture or
//! interrupt pending. It accepts reset and status acknowledgments without
//! fabricating an event. The bank control word retains bits 0 through 7.
//! Active channel configuration and transmit writes need a connected engine.

use fujimod_emulator_devices::{Cx, Device, checkpoint::Checkpoint};

pub const WINDOW: u64 = 0x1000;
pub const CHANNEL_STRIDE: u64 = 0x20;
pub const TRANSMIT: u64 = 0x04;
pub const CONTROL: u64 = 0xa0;
const CONTROL_BITS: u32 = 0xff;

pub struct Bank {
    base: u64,
    channels: u8,
    control: u32,
}

impl Bank {
    pub fn new(base: u64, channels: u8) -> Result<Self, String> {
        if !base.is_multiple_of(WINDOW) || !(1..=5).contains(&channels) {
            return Err("invalid input-capture bank".into());
        }
        Ok(Self {
            base,
            channels,
            control: 0,
        })
    }

    /// The channel and byte offset within that channel's register window.
    pub fn channel_register(&self, address: u64) -> Option<(u8, u64)> {
        let offset = address.checked_sub(self.base)?;
        let channel = offset / CHANNEL_STRIDE;
        (channel < u64::from(self.channels)).then_some((channel as u8, offset % CHANNEL_STRIDE))
    }

    pub fn control(&self) -> u32 {
        self.control
    }

    fn validate_control(control: u32) -> Result<(), String> {
        if control & !CONTROL_BITS != 0 {
            return Err("input-capture control has bits above 7".into());
        }
        Ok(())
    }

    pub fn restore_control(&mut self, control: u32) -> Result<(), String> {
        Self::validate_control(control)?;
        self.control = control;
        Ok(())
    }

    pub fn read_word(&self, address: u64, size: u8) -> Option<u32> {
        if size != 4 {
            return None;
        }
        if address.checked_sub(self.base) == Some(CONTROL) {
            return Some(self.control);
        }
        self.channel_register(address)
            .filter(|(_, offset)| matches!(*offset, 0 | TRANSMIT | 0xc | 0x10))
            .map(|_| 0)
    }

    pub fn write_word(&mut self, address: u64, size: u8, value: u64) -> bool {
        if size != 4 {
            return false;
        }
        if address.checked_sub(self.base) == Some(CONTROL) {
            if value > u64::from(CONTROL_BITS) {
                return false;
            }
            self.control = value as u32;
            return true;
        }
        match self.channel_register(address) {
            Some((_, 0)) => value == 0,
            Some((_, 0xc)) => value & !0x10001 == 0,
            _ => false,
        }
    }
}

impl Device for Bank {
    fn name(&self) -> &'static str {
        "input-capture"
    }

    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        self.read_word(address, size).map_or_else(
            || {
                cx.unmodeled();
                0
            },
            u64::from,
        )
    }

    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        if !self.write_word(address, size, value) {
            cx.unmodeled();
        }
    }

    fn pollable(&self, address: u64, size: u8) -> bool {
        self.read_word(address, size).is_some()
    }

    fn save(&self) -> serde_json::Value {
        serde_json::json!({ "control": self.control })
    }

    fn fingerprint(&self) -> Result<serde_json::Value, String> {
        Ok(serde_json::json!({
            "base": self.base,
            "channels": self.channels,
            "control": self.control,
        }))
    }

    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode(self.name(), &(self.base, self.channels, self.control))
    }

    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        let (base, channels, control): (u64, u8, u32) = saved.decode(self.name())?;
        if (base, channels) != (self.base, self.channels)
            || !saved.children().is_empty()
            || !saved.blobs().is_empty()
        {
            return Err("input-capture checkpoint wiring differs".into());
        }
        Self::validate_control(control)
    }

    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        self.validate_checkpoint(saved)?;
        let (_, _, control): (u64, u8, u32) = saved.decode(self.name())?;
        self.restore_control(control)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::{TestHost, read, write};

    const BASE: u64 = 0xfff2f000;

    #[test]
    fn a_disabled_bank_acks_each_channel_and_retains_its_control() {
        let mut bank = Bank::new(BASE, 5).unwrap();
        let mut host = TestHost::new();
        let reset_fingerprint = bank.fingerprint().unwrap();
        for (base, channels) in [(BASE + WINDOW, 5), (BASE, 3)] {
            assert_ne!(
                Bank::new(base, channels).unwrap().fingerprint().unwrap(),
                reset_fingerprint
            );
        }
        for channel in 0..5 {
            let address = BASE + CHANNEL_STRIDE * channel;
            assert_eq!(read(&mut bank, &mut host, address + 0xc), 0);
            write(&mut bank, &mut host, address + 0xc, 0x10001);
            assert_eq!(read(&mut bank, &mut host, address + 0x10), 0);
        }
        write(&mut bank, &mut host, BASE + CONTROL, 0x24);
        let configured_fingerprint = bank.fingerprint().unwrap();
        assert_ne!(configured_fingerprint, reset_fingerprint);
        let checkpoint = bank.checkpoint().unwrap();
        assert!(
            Bank::new(BASE, 3)
                .unwrap()
                .validate_checkpoint(&checkpoint)
                .is_err()
        );
        let mut restored = Bank::new(BASE, 5).unwrap();
        restored.restore_checkpoint(&checkpoint).unwrap();
        assert_eq!(read(&mut restored, &mut host, BASE + CONTROL), 0x24);
        assert_eq!(restored.fingerprint().unwrap(), configured_fingerprint);
        assert_eq!(restored.next_deadline(0), None);
        assert!(host.irqs.is_empty());
    }

    #[test]
    fn active_or_undefined_register_access_refuses() {
        let mut bank = Bank::new(BASE, 5).unwrap();
        let mut host = TestHost::new();
        for (offset, size, word) in [
            (0, 4, 1),
            (TRANSMIT, 4, 0x1234),
            (0x4c, 2, 0),
            (0x4c, 4, 2),
            (0xac, 4, 0),
            (CONTROL, 4, 0x100),
        ] {
            let mut cx = host.cx();
            bank.write(&mut cx, BASE + offset, size, word);
            assert!(cx.is_unmodeled());
        }
        for (offset, size) in [(0x4c, 2), (0x54, 4), (0xac, 4)] {
            let mut cx = host.cx();
            bank.read(&mut cx, BASE + offset, size);
            assert!(cx.is_unmodeled());
        }
    }
}
