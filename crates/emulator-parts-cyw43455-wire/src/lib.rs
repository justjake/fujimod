//! Ordinary, unaggregated SDPCM and BDC Ethernet framing.
//!
//! Protocol facts independently implemented from Linux v6.18:
//! <https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/sdio.c#L1329-L1512>
//! <https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/bcdc.c#L25-L76>
//! <https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/bcdc.c#L280-L330>
//!
//! Decoders borrow packet contents. Encoders validate before modifying output.
//! Queue limits, transport padding, checksum execution, and interface policy
//! belong to the caller. Firmware signals and aggregation are unsupported.
use std::fmt;

pub mod ccmp;
pub mod data;
pub mod event;
pub mod management;
pub mod rsn;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Control,
    Event,
    Data,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SdpcmHeader {
    pub sequence: u8,
    pub channel: Channel,
    /// Next-frame length hint in units of 16 bytes, not the current length.
    pub next_length_units: u8,
    pub flow_control: u8,
    pub transmit_window: u8,
}
#[derive(Clone, PartialEq, Eq)]
pub struct SdpcmFrame<'a> {
    pub header: SdpcmHeader,
    pub padding: &'a [u8],
    pub payload: &'a [u8],
}

impl fmt::Debug for SdpcmFrame<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SdpcmFrame")
            .field("header", &self.header)
            .field("padding_bytes", &self.padding.len())
            .field("payload_bytes", &self.payload.len())
            .finish()
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BdcHeader {
    pub priority: u8,
    pub interface: u8,
    pub checksum_verified: bool,
    pub checksum_requested: bool,
}
#[derive(Clone, PartialEq, Eq)]
pub struct BdcEthernet<'a> {
    pub header: BdcHeader,
    pub ethernet: &'a [u8],
}

impl fmt::Debug for BdcEthernet<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BdcEthernet")
            .field("header", &self.header)
            .field("ethernet_bytes", &self.ethernet.len())
            .finish()
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeError {
    Truncated,
    InvalidLength,
    InvalidLengthComplement,
    InvalidOffset,
    UnsupportedChannel(u8),
    UnsupportedFlags,
    UnsupportedVersion(u8),
    UnsupportedFirmwareSignals,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("truncated frame"),
            Self::InvalidLength => f.write_str("invalid frame length"),
            Self::InvalidLengthComplement => f.write_str("invalid SDPCM length complement"),
            Self::InvalidOffset => f.write_str("invalid SDPCM payload offset"),
            Self::UnsupportedChannel(n) => write!(f, "unsupported SDPCM channel {n}"),
            Self::UnsupportedFlags => f.write_str("unsupported frame flags or reserved fields"),
            Self::UnsupportedVersion(n) => write!(f, "unsupported BDC version {n}"),
            Self::UnsupportedFirmwareSignals => f.write_str("BDC firmware signals unsupported"),
        }
    }
}
impl std::error::Error for DecodeError {}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncodeError {
    InvalidLength,
    InvalidOffset,
    InvalidPriority,
    InvalidInterface,
    OutputTooSmall,
}
impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidLength => "invalid frame length",
            Self::InvalidOffset => "invalid SDPCM payload offset",
            Self::InvalidPriority => "BDC priority must be at most 7",
            Self::InvalidInterface => "BDC interface must be at most 15",
            Self::OutputTooSmall => "output buffer too small",
        })
    }
}
impl std::error::Error for EncodeError {}

/// Returns the logical frame length, excluding trailing SDIO transfer padding.
/// `None` denotes a four-byte all-zero no-frame sentinel, not an incomplete read.
pub fn decode_sdpcm(input: &[u8]) -> Result<Option<(SdpcmFrame<'_>, usize)>, DecodeError> {
    if input.len() < 4 {
        return Err(DecodeError::Truncated);
    }
    let len = u16::from_le_bytes([input[0], input[1]]);
    let complement = u16::from_le_bytes([input[2], input[3]]);
    if len == 0 && complement == 0 {
        return Ok(None);
    }
    if len ^ complement != u16::MAX {
        return Err(DecodeError::InvalidLengthComplement);
    }
    let len = usize::from(len);
    if len < 12 {
        return Err(DecodeError::InvalidLength);
    }
    if input.len() < len {
        return Err(DecodeError::Truncated);
    }
    if input[5] & 0xf0 != 0 || input[10] != 0 || input[11] != 0 {
        return Err(DecodeError::UnsupportedFlags);
    }
    let channel = match input[5] {
        0 => Channel::Control,
        1 => Channel::Event,
        2 => Channel::Data,
        n => return Err(DecodeError::UnsupportedChannel(n)),
    };
    let offset = usize::from(input[7]);
    if !(12..=len).contains(&offset) {
        return Err(DecodeError::InvalidOffset);
    }
    Ok(Some((
        SdpcmFrame {
            header: SdpcmHeader {
                sequence: input[4],
                channel,
                next_length_units: input[6],
                flow_control: input[8],
                transmit_window: input[9],
            },
            padding: &input[12..offset],
            payload: &input[offset..len],
        },
        len,
    )))
}

