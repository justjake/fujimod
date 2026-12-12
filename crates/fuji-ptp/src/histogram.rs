//! Camera-produced live histograms. Channel color assignments are unverified.
//! Wire evidence: mikefsq/ptp, commit
//! 0fe3c68516f8c0fe89c963437bbc385d68620b25, fuji/settings.go (MIT).
use fujimod_ptp::{Error, GET_DEVICE_PROP_VALUE, Result, Session, Transport};

pub const PROPERTY: u16 = 0xd22f;
pub const CHANNELS: usize = 4;
pub const BINS: usize = 256;
pub const PAYLOAD_BYTES: usize = CHANNELS * BINS * 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Histogram {
    channels: [[u32; BINS]; CHANNELS],
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChannelDiagnostics {
    /// Zero-based channel number; no color or luminance assignment is implied.
    pub channel: usize,
    pub samples: u64,
    pub lowest_bin: u32,
    pub highest_bin: u32,
    /// None for an empty channel; zero is a measured fraction, not missing data.
    pub lowest_fraction: Option<f64>,
    pub highest_fraction: Option<f64>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Diagnostics {
    pub channels: [ChannelDiagnostics; CHANNELS],
    /// An observation for sanity checking, not a condition for successful parsing.
    pub equal_totals: bool,
}
impl Histogram {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != PAYLOAD_BYTES {
            return Err(Error::Protocol(format!(
                "histogram has {} bytes; expected {PAYLOAD_BYTES}",
                bytes.len()
            )));
        }
        let mut channels = [[0; BINS]; CHANNELS];
        for (bin, raw) in channels.iter_mut().flatten().zip(bytes.as_chunks::<4>().0) {
            *bin = u32::from_le_bytes(*raw);
        }
        Ok(Self { channels })
    }
    /// Indexed by zero-based channel number, then increasing intensity bin.
    pub fn channels(&self) -> &[[u32; BINS]; CHANNELS] {
        &self.channels
    }
    pub fn diagnostics(&self) -> Diagnostics {
        let channels = std::array::from_fn(|channel| {
            let bins = &self.channels[channel];
            let samples = bins.iter().map(|&n| u64::from(n)).sum();
            let fraction = |n| {
                if samples == 0 {
                    None
                } else {
                    Some(f64::from(n) / samples as f64)
                }
            };
            ChannelDiagnostics {
                channel,
                samples,
                lowest_bin: bins[0],
                highest_bin: bins[BINS - 1],
                lowest_fraction: fraction(bins[0]),
                highest_fraction: fraction(bins[BINS - 1]),
            }
        });
        let equal_totals = channels.iter().all(|c| c.samples == channels[0].samples);
        Diagnostics {
            channels,
            equal_totals,
        }
    }
}
/// One direct property-value transaction. The observed descriptor uses undefined
/// data type, so descriptor-based scalar reads cannot substitute for this blob.
/// Call only in an already established tether session; no mode changes or polling.
pub async fn read<T: Transport>(session: &mut Session<T>) -> Result<Histogram> {
    let reply = session
        .call(GET_DEVICE_PROP_VALUE, &[PROPERTY.into()], None)
        .await?;
    if !reply.params.is_empty() {
        return Err(Error::Protocol(
            "histogram reply has unexpected parameters".into(),
        ));
    }
    Histogram::decode(&reply.data)
}
