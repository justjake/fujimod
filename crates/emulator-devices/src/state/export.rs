//! Lossless diagnostic JSON with large scalar buffers stored by the caller.
//! This is an artifact format, independent of device checkpoints and execution.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const INLINE_BYTES: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Encoding {
    /// One byte per JSON integer, all in 0..=255.
    U8,
    /// A UTF-8 JSON string, without JSON quoting.
    Utf8,
    /// A CBOR array preserving JSON numbers, booleans and nulls.
    Cbor,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reference {
    /// Relative to the JSON artifact's directory.
    pub path: String,
    pub offset: u64,
    pub length: usize,
    pub encoding: Encoding,
}

/// The caller owns storage and its lifetime. A device only publishes bytes.
pub trait Sink {
    fn store(&mut self, encoding: Encoding, bytes: &[u8]) -> Result<Reference, String>;
}

fn stored(sink: &mut dyn Sink, encoding: Encoding, bytes: &[u8]) -> Result<Value, String> {
    Ok(json!({"$binary": sink.store(encoding, bytes)?}))
}

/// Export a known byte buffer without first allocating JSON numbers for it.
pub fn bytes(sink: &mut dyn Sink, bytes: &[u8]) -> Result<Value, String> {
    if bytes.len() <= INLINE_BYTES {
        Ok(json!(bytes))
    } else {
        stored(sink, Encoding::U8, bytes)
    }
}

/// Compact legacy diagnostic values. Arrays remain arrays on expansion, even
/// when they describe registers rather than a byte buffer. No integer is
/// truncated. Long strings also move out so hex/base64 data cannot bypass the
/// limit; ordinary short metadata remains readable in JSON.
pub fn compact(value: Value, sink: &mut dyn Sink) -> Result<Value, String> {
    match value {
        Value::String(text) if text.len() > INLINE_BYTES => {
            stored(sink, Encoding::Utf8, text.as_bytes())
        }
        Value::Array(values) if !values.is_empty() && values.iter().all(numeric_tree) => {
            if values.iter().all(|v| v.as_u64().is_some_and(|n| n <= 255)) {
                if values.len() <= INLINE_BYTES {
                    return Ok(Value::Array(values));
                }
                let data: Vec<_> = values.iter().map(|v| v.as_u64().unwrap() as u8).collect();
                return stored(sink, Encoding::U8, &data);
            }
            let mut encoded = Vec::new();
            ciborium::into_writer(&values, &mut encoded).map_err(|error| error.to_string())?;
            if encoded.len() > INLINE_BYTES {
                stored(sink, Encoding::Cbor, &encoded)
            } else {
                Ok(Value::Array(values))
            }
        }
        Value::Array(values) => values.into_iter().map(|v| compact(v, sink)).collect(),
        Value::Object(values) => {
            if let Some(reference) = values.get("$binary") {
                if values.len() != 1 {
                    return Err("$binary is reserved for diagnostic references".into());
                }
                serde_json::from_value::<Reference>(reference.clone())
                    .map_err(|error| format!("diagnostic reference: {error}"))?;
                Ok(Value::Object(values))
            } else {
                values
                    .into_iter()
                    .map(|(k, v)| compact(v, sink).map(|v| (k, v)))
                    .collect()
            }
        }
        value => Ok(value),
    }
}

fn numeric_tree(value: &Value) -> bool {
    match value {
        Value::Array(values) => values.iter().all(numeric_tree),
        value => value.is_number() || value.is_boolean() || value.is_null(),
    }
}

/// Decode one referenced buffer. Callers may inspect a selected field instead
/// of expanding an entire flash image into JSON numbers again.
pub fn decode(reference: &Reference, bytes: &[u8]) -> Result<Value, String> {
    if bytes.len() != reference.length {
        return Err("diagnostic payload length differs from reference".into());
    }
    match reference.encoding {
        Encoding::U8 => Ok(json!(bytes)),
        Encoding::Utf8 => std::str::from_utf8(bytes)
            .map(|text| Value::String(text.into()))
            .map_err(|error| format!("diagnostic UTF-8: {error}")),
        Encoding::Cbor => {
            let mut input = bytes;
            let value: Value = ciborium::from_reader(&mut input)
                .map_err(|error| format!("diagnostic CBOR: {error}"))?;
            if !input.is_empty() || !value.is_array() {
                return Err("diagnostic CBOR must contain exactly one array".into());
            }
            Ok(value)
        }
    }
}