pub fn encode_sdpcm(
    header: SdpcmHeader,
    padding: &[u8],
    payload: &[u8],
    output: &mut [u8],
) -> Result<usize, EncodeError> {
    let offset = 12usize
        .checked_add(padding.len())
        .filter(|n| *n <= 255)
        .ok_or(EncodeError::InvalidOffset)?;
    let len = offset
        .checked_add(payload.len())
        .filter(|n| *n <= usize::from(u16::MAX))
        .ok_or(EncodeError::InvalidLength)?;
    if output.len() < len {
        return Err(EncodeError::OutputTooSmall);
    }
    output[..2].copy_from_slice(&(len as u16).to_le_bytes());
    output[2..4].copy_from_slice(&(!(len as u16)).to_le_bytes());
    output[4..12].copy_from_slice(&[
        header.sequence,
        match header.channel {
            Channel::Control => 0,
            Channel::Event => 1,
            Channel::Data => 2,
        },
        header.next_length_units,
        offset as u8,
        header.flow_control,
        header.transmit_window,
        0,
        0,
    ]);
    output[12..offset].copy_from_slice(padding);
    output[offset..len].copy_from_slice(payload);
    Ok(len)
}

/// Parses only ordinary Ethernet packets without firmware signal extensions.
/// Checksum flags are metadata and do not perform or verify checksums.
pub fn decode_bdc(input: &[u8]) -> Result<BdcEthernet<'_>, DecodeError> {
    if input.len() < 4 {
        return Err(DecodeError::Truncated);
    }
    if input[0] >> 4 != 2 {
        return Err(DecodeError::UnsupportedVersion(input[0] >> 4));
    }
    if input[0] & 3 != 0 || input[1] & !7 != 0 || input[2] & !15 != 0 {
        return Err(DecodeError::UnsupportedFlags);
    }
    if input[3] != 0 {
        return Err(DecodeError::UnsupportedFirmwareSignals);
    }
    if input.len() < 18 {
        return Err(DecodeError::InvalidLength);
    }
    Ok(BdcEthernet {
        header: BdcHeader {
            priority: input[1],
            interface: input[2],
            checksum_verified: input[0] & 4 != 0,
            checksum_requested: input[0] & 8 != 0,
        },
        ethernet: &input[4..],
    })
}

