//! GFX100S 2.13 serial audio port 1, original wave setup at 0x01298280.
//! Read seeds and format retention are explicit comparison inputs.
use crate::audio_reset::{ADDRESSES, AudioReset, AudioResetConfig};
use fujimod_emulator_devices::{Cx, Device, checkpoint::Checkpoint};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const BASE: u64 = 0xfff78000;
const SIZE_FIELD: u32 = 0x3e0;
const SETUP_FIELD: u32 = 0x7c1f;
const START: u32 = 0x10000;
pub const SETUP_WORDS: [u64; 7] = [
    BASE + 8,
    BASE + 12,
    BASE + 16,
    BASE + 20,
    BASE + 24,
    BASE + 32,
    BASE + 40,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormatAcrossReset {
    Retain,
    ClearWordSize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioPort1SetupConfig {
    pub format_initial: u32,
    /// None leaves the original +0x18 read as a strict boundary.
    pub control_initial: Option<u32>,
    pub format_across_reset: FormatAcrossReset,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioPort1Setup {
    config: AudioPort1SetupConfig,
    format: u32,
    control: Option<u32>,
    reset: AudioReset,
}

impl AudioPort1Setup {
    pub fn new(config: AudioPort1SetupConfig, reset: AudioResetConfig) -> Result<Self, String> {
        Ok(Self {
            format: config.format_initial,
            control: config.control_initial,
            config,
            reset: AudioReset::new(reset)?,
        })
    }

    fn size_encoding(value: u32) -> bool {
        matches!(value & SIZE_FIELD, 0x1e0 | 0x2e0 | 0x3e0)
    }

    fn setup_encoding(value: u32) -> bool {
        // The GFX port-1 wave parent supplies width 1 or 2.
        matches!(value & SETUP_FIELD, 0x40f | 0x417)
    }

    fn admits_format(&self, value: u32) -> bool {
        let changed = value ^ self.format;
        (changed & !SIZE_FIELD == 0 && Self::size_encoding(value))
            || (changed & !SETUP_FIELD == 0 && Self::setup_encoding(value))
    }

    fn checked(&self, other: Self) -> Result<Self, String> {
        let delta = other.format ^ self.config.format_initial;
        let clear = self.config.format_across_reset == FormatAcrossReset::ClearWordSize
            && other.format & SIZE_FIELD == 0;
        let control_ok = other.control == self.config.control_initial
            || other.control == self.config.control_initial.map(|word| word | START);
        if self.config != other.config
            || !control_ok
            || delta & !(SIZE_FIELD | SETUP_FIELD) != 0
            || (delta & SIZE_FIELD != 0 && !Self::size_encoding(other.format) && !clear)
            || (delta & SETUP_FIELD != 0 && !Self::setup_encoding(other.format))
        {
            return Err("Unreachable or differently configured GFX audio setup checkpoint".into());
        }
        self.reset.validate_checkpoint(&other.reset.checkpoint()?)?;
        Ok(other)
    }
}

impl Device for AudioPort1Setup {
    fn name(&self) -> &'static str {
        "gfx100s-audio-port1-setup"
    }

    fn read(&mut self, cx: &mut Cx<'_>, addr: u64, width: u8) -> u64 {
        if ADDRESSES.contains(&addr) {
            return self.reset.read(cx, addr, width);
        }
        if width == 4 {
            if addr == BASE + 12 {
                return self.format.into();
            }
            if addr == BASE + 24 {
                if let Some(value) = self.control {
                    return value.into();
                }
            }
        }
        cx.unsupported(format!(
            "Unsupported GFX port 1 setup read {addr:#x}/{width}"
        ));
        0
    }

    fn write(&mut self, cx: &mut Cx<'_>, addr: u64, width: u8, value: u64) {
        if ADDRESSES.contains(&addr) {
            self.reset.write(cx, addr, width, value);
            if cx.refusal().is_none()
                && addr == BASE + 28
                && self.config.format_across_reset == FormatAcrossReset::ClearWordSize
            {
                self.format &= !SIZE_FIELD;
            }
            return;
        }
        let word = value as u32;
        if width == 4 && u64::from(word) == value {
            match (addr.checked_sub(BASE), word) {
                (Some(8), 0x1000252b)
                | (Some(16), 3)
                | (Some(20), 0)
                | (Some(32), 0x7d3f0f0f)
                | (Some(40), 0x01000000) => return,
                (Some(12), w) if self.admits_format(w) => {
                    self.format = w;
                    return;
                }
                (Some(24), w) if self.control.is_some_and(|old| w == old | START) => {
                    self.control = Some(w);
                    return;
                }
                _ => {}
            }
        }
        cx.unsupported(format!(
            "Unsupported GFX port 1 setup write {addr:#x}/{width}={value:#x}"
        ));
    }

    fn event(&mut self, cx: &mut Cx<'_>, token: u64) {
        self.reset.event(cx, token);
    }
    fn save(&self) -> Value {
        serde_json::json!(self)
    }
    fn restore(&mut self, value: &Value) -> Result<(), String> {
        *self = self.checked(serde_json::from_value(value.clone()).map_err(|e| e.to_string())?)?;
        Ok(())
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode(self.name(), self)
    }
    fn validate_checkpoint(&self, c: &Checkpoint) -> Result<(), String> {
        self.checked(c.decode(self.name())?).map(|_| ())
    }
    fn restore_checkpoint(&mut self, c: &Checkpoint) -> Result<(), String> {
        *self = self.checked(c.decode(self.name())?)?;
        Ok(())
    }
    fn fingerprint(&self) -> Result<Value, String> {
        Ok(self.save())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::recording::RecordingHost;

    fn make(seed: u32, control: Option<u32>, policy: FormatAcrossReset) -> AudioPort1Setup {
        AudioPort1Setup::new(
            AudioPort1SetupConfig {
                format_initial: seed,
                control_initial: control,
                format_across_reset: policy,
            },
            AudioResetConfig {
                delay_ticks: 64,
                never_complete: false,
            },
        )
        .unwrap()
    }
    #[test]
    fn original_writes_and_reset_alternatives_preserve_unrelated_bits() {
        for seed in [0, u32::MAX, 0xa5a55a5a, 0x5a5aa5a5] {
            for policy in [FormatAcrossReset::Retain, FormatAcrossReset::ClearWordSize] {
                for width in [15, 23] {
                    let mut d = make(seed, Some(!seed), policy);
                    let mut h = RecordingHost::default();
                    let mut cx = Cx::new(&mut h, 3, 0, 0);
                    assert_eq!(d.read(&mut cx, BASE + 12, 4), u64::from(seed));
                    for bits in [15, 23, 31] {
                        d.write(
                            &mut cx,
                            BASE + 12,
                            4,
                            u64::from(seed & !SIZE_FIELD | bits << 5),
                        );
                    }
                    d.write(&mut cx, ADDRESSES[0], 4, 1);
                    assert_eq!(d.format, seed | SIZE_FIELD); // port 0 reset is independent
                    d.write(&mut cx, ADDRESSES[1], 4, 1);
                    assert_eq!(d.read(&mut cx, ADDRESSES[1], 4), 1);
                    assert!(cx.refusal().is_none());
                    h.now = 64;
                    let mut cx = Cx::new(&mut h, 3, 0, 0);
                    d.event(&mut cx, 3);
                    assert_eq!(d.read(&mut cx, ADDRESSES[1], 4), 0);
                    assert_eq!(d.read(&mut cx, ADDRESSES[0], 4), 1);
                    let after = if policy == FormatAcrossReset::Retain {
                        seed | SIZE_FIELD
                    } else {
                        seed & !SIZE_FIELD
                    };
                    assert_eq!(d.read(&mut cx, BASE + 12, 4), u64::from(after));
                    let next = (after & !SETUP_FIELD) | 0x400 | width;
                    for (off, v) in [
                        (8, 0x1000252b),
                        (12, next),
                        (16, 3),
                        (20, 0),
                        (32, 0x7d3f0f0f),
                        (40, 0x01000000),
                    ] {
                        d.write(&mut cx, BASE + off, 4, v.into());
                    }
                    assert_eq!(d.read(&mut cx, BASE + 12, 4), u64::from(next));
                    assert_eq!(d.read(&mut cx, BASE + 24, 4), u64::from(!seed));
                    d.write(&mut cx, BASE + 24, 4, (!seed | START).into());
                    assert_eq!(d.read(&mut cx, BASE + 24, 4), u64::from(!seed | START));
                    assert!(cx.refusal().is_none());
                    assert_eq!(h.events.len(), 2); // exactly the two delegated reset commands
                    assert!(h.irqs.is_empty() && h.core_irqs.is_empty());
                }
            }
        }
    }

    #[test]
    fn wrong_width_direction_literals_and_neighbor_words_refuse_without_mutation() {
        let mut d = make(0, Some(0), FormatAcrossReset::Retain);
        let initial = d.save();
        let mut h = RecordingHost::default();
        for (off, v) in [
            (8, 0x1000254b),
            (12, 0x7e0),
            (12, 0x41f),
            (12, 0x407),
            (12, 0xf00),
            (16, 4),
            (20, 1),
            (24, 0x01010000),
            (24, 0),
            (28, 2),
            (32, 0x7d3d0f0f),
            (40, 0x01000100),
        ] {
            let mut cx = Cx::new(&mut h, 3, 0, 0);
            d.write(&mut cx, BASE + off, 4, v);
            assert!(cx.refusal().is_some());
        }
        for a in SETUP_WORDS.into_iter().chain([ADDRESSES[1]]) {
            for width in [1, 2, 3, 8] {
                let mut cx = Cx::new(&mut h, 3, 0, 0);
                d.read(&mut cx, a, width);
                assert!(cx.refusal().is_some());
                let mut cx = Cx::new(&mut h, 3, 0, 0);
                d.write(&mut cx, a, width, 0);
                assert!(cx.refusal().is_some());
            }
            let mut cx = Cx::new(&mut h, 3, 0, 0);
            d.write(&mut cx, a, 4, 1 << 32);
            assert!(cx.refusal().is_some());
        }
        for a in [BASE + 4, BASE + 9, BASE + 0x24, BASE + 0x2c, 0xfff4f00c] {
            let mut cx = Cx::new(&mut h, 3, 0, 0);
            d.read(&mut cx, a, 4);
            assert!(cx.refusal().is_some());
            let mut cx = Cx::new(&mut h, 3, 0, 0);
            d.write(&mut cx, a, 4, 0);
            assert!(cx.refusal().is_some());
        }
        for off in [8, 16, 20, 32, 40] {
            let mut cx = Cx::new(&mut h, 3, 0, 0);
            d.read(&mut cx, BASE + off, 4);
            assert!(cx.refusal().is_some());
        }
        assert_eq!(d.save(), initial);
        assert!(h.events.is_empty() && h.irqs.is_empty() && h.core_irqs.is_empty());
    }

    #[test]
    fn unknown_control_and_failed_reset_remain_strict() {
        let mut d = make(SIZE_FIELD, None, FormatAcrossReset::ClearWordSize);
        let initial = d.save();
        let mut h = RecordingHost::default();
        let mut cx = Cx::new(&mut h, 3, 0, 0);
        d.read(&mut cx, BASE + 24, 4);
        assert!(cx.refusal().is_some());
        let mut cx = Cx::new(&mut h, 3, 0, 0);
        d.write(&mut cx, BASE + 24, 4, START.into());
        assert!(cx.refusal().is_some());
        h.now = u64::MAX;
        let mut cx = Cx::new(&mut h, 3, 0, 0);
        d.write(&mut cx, ADDRESSES[1], 4, 1);
        assert!(cx.refusal().is_some());
        assert!(!cx.is_unmodeled());
        assert_eq!(d.save(), initial);
    }

    #[test]
    fn snapshots_validate_both_devices_and_inputs_atomically() {
        let mut d = make(0, Some(8), FormatAcrossReset::Retain);
        let mut h = RecordingHost::default();
        let mut cx = Cx::new(&mut h, 3, 0, 0);
        d.write(&mut cx, BASE + 12, 4, 0x3e0);
        d.write(&mut cx, BASE + 12, 4, 0x7f7);
        d.write(&mut cx, BASE + 24, 4, 0x10008);
        d.write(&mut cx, BASE + 28, 4, 1);
        assert!(cx.refusal().is_none());
        let checkpoint = d.checkpoint().unwrap();
        let mut other = make(0, Some(8), FormatAcrossReset::Retain);
        other.restore_checkpoint(&checkpoint).unwrap();
        assert_eq!(d.save(), other.save());
        assert!(
            make(0, Some(8), FormatAcrossReset::ClearWordSize)
                .validate_checkpoint(&checkpoint)
                .is_err()
        );
        for (field, v) in [("format", 0x8000), ("format", 0x407), ("control", 9)] {
            let mut bad = d.save();
            bad[field] = serde_json::json!(v);
            assert!(other.restore(&bad).is_err());
        }
        let mut bad = d.save();
        bad["reset"]["config"]["delay_ticks"] = serde_json::json!(65);
        assert!(other.restore(&bad).is_err());
        assert_eq!(d.save(), other.save());
    }
}
