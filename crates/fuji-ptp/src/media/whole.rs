use super::{MediaObject, ObjectIdentity, crc32, protocol, single};
use fujimod_ptp::{
    ChunkSink, Container, DeviceInfo, GET_OBJECT, GET_OBJECT_INFO, GET_OBJECT_PROP_VALUE,
    ObjectInfo, Result, Session, StreamingTransport, Value, ValueLimits, object_list,
};

#[derive(Debug, Clone, Copy)]
pub struct WholeDownloadOptions {
    pub max_bytes: u64,
    /// Maximum bytes delivered to one sink callback (1..=16 MiB).
    pub write_bytes: usize,
    pub expected_crc32: Option<u32>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WholeDownload {
    pub identity: ObjectIdentity,
    pub size: u64,
    pub crc32: u32,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WholeDownloadOutcome {
    Complete(WholeDownload),
    /// Bytes accepted by the sink; these are not a resumable checkpoint.
    Canceled {
        bytes: u64,
        reconnect: bool,
    },
}

/// Stream GetObject once, with exact size, cap, identity and optional CRC checks.
/// Keep writes provisional until Complete. There is no automatic retry/resume.
/// Advertisements must describe the current peer/mode; unknown size requires
/// independently read MTP ObjectSize (DC04, U64), never the container sentinel.
/// The caller supplies transport deadlines. Cancellation is checked at each
/// callback and transaction boundary; an interrupted data phase requires reconnect.
pub async fn download_whole<T: StreamingTransport>(
    session: &mut Session<T>,
    identity: ObjectIdentity,
    advertised: &DeviceInfo,
    options: WholeDownloadOptions,
    mut write: impl FnMut(u64, &[u8]) -> Result<()>,
    mut canceled: impl FnMut() -> bool,
) -> Result<WholeDownloadOutcome> {
    single(identity.handle)?;
    if identity.camera.is_empty()
        || options.write_bytes == 0
        || options.write_bytes > 16 * 1024 * 1024
    {
        return Err(protocol("invalid whole-object download options"));
    }
    if canceled() {
        return Ok(WholeDownloadOutcome::Canceled {
            bytes: 0,
            reconnect: false,
        });
    }
    let before = info(session, identity.handle).await?;
    check_identity(&identity, before)?;
    if canceled() {
        return Ok(WholeDownloadOutcome::Canceled {
            bytes: 0,
            reconnect: false,
        });
    }
    let size = size(session, &identity, advertised).await?;
    if size > options.max_bytes {
        return Err(protocol("whole object exceeds caller cap"));
    }
    if canceled() {
        return Ok(WholeDownloadOutcome::Canceled {
            bytes: 0,
            reconnect: false,
        });
    }
    let mut sink = Sink {
        expected: size,
        received: 0,
        crc32: 0,
        write_bytes: options.write_bytes,
        write: &mut write,
        canceled: &mut canceled,
        was_canceled: false,
    };
    let result = session
        .download_to(GET_OBJECT, &[identity.handle], &mut sink)
        .await;
    if sink.was_canceled {
        return Ok(WholeDownloadOutcome::Canceled {
            bytes: sink.received,
            reconnect: true,
        });
    }
    result?;
    if sink.received != size {
        return Err(protocol("whole object size mismatch"));
    }
    let crc = sink.crc32;
    if options
        .expected_crc32
        .is_some_and(|expected| expected != crc)
    {
        return Err(protocol("whole object integrity mismatch"));
    }
    if canceled() {
        return Ok(WholeDownloadOutcome::Canceled {
            bytes: size,
            reconnect: false,
        });
    }
    check_identity(&identity, info(session, identity.handle).await?)?;
    if canceled() {
        return Ok(WholeDownloadOutcome::Canceled {
            bytes: size,
            reconnect: false,
        });
    }
    if self::size(session, &identity, advertised).await? != size {
        return Err(protocol("resolved object size changed during transfer"));
    }
    if canceled() {
        return Ok(WholeDownloadOutcome::Canceled {
            bytes: size,
            reconnect: false,
        });
    }
    Ok(WholeDownloadOutcome::Complete(WholeDownload {
        identity,
        size,
        crc32: crc,
    }))
}
async fn info<T: StreamingTransport>(s: &mut Session<T>, handle: u32) -> Result<ObjectInfo> {
    ObjectInfo::parse(
        &s.download_bounded(GET_OBJECT_INFO, &[handle], 4096)
            .await?
            .data,
    )
}
fn check_identity(expected: &ObjectIdentity, info: ObjectInfo) -> Result<()> {
    let actual = ObjectIdentity::new(
        expected.camera.clone(),
        &MediaObject {
            handle: expected.handle,
            info,
        },
    );
    if &actual != expected {
        return Err(protocol("object identity changed"));
    }
    Ok(())
}
async fn size<T: StreamingTransport>(
    s: &mut Session<T>,
    identity: &ObjectIdentity,
    advertised: &DeviceInfo,
) -> Result<u64> {
    if identity.size != u32::MAX {
        return Ok(u64::from(identity.size));
    }
    if advertised.operations.contains(&GET_OBJECT_PROP_VALUE) {
        let reply = s
            .download_bounded(GET_OBJECT_PROP_VALUE, &[identity.handle, 0xdc04], 8)
            .await?;
        let bytes: [u8; 8] = reply
            .data
            .try_into()
            .map_err(|_| protocol("ObjectSize is not U64"))?;
        return Ok(u64::from_le_bytes(bytes));
    }
    let entries = s
        .object_prop_list(
            advertised,
            object_list::Query {
                scope: object_list::Scope::Object(identity.handle),
                format: object_list::Format::All,
                properties: object_list::Properties::Single(0xdc04),
                depth: object_list::Depth::Levels(0),
            },
            object_list::Limits {
                max_bytes: 20,
                max_entries: 1,
                value: ValueLimits {
                    max_value_bytes: 8,
                    max_array_elements: 0,
                    max_string_units: 0,
                },
            },
        )
        .await?;
    match entries.as_slice() {
        [
            object_list::Entry {
                value: Value::U64(size),
                ..
            },
        ] => Ok(*size),
        _ => Err(protocol("missing U64 ObjectSize")),
    }
}
struct Sink<'a, W, C> {
    expected: u64,
    received: u64,
    crc32: u32,
    write_bytes: usize,
    write: &'a mut W,
    canceled: &'a mut C,
    was_canceled: bool,
}
impl<W: FnMut(u64, &[u8]) -> Result<()>, C: FnMut() -> bool> Sink<'_, W, C> {
    fn check_cancel(&mut self) -> Result<()> {
        if (self.canceled)() {
            self.was_canceled = true;
            return Err(protocol("whole-object download canceled"));
        }
        Ok(())
    }
}
impl<W: FnMut(u64, &[u8]) -> Result<()>, C: FnMut() -> bool> ChunkSink for Sink<'_, W, C> {
    fn begin(&mut self, header: Container<usize>) -> Result<()> {
        self.check_cancel()?;
        if header.payload as u64 != self.expected {
            return Err(protocol("GetObject length differs from metadata"));
        }
        Ok(())
    }
    fn begin_unknown(&mut self, _: Container<()>) -> Result<u64> {
        self.check_cancel()?;
        Ok(self.expected)
    }
    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        let next = self
            .received
            .checked_add(bytes.len() as u64)
            .ok_or_else(|| protocol("whole object byte count overflow"))?;
        if next > self.expected {
            return Err(protocol("whole object exceeds metadata size"));
        }
        for chunk in bytes.chunks(self.write_bytes) {
            self.check_cancel()?;
            (self.write)(self.received, chunk)?;
            self.crc32 = crc32(self.crc32, chunk);
            self.received += chunk.len() as u64;
        }
        Ok(())
    }
}
