//! Standard PTP DateTime access for an open camera session.
//! Supply a wall time explicitly. No host time zone or accuracy is assumed.
use super::{
    photo_metadata::CaptureTime,
    ptp::{self, DataType, Error, Property, PropertyForm, Result, Session, Transport, Value},
};

pub const DATE_TIME: u16 = 0x5011;

/// Keep the wire form for writes and the parsed value for matching photos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DateTime {
    wire: String,
    time: CaptureTime,
}
impl DateTime {
    pub fn parse(wire: &str) -> Result<Self> {
        let time = CaptureTime::parse_ptp(wire)
            .map_err(|_| Error::Protocol("invalid PTP DateTime".into()))?;
        Ok(Self {
            wire: wire.to_owned(),
            time,
        })
    }
    pub fn as_str(&self) -> &str {
        &self.wire
    }
    pub fn time(&self) -> CaptureTime {
        self.time
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    pub value: DateTime,
    /// Both the operation list and the current descriptor allow a write.
    pub writable: bool,
}

#[derive(Debug)]
pub enum UpdateError {
    /// No write submitted.
    Check(Error),
    /// A write was attempted. Re-read the camera before deciding what to do.
    Write(Error),
    /// The write was acknowledged but the resulting time is unknown.
    Readback(Error),
}
impl std::fmt::Display for UpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (phase, error) = match self {
            Self::Check(e) => ("check", e),
            Self::Write(e) => ("write", e),
            Self::Readback(e) => ("readback", e),
        };
        write!(f, "camera clock {phase} failed ({error})")
    }
}
impl std::error::Error for UpdateError {}

async fn descriptor<T: Transport>(session: &mut Session<T>) -> Result<Property> {
    let info = session.device_info().await?;
    if !info.properties.contains(&DATE_TIME)
        || !info.operations.contains(&ptp::GET_DEVICE_PROP_DESC)
        || !info.operations.contains(&ptp::GET_DEVICE_PROP_VALUE)
    {
        return Err(Error::Protocol(
            "camera clock is not advertised in this mode".into(),
        ));
    }
    let reply = session
        .call(ptp::GET_DEVICE_PROP_DESC, &[DATE_TIME.into()], None)
        .await?;
    let mut reader = ptp::Reader::new(&reply.data);
    let mut property = Property::read(&mut reader)?;
    if reader.remaining() != 0
        || property.code != DATE_TIME
        || property.data_type != DataType::String
        || property.form != PropertyForm::Any
    {
        return Err(Error::Protocol("unexpected DateTime descriptor".into()));
    }
    property.writable &= info.operations.contains(&ptp::SET_DEVICE_PROP_VALUE);
    Ok(property)
}

async fn sample<T: Transport>(session: &mut Session<T>) -> Result<DateTime> {
    let Value::String(raw) = session.value(DATE_TIME, DataType::String).await? else {
        return Err(Error::Protocol("unexpected DateTime type".into()));
    };
    DateTime::parse(&raw)
}

/// Refresh the capability and ask for the current value independently.
pub async fn read<T: Transport>(session: &mut Session<T>) -> Result<Reading> {
    let property = descriptor(session).await?;
    Ok(Reading {
        value: sample(session).await?,
        writable: property.writable,
    })
}

/// Set the explicit camera clock once and return the observed value. Some
/// cameras report minute precision or advance during the round trip. Compare
/// the result using the required precision before relying on synchronization.
pub async fn set<T: Transport>(
    session: &mut Session<T>,
    requested: &DateTime,
) -> std::result::Result<DateTime, UpdateError> {
    let property = descriptor(session).await.map_err(UpdateError::Check)?;
    if !property.writable {
        return Err(UpdateError::Check(Error::Protocol(
            "camera clock is read-only".into(),
        )));
    }
    session
        .set_property(&property, &Value::String(requested.wire.clone()))
        .await
        .map_err(UpdateError::Write)?;
    sample(session).await.map_err(UpdateError::Readback)
}
