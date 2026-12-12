//! BLE file representation, separate from transfer framing and its wire checksum.
use crate::Error;
use flate2::{Compression, Decompress, FlushDecompress, Status, write::ZlibEncoder};
use std::io::Write;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferFormat {
    Plain,
    Zlib,
}
#[derive(Debug, Clone, Copy)]
pub struct PayloadLimits {
    pub wire_bytes: usize,
    pub expanded_bytes: usize,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedPayload {
    pub data: Vec<u8>,
    pub format: TransferFormat,
}
/// Detect the RFC 1950 header used in public X100VI captures. Dictionary streams
/// are recognized as zlib, then rejected explicitly rather than treated as plain.
pub fn detect_format(wire: &[u8]) -> TransferFormat {
    if wire.len() >= 2
        && wire[0] & 15 == 8
        && wire[0] >> 4 <= 7
        && u16::from_be_bytes([wire[0], wire[1]]).is_multiple_of(31)
    {
        TransferFormat::Zlib
    } else {
        TransferFormat::Plain
    }
}
/// `reported_size` is the expanded download size, not the wire-byte count.
/// With `format=None`, detect a valid zlib header; explicit formats are useful
/// when a caller already knows the body/firmware's transport representation.
pub fn decode_payload(
    wire: &[u8],
    reported_size: Option<usize>,
    format: Option<TransferFormat>,
    limits: PayloadLimits,
) -> Result<DecodedPayload, Error> {
    if wire.is_empty() {
        return Err(Error::Malformed("empty settings payload"));
    }
    if wire.len() > limits.wire_bytes || reported_size.is_some_and(|n| n > limits.expanded_bytes) {
        return Err(Error::Limit);
    }
    let format = format.unwrap_or_else(|| detect_format(wire));
    let data = match format {
        TransferFormat::Plain => {
            if wire.len() > limits.expanded_bytes {
                return Err(Error::Limit);
            }
            wire.to_vec()
        }
        TransferFormat::Zlib => {
            if detect_format(wire) != TransferFormat::Zlib {
                return Err(Error::Malformed("zlib header"));
            }
            if wire[1] & 0x20 != 0 {
                return Err(Error::Unsupported);
            }
            let mut decoder = Decompress::new(true);
            let mut data = Vec::new();
            loop {
                let mut output = [0u8; 8192];
                let before_in = decoder.total_in();
                let before_out = decoder.total_out();
                let status = decoder
                    .decompress(
                        &wire[before_in as usize..],
                        &mut output,
                        FlushDecompress::None,
                    )
                    .map_err(|_| Error::Malformed("damaged zlib stream"))?;
                let produced = (decoder.total_out() - before_out) as usize;
                if data
                    .len()
                    .checked_add(produced)
                    .is_none_or(|n| n > limits.expanded_bytes)
                {
                    return Err(Error::Limit);
                }
                data.extend_from_slice(&output[..produced]);
                if status == Status::StreamEnd {
                    if decoder.total_in() != wire.len() as u64 {
                        return Err(Error::Malformed("trailing zlib data"));
                    }
                    break;
                }
                if decoder.total_in() == before_in && produced == 0 {
                    return Err(Error::Malformed("incomplete zlib stream"));
                }
            }
            data
        }
    };
    if reported_size.is_some_and(|n| n != data.len()) {
        return Err(Error::Malformed("expanded file size mismatch"));
    }
    Ok(DecodedPayload { data, format })
}
/// Encode an edited expanded file using the explicitly selected format. Zlib
/// output uses the public X100VI 78 9C / level-6 representation. This establishes
/// valid framing, not acceptance of changed settings by an arbitrary camera.
/// For an unchanged backup, restore its original wire bytes instead.
pub fn encode_payload(
    data: &[u8],
    format: TransferFormat,
    limits: PayloadLimits,
) -> Result<Vec<u8>, Error> {
    if data.is_empty() {
        return Err(Error::Invalid("empty settings payload"));
    }
    if data.len() > limits.expanded_bytes {
        return Err(Error::Limit);
    }
    let wire = match format {
        TransferFormat::Plain => {
            if data.len() > limits.wire_bytes {
                return Err(Error::Limit);
            }
            data.to_vec()
        }
        TransferFormat::Zlib => {
            let writer = BoundedWriter {
                data: Vec::new(),
                limit: limits.wire_bytes,
            };
            let mut encoder = ZlibEncoder::new(writer, Compression::new(6));
            encoder.write_all(data).map_err(|_| Error::Limit)?;
            let wire = encoder.finish().map_err(|_| Error::Limit)?.data;
            if !wire.starts_with(&[0x78, 0x9c]) {
                return Err(Error::Unsupported);
            }
            wire
        }
    };
    // Validate the produced stream with exact input consumption and size checks.
    let decoded = decode_payload(&wire, Some(data.len()), Some(format), limits)?;
    if decoded.data != data {
        return Err(Error::Malformed("compression round-trip"));
    }
    Ok(wire)
}
struct BoundedWriter {
    data: Vec<u8>,
    limit: usize,
}
impl Write for BoundedWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self
            .data
            .len()
            .checked_add(bytes.len())
            .is_none_or(|n| n > self.limit)
        {
            return Err(std::io::Error::other("compressed payload exceeds limit"));
        }
        self.data.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
