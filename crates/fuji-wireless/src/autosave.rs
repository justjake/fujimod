//! A PC AUTO SAVE import: the camera offers its photos to the registered PC.
use crate::state::{
    AUTOSAVE_VERSION, CAMERA_STATE, CLIENT_STATE, CORRECT_FILE_SIZE, CameraState, events,
};
use crate::{Error, Result};
use fujimod_ptp::{
    GET_DEVICE_PROP_VALUE, GET_OBJECT, GET_OBJECT_HANDLES, GET_OBJECT_INFO, ObjectInfo, Reader,
    SET_DEVICE_PROP_VALUE, Session, Transport,
};
use std::time::Duration;

/// Client state that accepts a PC AUTO SAVE import.
const IMPORT_CLIENT: u16 = 3;
const STATE_POLL: Duration = Duration::from_millis(100);
const STATE_POLLS: usize = 100;

/// Wait for the camera to offer an import, then accept it.
pub async fn begin_import<T: Transport>(session: &mut Session<T>) -> Result<()> {
    let mut state = None;
    for _ in 0..STATE_POLLS {
        for (code, value) in events(session).await? {
            if code == CAMERA_STATE {
                state = Some(CameraState::from(value));
            }
        }
        match state {
            Some(CameraState::PcAutoSave) => break,
            Some(CameraState::Other(other)) => {
                return Err(Error::Protocol(format!(
                    "camera state {other} is not PC AUTO SAVE"
                )));
            }
            _ => futures_timer::Delay::new(STATE_POLL).await,
        }
    }
    if state != Some(CameraState::PcAutoSave) {
        return Err(Error::Timeout(
            "the camera never offered PC AUTO SAVE".into(),
        ));
    }
    set(session, CLIENT_STATE, &IMPORT_CLIENT.to_le_bytes()).await?;
    events(session).await?;
    let version = session
        .call(GET_DEVICE_PROP_VALUE, &[u32::from(AUTOSAVE_VERSION)], None)
        .await?
        .data;
    set(session, AUTOSAVE_VERSION, &version).await?;
    set(session, CORRECT_FILE_SIZE, &1u16.to_le_bytes()).await
}

/// The handles of every object the camera offers.
pub async fn object_handles<T: Transport>(session: &mut Session<T>) -> Result<Vec<u32>> {
    let data = session
        .call(GET_OBJECT_HANDLES, &[0xffff_ffff, 0, 0], None)
        .await?
        .data;
    Ok(Reader::new(&data).u32_array()?)
}

pub async fn object_info<T: Transport>(
    session: &mut Session<T>,
    handle: u32,
) -> Result<ObjectInfo> {
    let data = session.call(GET_OBJECT_INFO, &[handle], None).await?.data;
    Ok(ObjectInfo::parse(&data)?)
}

pub async fn download<T: Transport>(session: &mut Session<T>, handle: u32) -> Result<Vec<u8>> {
    Ok(session.call(GET_OBJECT, &[handle], None).await?.data)
}

async fn set<T: Transport>(session: &mut Session<T>, code: u16, value: &[u8]) -> Result<()> {
    session
        .call(SET_DEVICE_PROP_VALUE, &[u32::from(code)], Some(value))
        .await?;
    Ok(())
}
