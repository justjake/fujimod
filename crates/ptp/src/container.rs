use crate::{Error, Result};

pub(crate) const HEADER_LEN: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub enum ContainerKind {
    Command = 1,
    Data = 2,
    Response = 3,
    Event = 4,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Container<P> {
    pub kind: ContainerKind,
    pub code: u16,
    pub transaction: u32,
    pub payload: P,
}

impl<P: AsRef<[u8]>> Container<P> {
    pub(crate) fn encode_header(&self) -> Result<[u8; HEADER_LEN]> {
        let length = u32::try_from(self.payload.as_ref().len())
            .ok()
            .and_then(|length| length.checked_add(HEADER_LEN as u32))
            .ok_or_else(|| Error::Protocol("container too large".into()))?;
        let mut bytes = [0; HEADER_LEN];
        bytes[..4].copy_from_slice(&length.to_le_bytes());
        bytes[4..6].copy_from_slice(&(self.kind as u16).to_le_bytes());
        bytes[6..8].copy_from_slice(&self.code.to_le_bytes());
        bytes[8..].copy_from_slice(&self.transaction.to_le_bytes());
        Ok(bytes)
    }
}

pub(crate) struct Header {
    pub(crate) length: usize,
    kind: ContainerKind,
    code: u16,
    transaction: u32,
}

impl Header {
    pub(crate) fn decode(bytes: &[u8]) -> Result<Self> {
        let Some((header, _)) = bytes.split_first_chunk::<HEADER_LEN>() else {
            return Err(Error::Protocol(format!("{}-byte container", bytes.len())));
        };
        let length = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
        if length < HEADER_LEN {
            return Err(Error::Protocol(format!("container length {length}")));
        }
        let kind = match u16::from_le_bytes([header[4], header[5]]) {
            1 => ContainerKind::Command,
            2 => ContainerKind::Data,
            3 => ContainerKind::Response,
            4 => ContainerKind::Event,
            other => return Err(Error::Protocol(format!("container type {other}"))),
        };
        Ok(Self {
            length,
            kind,
            code: u16::from_le_bytes([header[6], header[7]]),
            transaction: u32::from_le_bytes(header[8..].try_into().unwrap()),
        })
    }

    pub(crate) fn with_payload<P>(self, payload: P) -> Container<P> {
        Container {
            kind: self.kind,
            code: self.code,
            transaction: self.transaction,
            payload,
        }
    }
}
