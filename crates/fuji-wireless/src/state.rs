//! Fujifilm device properties that carry connection state.
use crate::{Error, Result};
use fujimod_ptp::{GET_DEVICE_PROP_VALUE, Reader, Session, Transport};

/// The properties that changed since the last read.
pub const EVENTS: u16 = 0xd212;
/// The number of photos an import offers.
pub const OBJECT_COUNT: u16 = 0xd222;
/// Exact file sizes in ObjectInfo during PC AUTO SAVE.
pub const CORRECT_FILE_SIZE: u16 = 0xd227;
/// Progress text the camera shows during an import.
pub const PROGRESS: u16 = 0xd228;
pub const CAMERA_STATE: u16 = 0xdf00;
pub const CLIENT_STATE: u16 = 0xdf01;
/// The PC AUTO SAVE protocol version.
pub const AUTOSAVE_VERSION: u16 = 0xdf23;

/// Values of the camera's state (`0xDF00`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraState {
    WaitingForAccess,
    PcAutoSave,
    Other(u32),
}
impl From<u32> for CameraState {
    fn from(value: u32) -> Self {
        match value {
            0 => Self::WaitingForAccess,
            3 => Self::PcAutoSave,
            other => Self::Other(other),
        }
    }
}

/// Read the properties that changed since the last call.
pub async fn events<T: Transport>(session: &mut Session<T>) -> Result<Vec<(u16, u32)>> {
    let data = session
        .call(GET_DEVICE_PROP_VALUE, &[u32::from(EVENTS)], None)
        .await?
        .data;
    parse_events(&data)
}

pub(crate) fn parse_events(data: &[u8]) -> Result<Vec<(u16, u32)>> {
    if data.is_empty() {
        return Ok(Vec::new());
    }
    let mut reader = Reader::new(data);
    let count = reader.u16().map_err(Error::Ptp)?;
    (0..count)
        .map(|_| Ok((reader.u16()?, reader.u32()?)))
        .collect::<std::result::Result<_, fujimod_ptp::Error>>()
        .map_err(Error::Ptp)
}