pub fn encode_bdc(
    header: BdcHeader,
    ethernet: &[u8],
    output: &mut [u8],
) -> Result<usize, EncodeError> {
    if header.priority > 7 {
        return Err(EncodeError::InvalidPriority);
    }
    if header.interface > 15 {
        return Err(EncodeError::InvalidInterface);
    }
    if ethernet.len() < 14 {
        return Err(EncodeError::InvalidLength);
    }
    let len = ethernet
        .len()
        .checked_add(4)
        .ok_or(EncodeError::InvalidLength)?;
    if output.len() < len {
        return Err(EncodeError::OutputTooSmall);
    }
    output[..4].copy_from_slice(&[
        0x20 | (u8::from(header.checksum_verified) << 2)
            | (u8::from(header.checksum_requested) << 3),
        header.priority,
        header.interface,
        0,
    ]);
    output[4..len].copy_from_slice(ethernet);
    Ok(len)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn header() -> SdpcmHeader {
        SdpcmHeader {
            sequence: 255,
            channel: Channel::Data,
            next_length_units: 2,
            flow_control: 3,
            transmit_window: 7,
        }
    }
    fn bdc() -> BdcHeader {
        BdcHeader {
            priority: 7,
            interface: 15,
            checksum_verified: true,
            checksum_requested: false,
        }
    }
    #[test]
    fn sdpcm_golden_and_transfer_padding() {
        let mut out = [0xaa; 32];
        assert_eq!(encode_sdpcm(header(), &[9], &[1, 2], &mut out), Ok(15));
        assert_eq!(
            &out[..15],
            &[15, 0, 240, 255, 255, 2, 2, 13, 3, 7, 0, 0, 9, 1, 2]
        );
        let (frame, consumed) = decode_sdpcm(&out).unwrap().unwrap();
        assert_eq!(consumed, 15);
        assert_eq!(frame.header, header());
        assert_eq!(frame.padding, [9]);
        assert_eq!(frame.payload, [1, 2]);
        assert!(out[15..].iter().all(|b| *b == 0xaa));
        assert_eq!(decode_sdpcm(&[0; 4]), Ok(None));
        assert_eq!(decode_sdpcm(&[0; 3]), Err(DecodeError::Truncated));
    }
    #[test]
    fn sdpcm_rejects_malformed_and_extensions() {
        let mut out = [0; 12];
        encode_sdpcm(header(), &[], &[], &mut out).unwrap();
        for len in 4..12 {
            assert_eq!(decode_sdpcm(&out[..len]), Err(DecodeError::Truncated));
        }
        for (index, value, expected) in [
            (2, 0, DecodeError::InvalidLengthComplement),
            (5, 3, DecodeError::UnsupportedChannel(3)),
            (5, 15, DecodeError::UnsupportedChannel(15)),
            (5, 0x82, DecodeError::UnsupportedFlags),
            (10, 1, DecodeError::UnsupportedFlags),
            (11, 1, DecodeError::UnsupportedFlags),
            (7, 11, DecodeError::InvalidOffset),
            (7, 13, DecodeError::InvalidOffset),
        ] {
            let mut bad = out;
            bad[index] = value;
            assert_eq!(decode_sdpcm(&bad), Err(expected));
        }
        assert_eq!(
            decode_sdpcm(&[3, 0, 252, 255]),
            Err(DecodeError::InvalidLength)
        );
    }
    #[test]
    fn sdpcm_boundaries_and_atomic_encoding() {
        let mut out = vec![0; 65535];
        for channel in [Channel::Control, Channel::Event, Channel::Data] {
            let h = SdpcmHeader {
                channel,
                ..header()
            };
            encode_sdpcm(h, &[0; 243], &vec![1; 65280], &mut out).unwrap();
            let (frame, len) = decode_sdpcm(&out).unwrap().unwrap();
            assert_eq!(len, 65535);
            assert_eq!(frame.header, h);
        }
        let before = out.clone();
        assert_eq!(
            encode_sdpcm(header(), &[0; 244], &[], &mut out),
            Err(EncodeError::InvalidOffset)
        );
        assert_eq!(
            encode_sdpcm(header(), &[], &vec![0; 65524], &mut out),
            Err(EncodeError::InvalidLength)
        );
        assert_eq!(out, before);
        let mut small = [0xaa; 11];
        assert_eq!(
            encode_sdpcm(header(), &[], &[], &mut small),
            Err(EncodeError::OutputTooSmall)
        );
        assert_eq!(small, [0xaa; 11]);
    }
    #[test]
    fn bdc_golden_and_rejections() {
        let ethernet = [0x55; 14];
        let mut out = [0; 18];
        assert_eq!(encode_bdc(bdc(), &ethernet, &mut out), Ok(18));
        assert_eq!(&out[..4], &[0x24, 7, 15, 0]);
        let frame = decode_bdc(&out).unwrap();
        assert_eq!(frame.header, bdc());
        assert_eq!(frame.ethernet, ethernet);
        for (index, value, expected) in [
            (0, 0x10, DecodeError::UnsupportedVersion(1)),
            (0, 0x21, DecodeError::UnsupportedFlags),
            (1, 8, DecodeError::UnsupportedFlags),
            (2, 16, DecodeError::UnsupportedFlags),
            (3, 1, DecodeError::UnsupportedFirmwareSignals),
        ] {
            let mut bad = out;
            bad[index] = value;
            assert_eq!(decode_bdc(&bad), Err(expected));
        }
        assert_eq!(decode_bdc(&out[..3]), Err(DecodeError::Truncated));
        assert_eq!(decode_bdc(&out[..17]), Err(DecodeError::InvalidLength));
        for verified in [false, true] {
            for requested in [false, true] {
                let h = BdcHeader {
                    checksum_verified: verified,
                    checksum_requested: requested,
                    ..bdc()
                };
                encode_bdc(h, &ethernet, &mut out).unwrap();
                assert_eq!(decode_bdc(&out).unwrap().header, h);
            }
        }
    }
    #[test]
    fn bdc_encoding_failures_are_atomic() {
        let mut out = [0xaa; 18];
        for (h, bytes, expected) in [
            (
                BdcHeader {
                    priority: 8,
                    ..bdc()
                },
                14,
                EncodeError::InvalidPriority,
            ),
            (
                BdcHeader {
                    interface: 16,
                    ..bdc()
                },
                14,
                EncodeError::InvalidInterface,
            ),
            (bdc(), 13, EncodeError::InvalidLength),
            (bdc(), 15, EncodeError::OutputTooSmall),
        ] {
            assert_eq!(encode_bdc(h, &vec![0; bytes], &mut out), Err(expected));
            assert_eq!(out, [0xaa; 18]);
        }
    }
}