/// Expand selected diagnostic values through a caller-provided binary reader.
/// Inline legacy JSON remains accepted; this is not a machine restore API.
pub fn expand(
    value: Value,
    read: &mut dyn FnMut(&Reference) -> Result<Vec<u8>, String>,
) -> Result<Value, String> {
    match value {
        Value::Object(mut values) if values.len() == 1 && values.contains_key("$binary") => {
            let reference: Reference = serde_json::from_value(values.remove("$binary").unwrap())
                .map_err(|error| format!("diagnostic reference: {error}"))?;
            decode(&reference, &read(&reference)?)
        }
        Value::Object(values) => values
            .into_iter()
            .map(|(k, v)| expand(v, read).map(|v| (k, v)))
            .collect(),
        Value::Array(values) => values.into_iter().map(|v| expand(v, read)).collect(),
        value => Ok(value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Memory(Vec<u8>);
    impl Sink for Memory {
        fn store(&mut self, encoding: Encoding, bytes: &[u8]) -> Result<Reference, String> {
            let reference = Reference {
                path: "state.bin".into(),
                offset: self.0.len() as u64,
                length: bytes.len(),
                encoding,
            };
            self.0.extend_from_slice(bytes);
            Ok(reference)
        }
    }

    #[test]
    fn nested_buffers_round_trip_without_coercing_registers_or_strings() {
        let mixed: Vec<_> = (0..40)
            .flat_map(|_| [json!(-1.25), json!(true), Value::Null])
            .collect();
        let original = json!({
            "inline": vec![255u8; 128], "payload": vec![239u8; 129],
            "words": vec![u64::MAX; 40], "signed": vec![i64::MIN; 40],
            "mixed": mixed,
            "hex": "ab".repeat(130), "base64": "YWJj".repeat(80),
            "nested": [{"pixels": vec![7u8; 1024]}], "description": "metadata",
            "rows": vec![vec![1u8; 64]; 16],
        });
        let mut sink = Memory::default();
        let exported = compact(original.clone(), &mut sink).unwrap();
        assert!(exported["inline"].is_array());
        assert_eq!(exported["payload"]["$binary"]["encoding"], "u8");
        assert_eq!(exported["words"]["$binary"]["encoding"], "cbor");
        assert_eq!(exported["base64"]["$binary"]["encoding"], "utf8");
        let length = sink.0.len();
        assert_eq!(compact(exported.clone(), &mut sink).unwrap(), exported);
        assert_eq!(sink.0.len(), length);
        let restored = expand(exported, &mut |r| {
            Ok(sink.0[r.offset as usize..r.offset as usize + r.length].to_vec())
        })
        .unwrap();
        assert_eq!(restored, original);
    }

    #[test]
    fn direct_bytes_obey_the_exact_inline_boundary_and_propagate_failure() {
        struct Fails;
        impl Sink for Fails {
            fn store(&mut self, _: Encoding, _: &[u8]) -> Result<Reference, String> {
                Err("storage full".into())
            }
        }
        assert_eq!(bytes(&mut Fails, &[3; 128]).unwrap(), json!(vec![3; 128]));
        assert_eq!(bytes(&mut Fails, &[3; 129]).unwrap_err(), "storage full");
    }

    #[test]
    fn damaged_payloads_are_refused_and_legacy_values_are_unchanged() {
        let r = Reference {
            path: "state.bin".into(),
            offset: 0,
            length: 2,
            encoding: Encoding::Utf8,
        };
        assert!(decode(&r, &[0]).is_err());
        assert!(decode(&r, &[255, 255]).is_err());
        let r = Reference {
            encoding: Encoding::Cbor,
            ..r
        };
        assert!(decode(&r, &[0x80, 0]).is_err());
        assert!(decode(&r, &[0x61, b'x']).is_err());
        let original = json!({"old": [1, 2, 3], "name": "legacy"});
        assert_eq!(
            expand(original.clone(), &mut |_| panic!("no binary reference")).unwrap(),
            original
        );
    }
}
