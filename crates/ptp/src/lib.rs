//! Picture Transfer Protocol sessions and datasets, independent of the connection.

mod container;
mod dataset;
mod session;
mod stream;
mod usb;

pub use container::{Container, ContainerKind};
pub use dataset::{DeviceInfo, ObjectInfo, Reader, write_string};
pub use session::{Reply, Session};
pub use stream::{END, StreamTransport};
pub use usb::{UsbPipe, UsbTransport};

use std::fmt;

/// Sends and receives one complete PTP container at a time.
#[allow(async_fn_in_trait)]
pub trait Transport {
    async fn send(&mut self, container: Container<&[u8]>) -> Result<()>;
    async fn receive(&mut self) -> Result<Container<Vec<u8>>>;
}

pub const RESPONSE_OK: u16 = 0x2001;
pub const SESSION_ALREADY_OPEN: u16 = 0x201e;

pub const GET_DEVICE_INFO: u16 = 0x1001;
pub const OPEN_SESSION: u16 = 0x1002;
pub const CLOSE_SESSION: u16 = 0x1003;
pub const GET_OBJECT_HANDLES: u16 = 0x1007;
pub const GET_OBJECT_INFO: u16 = 0x1008;
pub const GET_OBJECT: u16 = 0x1009;
pub const DELETE_OBJECT: u16 = 0x100b;
pub const GET_DEVICE_PROP_VALUE: u16 = 0x1015;
pub const SET_DEVICE_PROP_VALUE: u16 = 0x1016;
pub const GET_PARTIAL_OBJECT: u16 = 0x101b;

#[derive(Debug)]
pub enum Error {
    Transport(String),
    /// The device completed the operation with a response other than OK.
    Response {
        operation: u16,
        code: u16,
    },
    Protocol(String),
    /// The device ended the session in place of a reply.
    Ended,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(e) => write!(f, "PTP transfer failed: {e}"),
            Self::Response { operation, code } => {
                write!(f, "operation {operation:#06x} returned {code:#06x}")
            }
            Self::Protocol(e) => write!(f, "PTP protocol error: {e}"),
            Self::Ended => write!(f, "the device ended the session"),
        }
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;
