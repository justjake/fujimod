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

pub const GET_STORAGE_IDS: u16 = 0x1004;
pub const GET_STORAGE_INFO: u16 = 0x1005;
pub const GET_NUM_OBJECTS: u16 = 0x1006;
pub const GET_THUMB: u16 = 0x100a;
pub const SEND_OBJECT_INFO: u16 = 0x100c;
pub const SEND_OBJECT: u16 = 0x100d;
pub const INITIATE_CAPTURE: u16 = 0x100e;
pub const SET_OBJECT_PROTECTION: u16 = 0x1012;
pub const GET_DEVICE_PROP_DESC: u16 = 0x1014;
pub const RESET_DEVICE_PROP_VALUE: u16 = 0x1017;
pub const TERMINATE_OPEN_CAPTURE: u16 = 0x1018;
pub const MOVE_OBJECT: u16 = 0x1019;
pub const COPY_OBJECT: u16 = 0x101a;
pub const INITIATE_OPEN_CAPTURE: u16 = 0x101c;
pub const GET_OBJECT_PROPS_SUPPORTED: u16 = 0x9801;
pub const GET_OBJECT_PROP_DESC: u16 = 0x9802;
pub const GET_OBJECT_PROP_VALUE: u16 = 0x9803;
pub const SET_OBJECT_PROP_VALUE: u16 = 0x9804;
pub const GET_OBJECT_REFERENCES: u16 = 0x9810;
pub const SET_OBJECT_REFERENCES: u16 = 0x9811;
pub const DEVICE_BUSY: u16 = 0x2019;
pub const INVALID_OBJECT_HANDLE: u16 = 0x2009;
pub const DEVICE_PROP_NOT_SUPPORTED: u16 = 0x200a;
pub const OPERATION_NOT_SUPPORTED: u16 = 0x2005;

mod event;
mod managed;
mod operations;
mod property;
pub use dataset::{StorageInfo, checked_string};
pub use event::{Event, EventKind, EventSource, UsbEventReader, UsbInterruptPipe};
pub use managed::{HostPackets, ManagedTransport, PacketHandler, PacketReply, TransactionHandler};
pub use property::{DataType, ObjectProperty, Property, PropertyForm, Scalar, Value, ValueLimits};

mod streaming;
pub use streaming::{ChunkSink, StreamingTransport};

pub mod ip;

pub mod object_list;
