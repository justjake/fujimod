//! Four-byte operating requests accepted by the original GFX100S 2.13 camera link.
use serde::{Deserialize, Serialize};

/// Values offered to the operating-command formatter by the companion's original workers.
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Readback {
    pub initialized: bool,
    pub axes: [u16; 2],
    // Original group-7 reads at 0x4011431C, 0x40114318, 0x40114320, in that order.
    #[serde(default)]
    pub group7_sources: [u32; 3],
}
impl Default for Readback {
    fn default() -> Self {
        // The stock cold initializer sets 0x2000d310. The original loader clears auxiliary data RAM.
        Self {
            initialized: true,
            axes: [0; 2],
            group7_sources: [0; 3],
        }
    }
}

impl Readback {
    pub(super) fn sample_group7(self) -> [u32; 2] {
        // For the registered cold profile the original shift getter (0x1C02) returns 12.
        let [first, second, third] = self.group7_sources.map(|raw| (raw >> 12) & 0xffff);
        [(first << 16) | second, third << 16]
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(super) enum Request {
    Set(u32),
    Status,
    Axis(u8),
    SecondaryRead,
    Group7(u8),
}

impl Request {
    pub(super) fn parse(fields: u32) -> Option<Self> {
        match fields {
            // Type 80 parameters 1 and 2 select different original task-1 payloads.
            0x0001_2000 | 0x0002_2000 | 0x0000_3fc0 | 0x0002_2a00 | 0x8000_2c40 | 0x0000_21c0
            | 0x0020_2a40 | 0x0024_2a40 => Some(Self::Set(fields)),
            0x0000_0a40 => Some(Self::Status),
            0x0000_0a80 | 0x0001_0a80 => Some(Self::Axis((fields >> 16) as u8)),
            0x008b_4680 => Some(Self::SecondaryRead),
            0x001c_4880 | 0x001d_4880 | 0x001e_4880 => Some(Self::Group7(((fields >> 16) - 0x1c) as u8)),
            _ => None,
        }
    }
    pub(super) fn valid(self) -> bool {
        match self {
            Self::Set(fields) => matches!(Self::parse(fields), Some(Self::Set(_))),
            Self::Axis(selector) => selector <= 1,
            Self::Group7(selector) => selector <= 2,
            _ => true,
        }
    }
    pub(super) fn kind(self) -> u32 {
        match self {
            Self::Set(fields) => fields & 0xffc0,
            Self::Status => 0x0a40,
            Self::Axis(_) => 0x0a80,
            Self::SecondaryRead => 0x4680,
            Self::Group7(_) => 0x4880,
        }
    }
    pub(super) fn response(
        self,
        readback: Readback,
        secondary: Option<u16>,
        group7_sample: Option<[u32; 2]>,
    ) -> Result<u32, String> {
        let value = match self {
            Self::Set(fields) => fields >> 16,
            // The original cold initializer writes one to its status flag, giving bit 9.
            Self::Status => u32::from(readback.initialized) << 9,
            // Original loaded-idle auxiliary RAM yields zero on the two qualified selectors.
            Self::Axis(i @ 0..=1) => u32::from(readback.axes[usize::from(i)]),
            Self::Axis(_) => return Err("unsupported GFX100S measurement selector".into()),
            Self::Group7(i @ 0..=2) => {
                // The declared loader clears the original sample RAM before the first ACK.
                let sample = group7_sample.unwrap_or([0; 2]);
                match i { 0 => sample[0] >> 16, 1 => sample[0] & 0xffff, _ => sample[1] >> 16 }
            }
            Self::Group7(_) => return Err("unsupported GFX100S group-7 selector".into()),
            Self::SecondaryRead => {
                u32::from(secondary.ok_or("GFX100S secondary result is pending")?)
            }
        };
        Ok((value << 16) | self.kind())
    }
}
