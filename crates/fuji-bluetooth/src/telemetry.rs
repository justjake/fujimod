//! Offline decoding of publicly documented activity and vitals payloads.
use crate::{Error, PayloadLimits};
use flate2::bufread::GzDecoder;
use serde_json::{Map, Value};
use std::io::Read;

/// Decode exactly one gzip activity file, checking its CRC and uncompressed size.
/// Retrieval commands and activity-record schemas are not inferred here. The
/// returned UTF-8 text retains record order, quoting and unknown fields verbatim.
pub fn decode_activity(wire: &[u8], limits: PayloadLimits) -> Result<String, Error> {
    if wire.len() > limits.wire_bytes {
        return Err(Error::Limit);
    }
    let mut decoder = GzDecoder::new(wire);
    let mut data = Vec::new();
    loop {
        let mut buffer = [0u8; 8192];
        let count = decoder
            .read(&mut buffer)
            .map_err(|_| Error::Malformed("damaged gzip activity payload"))?;
        if count == 0 {
            break;
        }
        if data
            .len()
            .checked_add(count)
            .is_none_or(|n| n > limits.expanded_bytes)
        {
            return Err(Error::Limit);
        }
        data.extend_from_slice(&buffer[..count]);
    }
    // bufread's single-member decoder preserves all unconsumed input.
    if !decoder.into_inner().is_empty() {
        return Err(Error::Malformed("trailing gzip activity data"));
    }
    String::from_utf8(data).map_err(|_| Error::Malformed("activity UTF-8"))
}

/// A vitals JSON object. Unknown fields and nested values remain available;
/// camera generations need not expose the same set of counters. Deliberately
/// omits Debug because the object can include a body serial number.
#[derive(Clone, PartialEq)]
pub struct Vitals {
    fields: Map<String, Value>,
}
impl Vitals {
    /// Parse an expanded JSON file with an explicit input-byte bound. serde_json's
    /// default nesting limit remains enabled. No compression wrapper is assumed.
    pub fn parse(data: &[u8], max_bytes: usize) -> Result<Self, Error> {
        if data.len() > max_bytes {
            return Err(Error::Limit);
        }
        let value: Value =
            serde_json::from_slice(data).map_err(|_| Error::Malformed("vitals JSON"))?;
        let Value::Object(fields) = value else {
            return Err(Error::Malformed("vitals must be a JSON object"));
        };
        Ok(Self { fields })
    }
    pub fn fields(&self) -> &Map<String, Value> {
        &self.fields
    }
    /// Access a counter without truncating floats, negative values or overflow.
    /// Missing fields are distinct from malformed counter values.
    pub fn counter(&self, name: &str) -> Result<Option<u64>, Error> {
        self.fields
            .get(name)
            .map(|value| {
                value.as_u64().ok_or(Error::Malformed(
                    "vitals counter must be an unsigned integer",
                ))
            })
            .transpose()
    }
}
