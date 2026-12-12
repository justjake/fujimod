//! Read-only battery observations. See BATTERY.md for measured wire forms.
use crate::controls::Control;
use fujimod_ptp::{
    self as ptp, DeviceInfo, Error, Property, Reader, Result, Session, Transport, Value,
};

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Maximum retained/parsed DeviceInfo or descriptor bytes per response. Transport-level
    /// response limits must additionally bound allocation before this check.
    pub response_bytes: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            response_bytes: 4096,
        }
    }
}
/// Structural decoding only: field positions have no established slot, percent,
/// health, charging or external-power meaning in these public tether reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Encoding {
    Gfx100Rf112Fields([u32; 3]),
    Gfx100S110Fields([u32; 4]),
    /// No qualified interpretation. Consult the preserved typed/raw value.
    Opaque,
}
#[derive(Debug, Clone)]
pub enum Observation {
    NotAdvertised,
    /// Camera response, not proof that the hardware lacks a battery feature.
    Refused(u16),
    Described {
        property: Property,
        encoding: Encoding,
    },
    /// Correct property code, but an unsupported/malformed descriptor layout.
    OpaqueDescriptor(Vec<u8>),
}
#[derive(Debug, Clone)]
pub struct Reading {
    pub control: Control,
    pub observation: Observation,
}

/// Strict, model/firmware-qualified decoding. Always retain the original value
/// alongside this result. Other types, shapes and firmware remain opaque.
pub fn decode(info: &DeviceInfo, code: u16, value: &Value) -> Encoding {
    if info.manufacturer != "FUJIFILM" || code != 0xd36b {
        return Encoding::Opaque;
    }
    let Value::String(text) = value else {
        return Encoding::Opaque;
    };
    fn fields<const N: usize>(text: &str) -> Option<[u32; N]> {
        if text.len() > N * 11 {
            return None;
        }
        let mut parts = text.split(',');
        let mut values = [0; N];
        for value in &mut values {
            let word = parts.next()?;
            if word.is_empty() || word.len() > 10 || !word.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            *value = word.parse().ok()?;
        }
        parts.next().is_none().then_some(values)
    }
    match (info.model.as_str(), info.device_version.as_str()) {
        ("GFX100RF", "1.12") => fields(text).map(Encoding::Gfx100Rf112Fields),
        ("GFX100S", "1.10") => fields(text).map(Encoding::Gfx100S110Fields),
        _ => None,
    }
    .unwrap_or(Encoding::Opaque)
}

/// Read at most four fresh property descriptors advertised by fresh bounded
/// DeviceInfo read from this session. The descriptor's current value is the sample;
/// no speculative GetValue fallback or mode/priority/settings write is issued.
/// `canceled` is checked before each transaction. Transport owns I/O deadlines;
/// dropping an in-flight operation follows that transport's interruption rules.
/// Samples are sequential, not an atomic battery snapshot.
pub async fn read<T: Transport>(
    session: &mut Session<T>,
    limits: Limits,
    mut canceled: impl FnMut() -> bool,
) -> Result<Vec<Reading>> {
    if limits.response_bytes < 2 || limits.response_bytes > 65536 {
        return Err(Error::Protocol(
            "invalid battery observation identity or limits".into(),
        ));
    }
    if canceled() {
        return Err(Error::Protocol("battery read canceled".into()));
    }
    let reply = session.call(ptp::GET_DEVICE_INFO, &[], None).await?;
    if reply.data.len() > limits.response_bytes {
        return Err(Error::Protocol("battery DeviceInfo exceeds limit".into()));
    }
    let info = DeviceInfo::parse(&reply.data)?;
    if info.manufacturer != "FUJIFILM" {
        return Err(Error::Protocol("battery device is not Fujifilm".into()));
    }
    let mut readings = Vec::with_capacity(4);
    for control in [
        Control::Battery,
        Control::BatteryLevel,
        Control::BatteryInfo,
        Control::BatteryInfo2,
    ] {
        if canceled() {
            return Err(Error::Protocol("battery read canceled".into()));
        }
        let code = control as u16;
        let observation = if !info.properties.contains(&code) {
            Observation::NotAdvertised
        } else {
            if !info.operations.contains(&ptp::GET_DEVICE_PROP_DESC) {
                return Err(Error::Protocol(
                    "battery descriptor operation not advertised".into(),
                ));
            }
            match session
                .call(ptp::GET_DEVICE_PROP_DESC, &[code.into()], None)
                .await
            {
                Err(Error::Response {
                    code: response @ (ptp::DEVICE_PROP_NOT_SUPPORTED | 0x2002),
                    ..
                }) => Observation::Refused(response),
                Err(error) => return Err(error),
                Ok(reply) => {
                    if reply.data.len() > limits.response_bytes {
                        return Err(Error::Protocol("battery descriptor exceeds limit".into()));
                    }
                    if !reply.data.starts_with(&code.to_le_bytes()) {
                        return Err(Error::Protocol("wrong battery descriptor".into()));
                    }
                    let mut reader = Reader::new(&reply.data);
                    match Property::read(&mut reader) {
                        Ok(property) if reader.remaining() == 0 => {
                            let encoding = decode(&info, code, &property.current);
                            Observation::Described { property, encoding }
                        }
                        _ => Observation::OpaqueDescriptor(reply.data),
                    }
                }
            }
        };
        readings.push(Reading {
            control,
            observation,
        });
    }
    Ok(readings)
}
