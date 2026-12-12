//! Typed MTP GetObjectPropList. Caller-supplied advertisements gate requests.
use crate::{
    ChunkSink, Container, DataType, DeviceInfo, Error, Reader, Result, Session, StreamingTransport,
    Transport, Value, ValueLimits,
};
use std::collections::BTreeSet;
pub const GET_OBJECT_PROP_LIST: u16 = 0x9805;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Object(u32),
    Root,
    All,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    All,
    Code(u16),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Properties {
    Single(u16),
    All,
    Group(u32),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Depth {
    Levels(u32),
    All,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Query {
    pub scope: Scope,
    pub format: Format,
    pub properties: Properties,
    pub depth: Depth,
}
impl Query {
    pub fn parameters(self) -> Result<[u32; 5]> {
        let handle = match self.scope {
            Scope::Object(0 | u32::MAX) => return Err(invalid("reserved object handle")),
            Scope::Object(h) => h,
            Scope::Root => 0,
            Scope::All => u32::MAX,
        };
        let format = match self.format {
            Format::All => 0,
            Format::Code(0 | u16::MAX) => return Err(invalid("reserved format code")),
            Format::Code(f) => u32::from(f),
        };
        let (property, group) = match self.properties {
            Properties::Single(0 | u16::MAX) => return Err(invalid("reserved property code")),
            Properties::Single(p) => (u32::from(p), 0),
            Properties::All => (u32::MAX, 0),
            Properties::Group(0) => return Err(invalid("zero property group")),
            Properties::Group(g) => (0, g),
        };
        let depth = match self.depth {
            Depth::Levels(u32::MAX) => return Err(invalid("use Depth::All for unlimited depth")),
            Depth::Levels(d) => d,
            Depth::All => u32::MAX,
        };
        Ok([handle, format, property, group, depth])
    }
    fn check(&self, entries: &[Entry]) -> Result<()> {
        for entry in entries {
            if let (Scope::Object(h), Depth::Levels(0)) = (self.scope, self.depth)
                && entry.handle != h
            {
                return Err(invalid("response outside requested object"));
            }
            if let Properties::Single(p) = self.properties
                && entry.property != p
            {
                return Err(invalid("response outside requested property"));
            }
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_bytes: usize,
    pub max_entries: usize,
    pub value: ValueLimits,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub handle: u32,
    pub property: u16,
    pub value: Value,
}
fn invalid(message: &str) -> Error {
    Error::Protocol(message.into())
}
/// Decode one complete dataset. No partial-success result is returned. Unknown
/// property codes are retained; unknown data types, duplicate pairs and trailing
/// bytes fail. Allocation is bounded by dataset, entry and per-value limits.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Vec<Entry>> {
    if bytes.len() > limits.max_bytes {
        return Err(invalid("object list byte limit"));
    }
    let mut r = Reader::new(bytes);
    let count = usize::try_from(r.u32()?).map_err(|_| invalid("object list count overflow"))?;
    // Every entry requires eight header bytes and at least one value byte.
    if count > limits.max_entries || count > r.remaining() / 9 {
        return Err(invalid("object list entry limit or truncated list"));
    }
    let mut entries = Vec::new();
    let mut seen = BTreeSet::new();
    for _ in 0..count {
        let handle = r.u32()?;
        let property = r.u16()?;
        let ty = DataType::from_code(r.u16()?)?;
        if handle == 0 || handle == u32::MAX || property == 0 || property == u16::MAX {
            return Err(invalid("reserved object list identifier"));
        }
        if !seen.insert((handle, property)) {
            return Err(invalid("duplicate object property"));
        }
        let value = ty.read_bounded(&mut r, limits.value)?;
        entries.push(Entry {
            handle,
            property,
            value,
        });
    }
    if r.remaining() != 0 {
        return Err(invalid("trailing object list bytes"));
    }
    Ok(entries)
}
fn request(info: &DeviceInfo, query: Query, limits: Limits) -> Result<[u32; 5]> {
    if !info.operations.contains(&GET_OBJECT_PROP_LIST) {
        return Err(invalid("GetObjectPropList not advertised"));
    }
    if limits.max_bytes < 4 {
        return Err(invalid("object list byte limit below count header"));
    }
    query.parameters()
}
impl<T: Transport> Session<T> {
    /// For container-buffering transports. Decoding is bounded, but the caller
    /// must also cap transport container allocation; prefer object_prop_list
    /// with StreamingTransport to reject oversized data before buffering it.
    pub async fn object_prop_list_buffered(
        &mut self,
        info: &DeviceInfo,
        query: Query,
        limits: Limits,
    ) -> Result<Vec<Entry>> {
        let params = request(info, query, limits)?;
        let reply = self.call(GET_OBJECT_PROP_LIST, &params, None).await?;
        let entries = decode(&reply.data, limits)?;
        query.check(&entries)?;
        Ok(entries)
    }
}
impl<T: StreamingTransport> Session<T> {
    /// Bound the data phase before allocation, then strictly decode it. The
    /// advertisement must describe this peer's current connection mode. No
    /// capability probes or fallback operations are sent. A failed/canceled
    /// in-flight transfer requires reconnection under Session's normal rules.
    pub async fn object_prop_list(
        &mut self,
        info: &DeviceInfo,
        query: Query,
        limits: Limits,
    ) -> Result<Vec<Entry>> {
        let params = request(info, query, limits)?;
        let mut sink = Buffer {
            bytes: Vec::new(),
            maximum: limits.max_bytes,
        };
        self.download_to(GET_OBJECT_PROP_LIST, &params, &mut sink)
            .await?;
        let entries = decode(&sink.bytes, limits)?;
        query.check(&entries)?;
        Ok(entries)
    }
}
struct Buffer {
    bytes: Vec<u8>,
    maximum: usize,
}
impl ChunkSink for Buffer {
    fn begin(&mut self, header: Container<usize>) -> Result<()> {
        if header.payload > self.maximum {
            return Err(invalid("object list byte limit"));
        }
        Ok(())
    }
    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        if bytes.len() > self.maximum.saturating_sub(self.bytes.len()) {
            return Err(invalid("object list byte limit"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }
}
