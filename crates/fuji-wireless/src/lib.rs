//! Fujifilm's Wi-Fi protocols over byte streams the caller opens.

mod autosave;
pub mod client;
mod connection;
pub mod discovery;
pub mod import;
#[cfg(any(unix, windows))]
pub mod native;
#[cfg(any(unix, windows))]
pub mod receiver;
pub mod selection;
mod state;
#[cfg(any(unix, windows))]
pub mod storage;

pub use autosave::{
    PART, Photo, abort, begin_import, download, download_part, finish, object_info, progress,
    unsaved,
};
pub use connection::{
    Camera, Client, Connection, PTP_PORT, camera_remote_local, connect, connect_camera_remote,
};
pub use state::{
    AUTOSAVE_VERSION, CAMERA_STATE, CLIENT_STATE, CORRECT_FILE_SIZE, CameraState, EVENTS,
    OBJECT_COUNT, PROGRESS, events,
};

use std::fmt;

#[derive(Debug)]
pub enum Error {
    Canceled,
    Destination(String),
    Cleanup {
        cause: Box<Error>,
        cleanup: Box<Error>,
    },
    Ptp(fujimod_ptp::Error),
    /// The camera refused the connection, with its reason code.
    Refused(u32),
    Protocol(String),
    /// The camera did not reach the expected state in time.
    Timeout(String),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Canceled => write!(f, "operation canceled"),
            Self::Destination(e) => write!(f, "destination: {e}"),
            Self::Cleanup { cause, cleanup } => write!(f, "{cause}. Cleanup failed: {cleanup}"),
            Self::Ptp(e) => write!(f, "{e}"),
            Self::Refused(code) => write!(f, "the camera refused the connection ({code:#x})"),
            Self::Protocol(e) => write!(f, "Fujifilm Wi-Fi protocol error: {e}"),
            Self::Timeout(e) => write!(f, "timed out: {e}"),
        }
    }
}
impl std::error::Error for Error {}
impl From<fujimod_ptp::Error> for Error {
    fn from(error: fujimod_ptp::Error) -> Self {
        Self::Ptp(error)
    }
}
pub type Result<T> = std::result::Result<T, Error>;

pub mod gallery;
pub mod geotag;
pub mod remote;
pub mod remote_session;
pub mod tether;
