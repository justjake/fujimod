//! ISO 15740 scalar and array values. The type comes from the descriptor,
//! never from a guess about the length of the value.
use crate::{Error, Reader, Result, checked_string};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataType {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    I64,
    U64,
    I128,
    U128,
    String,
    Array(Scalar),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scalar(u16);
impl DataType {
    pub fn from_code(code: u16) -> Result<Self> {
        Ok(match code {
            1 => Self::I8,
            2 => Self::U8,
            3 => Self::I16,
            4 => Self::U16,
            5 => Self::I32,
            6 => Self::U32,
            7 => Self::I64,
            8 => Self::U64,
            9 => Self::I128,
            10 => Self::U128,
            0xffff => Self::String,
            0x4001..=0x400a => Self::Array(Scalar(code - 0x4000)),
            _ => return Err(Error::Protocol(format!("unknown data type {code:#06x}"))),
        })
    }
    pub fn read(self, r: &mut Reader<'_>) -> Result<Value> {
        Ok(match self {
            Self::I8 => Value::I8(r.u8()? as i8),
            Self::U8 => Value::U8(r.u8()?),
            Self::I16 => Value::I16(r.u16()? as i16),
            Self::U16 => Value::U16(r.u16()?),
            Self::I32 => Value::I32(r.u32()? as i32),
            Self::U32 => Value::U32(r.u32()?),
            Self::I64 => Value::I64(r.u64()? as i64),
            Self::U64 => Value::U64(r.u64()?),
            Self::I128 => Value::I128(i128::from_le_bytes(r.take(16)?.try_into().unwrap())),
            Self::U128 => Value::U128(u128::from_le_bytes(r.take(16)?.try_into().unwrap())),
            Self::String => Value::String(r.string()?),
            Self::Array(scalar) => {
                let count = r.u32()? as usize;
                let length = count
                    .checked_mul(scalar.width())
                    .ok_or_else(|| Error::Protocol("array length overflow".into()))?;
                Value::Array(scalar, r.take(length)?.to_vec())
            }
        })
    }
    /// Strict value decoding with caller-supplied allocation limits. Unlike the
    /// legacy string reader, rejects invalid UTF-16 and malformed terminators.
    pub fn read_bounded(self, r: &mut Reader<'_>, limits: ValueLimits) -> Result<Value> {
        match self {
            Self::Array(scalar) => {
                let count = usize::try_from(r.u32()?)
                    .map_err(|_| Error::Protocol("array count overflow".into()))?;
                if count > limits.max_array_elements {
                    return Err(Error::Protocol("array element limit".into()));
                }
                let length = count
                    .checked_mul(scalar.width())
                    .ok_or_else(|| Error::Protocol("array length overflow".into()))?;
                if length > limits.max_value_bytes {
                    return Err(Error::Protocol("value byte limit".into()));
                }
                Ok(Value::Array(scalar, r.take(length)?.to_vec()))
            }
            Self::String => {
                let count = usize::from(r.u8()?);
                if count > limits.max_string_units || count * 2 > limits.max_value_bytes {
                    return Err(Error::Protocol("string limit".into()));
                }
                if count == 0 {
                    return Ok(Value::String(String::new()));
                }
                let units: Vec<_> = r
                    .take(count * 2)?
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .copied()
                    .map(u16::from_le_bytes)
                    .collect();
                if units.last() != Some(&0) || units[..count - 1].contains(&0) {
                    return Err(Error::Protocol("invalid PTP string terminator".into()));
                }
                Ok(Value::String(
                    String::from_utf16(&units[..count - 1])
                        .map_err(|_| Error::Protocol("invalid PTP UTF-16".into()))?,
                ))
            }
            _ => {
                let before = r.offset;
                let value = self.read(r)?;
                if r.offset - before > limits.max_value_bytes {
                    return Err(Error::Protocol("value byte limit".into()));
                }
                Ok(value)
            }
        }
    }
    pub fn decode(self, data: &[u8]) -> Result<Value> {
        let mut r = Reader::new(data);
        let value = self.read(&mut r)?;
        if r.remaining() != 0 {
            return Err(Error::Protocol("trailing property bytes".into()));
        }
        Ok(value)
    }
}
impl Scalar {
    pub fn data_type(self) -> DataType {
        DataType::from_code(self.0).unwrap()
    }
    fn width(self) -> usize {
        1 << ((self.0 - 1) / 2)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    I8(i8),
    U8(u8),
    I16(i16),
    U16(u16),
    I32(i32),
    U32(u32),
    I64(i64),
    U64(u64),
    I128(i128),
    U128(u128),
    String(String),
    /// Packed little-endian elements, excluding the count prefix.
    Array(Scalar, Vec<u8>),
}
impl Value {
    pub fn data_type(&self) -> DataType {
        match self {
            Self::I8(_) => DataType::I8,
            Self::U8(_) => DataType::U8,
            Self::I16(_) => DataType::I16,
            Self::U16(_) => DataType::U16,
            Self::I32(_) => DataType::I32,
            Self::U32(_) => DataType::U32,
            Self::I64(_) => DataType::I64,
            Self::U64(_) => DataType::U64,
            Self::I128(_) => DataType::I128,
            Self::U128(_) => DataType::U128,
            Self::String(_) => DataType::String,
            Self::Array(s, _) => DataType::Array(*s),
        }
    }
    pub fn encode(&self) -> Result<Vec<u8>> {
        Ok(match self {
            Self::I8(v) => v.to_le_bytes().to_vec(),
            Self::U8(v) => vec![*v],
            Self::I16(v) => v.to_le_bytes().to_vec(),
            Self::U16(v) => v.to_le_bytes().to_vec(),
            Self::I32(v) => v.to_le_bytes().to_vec(),
            Self::U32(v) => v.to_le_bytes().to_vec(),
            Self::I64(v) => v.to_le_bytes().to_vec(),
            Self::U64(v) => v.to_le_bytes().to_vec(),
            Self::I128(v) => v.to_le_bytes().to_vec(),
            Self::U128(v) => v.to_le_bytes().to_vec(),
            Self::String(s) => {
                let mut out = Vec::new();
                checked_string(&mut out, s)?;
                out
            }
            Self::Array(s, b) => {
                if !b.len().is_multiple_of(s.width()) {
                    return Err(Error::Protocol("partial array element".into()));
                }
                let count = u32::try_from(b.len() / s.width())
                    .map_err(|_| Error::Protocol("too many array elements".into()))?;
                let mut out = count.to_le_bytes().to_vec();
                out.extend(b);
                out
            }
        })
    }
    // Translate signed values into order-preserving unsigned positions so
    // range subtraction also works across the full i128 domain.
    fn position(&self) -> Option<u128> {
        Some(match self {
            Self::I8(x) => *x as i128 as u128 ^ (1 << 127),
            Self::U8(x) => *x as u128,
            Self::I16(x) => *x as i128 as u128 ^ (1 << 127),
            Self::U16(x) => *x as u128,
            Self::I32(x) => *x as i128 as u128 ^ (1 << 127),
            Self::U32(x) => *x as u128,
            Self::I64(x) => *x as i128 as u128 ^ (1 << 127),
            Self::U64(x) => *x as u128,
            Self::I128(x) => *x as u128 ^ (1 << 127),
            Self::U128(x) => *x,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PropertyForm {
    Any,
    Range {
        minimum: Value,
        maximum: Value,
        step: Value,
    },
    Enumeration(Vec<Value>),
}
impl PropertyForm {
    fn read(r: &mut Reader<'_>, ty: DataType) -> Result<Self> {
        match r.u8()? {
            0 => Ok(Self::Any),
            1 => Ok(Self::Range {
                minimum: ty.read(r)?,
                maximum: ty.read(r)?,
                step: ty.read(r)?,
            }),
            2 => Ok(Self::Enumeration(
                (0..r.u16()?).map(|_| ty.read(r)).collect::<Result<_>>()?,
            )),
            flag => Err(Error::Protocol(format!("unknown property form {flag:#x}"))),
        }
    }
    pub fn contains(&self, value: &Value) -> bool {
        match self {
            Self::Any => true,
            Self::Enumeration(options) => options.contains(value),
            Self::Range {
                minimum,
                maximum,
                step,
            } => {
                let (Some(lo), Some(hi), Some(at), Some(by)) = (
                    minimum.position(),
                    maximum.position(),
                    value.position(),
                    step.position(),
                ) else {
                    return false;
                };
                let base = match step {
                    Value::I8(_)
                    | Value::I16(_)
                    | Value::I32(_)
                    | Value::I64(_)
                    | Value::I128(_) => 1 << 127,
                    _ => 0,
                };
                value.data_type() == minimum.data_type()
                    && by > base
                    && (lo..=hi).contains(&at)
                    && (at - lo).is_multiple_of(by - base)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Property {
    pub code: u16,
    pub data_type: DataType,
    pub writable: bool,
    pub default: Value,
    pub current: Value,
    pub form: PropertyForm,
}
impl Property {
    pub fn parse(data: &[u8]) -> Result<Self> {
        Self::read(&mut Reader::new(data))
    }
    /// Consume one descriptor in a larger dataset.
    pub fn read(r: &mut Reader<'_>) -> Result<Self> {
        let code = r.u16()?;
        let data_type = DataType::from_code(r.u16()?)?;
        Ok(Self {
            code,
            data_type,
            writable: r.u8()? == 1,
            default: data_type.read(r)?,
            current: data_type.read(r)?,
            form: PropertyForm::read(r, data_type)?,
        })
    }
    pub fn accepts(&self, value: &Value) -> bool {
        self.writable && self.data_type == value.data_type() && self.form.contains(value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectProperty {
    pub code: u16,
    pub data_type: DataType,
    pub writable: bool,
    pub default: Value,
    pub group: u32,
    pub form: PropertyForm,
}
impl ObjectProperty {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut r = Reader::new(data);
        let code = r.u16()?;
        let data_type = DataType::from_code(r.u16()?)?;
        Ok(Self {
            code,
            data_type,
            writable: r.u8()? == 1,
            default: data_type.read(&mut r)?,
            group: r.u32()?,
            form: PropertyForm::read(&mut r, data_type)?,
        })
    }
}

/// Bounds for one typed value. String units include the trailing NUL; value
/// bytes count packed contents, excluding array/string length prefixes.
#[derive(Debug, Clone, Copy)]
pub struct ValueLimits {
    pub max_value_bytes: usize,
    pub max_array_elements: usize,
    pub max_string_units: usize,
}
