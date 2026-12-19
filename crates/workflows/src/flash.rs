//! Whole-flash backup through processor-specific stock readers and owned RAM.
pub mod exr2;
mod mapped;
mod xp4;
mod xp4_stock;
mod xp5;
mod xpp;
pub use crate::callback::{CodeCheck, Range, Transport, WordCheck};
use crate::{Limits, bulk};
use fujimod_catalog::capture::FirmwareFlash;
use fujimod_catalog_bulk::{BulkRange, FirmwareBulk};
use fujimod_usb::ff80::Session;
use serde::{Deserialize, Serialize};
pub use xp5::Backup;
/// Capture buffers use the stock bulk transport's MiB-scale transfers.
pub const CAPTURE_CHUNK_BYTES: u32 = 8 << 20;

/// Stock NAND execution counts, including the control read and ECC fallback.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct NandReadStats {
    pub buffer_bytes: u64,
    pub stock_calls: u64,
    pub burst_calls: u64,
    pub fallback_pages: u64,
    pub uncorrectable_burst_pages: u64,
}

/// Data delivery and logical flash-byte progress. Progress starts at zero and
/// advances after each successfully delivered chunk, excluding the control read.
pub struct Callbacks<'a> {
    pub chunk: &'a mut ChunkSink<'a>,
    pub progress: &'a mut ProgressSink<'a>,
}

// Native hosts run the backup on a thread-safe future, so their callbacks are
// `Send`; browser callbacks hold JavaScript values and are not.
#[cfg(not(target_arch = "wasm32"))]
pub type ChunkSink<'a> = dyn FnMut(u64, Vec<u8>) -> Result<(), String> + Send + 'a;
#[cfg(target_arch = "wasm32")]
pub type ChunkSink<'a> = dyn FnMut(u64, Vec<u8>) -> Result<(), String> + 'a;
#[cfg(not(target_arch = "wasm32"))]
pub type ProgressSink<'a> = dyn FnMut(u64, u64) -> Result<(), String> + Send + 'a;
#[cfg(target_arch = "wasm32")]
pub type ProgressSink<'a> = dyn FnMut(u64, u64) -> Result<(), String> + 'a;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Payload {
    MappedE1(MappedPayload),
    XppCommand(xpp::Payload),
    Xp4Command(xp4::Payload),
    Xp4StockQuery(xp4_stock::Payload),
    Xp5Command(xp5::Payload),
    Exr2Query(exr2::Payload),
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MappedPayload {
    pub schema: u32,
    pub firmware_id: String,
    pub firmware_sha256: String,
}
impl Payload {
    pub fn firmware_id(&self) -> &str {
        match self {
            Self::MappedE1(p) => &p.firmware_id,
            Self::XppCommand(p) => &p.firmware_id,
            Self::Xp4Command(p) => &p.firmware_id,
            Self::Xp4StockQuery(p) => &p.firmware_id,
            Self::Xp5Command(p) => &p.firmware_id,
            Self::Exr2Query(p) => &p.firmware_id,
        }
    }
    pub fn buffer_capacity(&self) -> u32 {
        match self {
            Self::MappedE1(_) => 0,
            Self::XppCommand(p) => p.buffer_capacity,
            Self::Xp4Command(p) => p.buffer_capacity,
            Self::Xp4StockQuery(_) => xp4_stock::CHUNK_CAPACITY as u32,
            Self::Xp5Command(p) => p.buffer_capacity,
            Self::Exr2Query(_) => CAPTURE_CHUNK_BYTES,
        }
    }
    pub fn firmware_sha256(&self) -> &str {
        match self {
            Self::MappedE1(p) => &p.firmware_sha256,
            Self::XppCommand(p) => &p.firmware_sha256,
            Self::Xp4Command(p) => &p.firmware_sha256,
            Self::Xp4StockQuery(p) => &p.firmware_sha256,
            Self::Xp5Command(p) => &p.firmware_sha256,
            Self::Exr2Query(p) => &p.firmware_sha256,
        }
    }
    pub fn validate(
        &self,
        flash: &FirmwareFlash,
        bulk: &FirmwareBulk,
        image: &[u8],
    ) -> bulk::Result<()> {
        match self {
            Self::MappedE1(p) => p.validate(flash, bulk, image),
            Self::XppCommand(p) => p.validate(flash, bulk, image),
            Self::Xp4Command(p) => p.validate(flash, bulk, image),
            Self::Xp4StockQuery(p) => p.validate(flash, bulk, image),
            Self::Xp5Command(p) => p.validate(flash, bulk, image),
            Self::Exr2Query(p) => p.validate(flash, bulk, image),
        }
    }
}
impl MappedPayload {
    fn validate(
        &self,
        flash: &FirmwareFlash,
        bulk: &FirmwareBulk,
        image: &[u8],
    ) -> bulk::Result<()> {
        flash.validate().map_err(bulk::BulkError::Check)?;
        let mapped_only = flash.e1_window.is_some()
            && flash.reader.is_none()
            && flash.transport.is_none()
            && flash.device.kind == "serial-nor";
        if self.schema != 1
            || self.firmware_id != flash.firmware_id
            || self.firmware_id != bulk.firmware_id
            || !valid_hash(&self.firmware_sha256)
            || !image.is_empty()
            || !mapped_only
        {
            return Err(bulk::BulkError::Check(
                "Mapped-E1 flash metadata differs from the selected firmware".into(),
            ));
        }
        Ok(())
    }
}
/// Whole-device backups retain their recorded qualification sequence. File
/// ranges borrow publication state without generating diagnostic scratch.
#[derive(Clone, Copy)]
pub(super) enum Selection<'a> {
    Whole,
    Range(BulkRange),
    DiagnosticNand(BulkRange, NandReadMode),
    /// One page per offset: first 16 spare bytes with a reader, else main bytes.
    Pages(Option<&'a SpareReader>, &'a [u64]),
}
impl Selection<'_> {
    fn range(self, flash: &FirmwareFlash) -> BulkRange {
        match self {
            Self::Whole => BulkRange {
                address: 0,
                size: flash.window.size,
            },
            Self::Range(range) | Self::DiagnosticNand(range, _) => range,
            Self::Pages(spare, offsets) => BulkRange {
                address: 0,
                size: offsets.len() as u64 * spare.map_or_else(|| page_bytes(flash), |_| 16),
            },
        }
    }
    fn controller_mode(self) -> u32 {
        match self {
            Self::DiagnosticNand(_, NandReadMode::Uncorrected) => 1,
            _ => 0,
        }
    }
    fn allows_uncorrectable(self) -> bool {
        !matches!(self, Self::Range(_))
    }
    fn preserves_source(self) -> bool {
        !matches!(self, Self::Whole)
    }
}

/// Diagnostic comparison only; uncorrected reads do not establish data integrity.
#[derive(Clone, Copy)]
pub enum NandReadMode {
    Corrected,
    Uncorrected,
}

/// Read a bounded diagnostic NAND range with explicit correction mode. The
/// corrected control read is always required, and correction is restored after
/// each uncorrected stock call, including completed error returns.
pub async fn diagnose_nand(
    session: &mut Session,
    bulk: &FirmwareBulk,
    flash: &FirmwareFlash,
    payload: &Payload,
    image: &[u8],
    limits: Limits,
    offset: u64,
    size: u32,
    mode: NandReadMode,
    callbacks: &mut Callbacks<'_>,
) -> bulk::Result<Backup> {
    let target = enclosing(flash, offset, size)?;
    if target.address != offset || target.size != u64::from(size) {
        return Err(bulk::BulkError::Check(
            "Diagnostic range must be page aligned".into(),
        ));
    }
    let Payload::Exr2Query(p) = payload else {
        return Err(bulk::BulkError::Check(
            "Selected reader has no diagnostic NAND mode".into(),
        ));
    };
    exr2::read(
        session,
        bulk,
        flash,
        p,
        image,
        limits,
        Selection::DiagnosticNand(target, mode),
        callbacks,
    )
    .await
}

/// Stock routine returning the first 16 spare bytes of one NAND page,
/// `(page, output, event_mode, timeout) -> status`, and the checks pinning it.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SpareReader {
    pub entry: u64,
    pub checks: Vec<CodeCheck>,
}

/// Read the first 16 spare bytes of the page at each offset, in order, through
/// the EXR II reader under the stock driver lock. Like main-area reads it never
/// programs or erases; the corrected control read still runs first.
pub async fn read_spare(
    session: &mut Session,
    bulk: &FirmwareBulk,
    flash: &FirmwareFlash,
    payload: &Payload,
    image: &[u8],
    limits: Limits,
    spare: &SpareReader,
    offsets: &[u64],
) -> bulk::Result<Vec<[u8; 16]>> {
    let Payload::Exr2Query(p) = payload else {
        return Err(bulk::BulkError::Check(
            "Selected reader has no spare mode".into(),
        ));
    };
    if !page_offsets_valid(flash, offsets)
        || !spare.checks.iter().any(|c| c.address == spare.entry)
        || spare.entry > u64::from(u32::MAX)
        || !spare.checks.iter().all(|c| valid_hash(&c.sha256))
    {
        return Err(bulk::BulkError::Check(
            "Spare request or reader pin is invalid".into(),
        ));
    }
    let mut spares = vec![None; offsets.len()];
    let mut chunk = |at: u64, bytes: Vec<u8>| {
        let index = offsets
            .iter()
            .position(|&o| o == at)
            .ok_or("Unrequested spare")?;
        let bytes: [u8; 16] = bytes.try_into().map_err(|_| "Spare size differs")?;
        spares[index]
            .replace(bytes)
            .map_or(Ok(()), |_| Err("Repeated spare".into()))
    };
    let mut progress = |_, _| Ok(());
    exr2::read(
        session,
        bulk,
        flash,
        p,
        image,
        limits,
        Selection::Pages(Some(spare), offsets),
        &mut Callbacks {
            chunk: &mut chunk,
            progress: &mut progress,
        },
    )
    .await?;
    spares
        .into_iter()
        .collect::<Option<_>>()
        .ok_or_else(|| bulk::BulkError::Check("Incomplete spare read".into()))
}

fn page_bytes(flash: &FirmwareFlash) -> u64 {
    flash
        .reader
        .as_ref()
        .and_then(|reader| reader.nand.as_ref())
        .map_or(0, |nand| u64::from(nand.page_bytes))
}

fn page_offsets_valid(flash: &FirmwareFlash, offsets: &[u64]) -> bool {
    let page = page_bytes(flash);
    !offsets.is_empty()
        && offsets.len() <= 256
        && offsets
            .iter()
            .all(|&at| page != 0 && at % page == 0 && at < flash.window.size)
}

/// Corrected main bytes of each requested NAND page, one stock call per page,
/// with the pages whose call reported an ECC failure. A single-page call
/// cannot flag neighbors the way a burst does. Never programs or erases.
pub async fn read_pages(
    session: &mut Session,
    bulk: &FirmwareBulk,
    flash: &FirmwareFlash,
    payload: &Payload,
    image: &[u8],
    limits: Limits,
    offsets: &[u64],
) -> bulk::Result<(Vec<Vec<u8>>, Vec<u64>)> {
    let Payload::Exr2Query(p) = payload else {
        return Err(bulk::BulkError::Check(
            "Selected reader has no page mode".into(),
        ));
    };
    if !page_offsets_valid(flash, offsets) {
        return Err(bulk::BulkError::Check("Page request is invalid".into()));
    }
    let mut pages = vec![None; offsets.len()];
    let mut chunk = |at: u64, bytes: Vec<u8>| {
        let index = offsets
            .iter()
            .position(|&o| o == at)
            .ok_or("Unrequested page")?;
        pages[index]
            .replace(bytes)
            .map_or(Ok(()), |_| Err("Repeated page".into()))
    };
    let mut progress = |_, _| Ok(());
    let backup = exr2::read(
        session,
        bulk,
        flash,
        p,
        image,
        limits,
        Selection::Pages(None, offsets),
        &mut Callbacks {
            chunk: &mut chunk,
            progress: &mut progress,
        },
    )
    .await?;
    let pages = pages
        .into_iter()
        .collect::<Option<_>>()
        .ok_or_else(|| bulk::BulkError::Check("Incomplete page read".into()))?;
    Ok((pages, backup.uncorrectable_page_offsets))
}

/// Whether a whole-flash backup under this flash contract needs its caller to
/// prepare a service session first (`service_mode::prepare_service_session`:
/// reset guard armed, debug access enabled in configuration RAM).
///
/// The XP5 command-callback reader needs none. It refuses unless the reset
/// guard is already armed, and it borrows debug access and restores the
/// original value itself. Every other reader relies on its caller for the
/// guard, for debug access, or for both.
pub fn requires_service_session(flash: &FirmwareFlash) -> bool {
    flash.transport.as_deref() != Some(xp5::TRANSPORT)
}

pub async fn backup(
    session: &mut Session,
    bulk: &FirmwareBulk,
    flash: &FirmwareFlash,
    payload: &Payload,
    image: &[u8],
    limits: Limits,
    callbacks: &mut Callbacks<'_>,
) -> bulk::Result<Backup> {
    match payload {
        Payload::MappedE1(_) => {
            payload.validate(flash, bulk, image).map_err(|source| {
                mapped::receipt(
                    bulk::MappedPhase::Window,
                    bulk::MappedAddressSpace::FlashOffset,
                    0,
                    flash.window.size,
                    source,
                )
            })?;
            mapped::read(
                session,
                bulk,
                flash,
                limits,
                BulkRange {
                    address: 0,
                    size: flash.window.size,
                },
                callbacks,
            )
            .await
        }
        Payload::XppCommand(p) => {
            xpp::read(
                session,
                bulk,
                flash,
                p,
                image,
                limits,
                Selection::Whole,
                callbacks,
            )
            .await
        }
        Payload::Xp4Command(p) => {
            xp4::read(
                session,
                bulk,
                flash,
                p,
                image,
                limits,
                Selection::Whole,
                callbacks,
            )
            .await
        }
        Payload::Xp4StockQuery(p) => {
            xp4_stock::read(
                session,
                bulk,
                flash,
                p,
                image,
                limits,
                Selection::Whole,
                callbacks,
            )
            .await
        }
        Payload::Xp5Command(p) => {
            xp5::read(
                session,
                bulk,
                flash,
                p,
                image,
                limits,
                Selection::Whole,
                callbacks,
            )
            .await
        }
        Payload::Exr2Query(p) => {
            exr2::read(
                session,
                bulk,
                flash,
                p,
                image,
                limits,
                Selection::Whole,
                callbacks,
            )
            .await
        }
    }
}

/// Prepared code and its metadata; image bytes remain a separate binary file.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub payload: Payload,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

/// Read only the pages containing the requested logical storage bytes. The
/// processor backend checks a control page and restores its RAM and callbacks
/// before returning; it never programs or erases internal storage.
pub async fn read_range(
    session: &mut Session,
    bulk: &FirmwareBulk,
    flash: &FirmwareFlash,
    payload: &Payload,
    image: &[u8],
    limits: Limits,
    offset: u64,
    size: u32,
) -> bulk::Result<Vec<u8>> {
    let target = match payload {
        Payload::MappedE1(_) => enclosing(flash, offset, size).map_err(|source| {
            mapped::receipt(
                bulk::MappedPhase::Bounds,
                bulk::MappedAddressSpace::FlashOffset,
                offset,
                u64::from(size),
                source,
            )
        })?,
        Payload::XppCommand(_) => enclosing_alignment(flash, offset, size, xpp::READ_ALIGNMENT)?,
        Payload::Xp4Command(_) => enclosing_alignment(flash, offset, size, xp4::READ_ALIGNMENT)?,
        Payload::Xp4StockQuery(_) => {
            enclosing_alignment(flash, offset, size, xp4_stock::READ_ALIGNMENT)?
        }
        _ => enclosing(flash, offset, size)?,
    };
    match payload {
        Payload::MappedE1(_) => payload.validate(flash, bulk, image).map_err(|source| {
            mapped::receipt(
                bulk::MappedPhase::Window,
                bulk::MappedAddressSpace::FlashOffset,
                offset,
                u64::from(size),
                source,
            )
        })?,
        _ => payload.validate(flash, bulk, image)?,
    }
    let mut data = vec![0; size as usize];
    let mut spans = std::collections::BTreeMap::<u64, u64>::new();
    let mut delivered = 0u64;
    let mut chunk = |at: u64, bytes: Vec<u8>| {
        let first = offset.max(at);
        let last = (offset + u64::from(size)).min(at + bytes.len() as u64);
        if first < last {
            if spans
                .range(..=first)
                .next_back()
                .is_some_and(|(_, end)| *end > first)
                || spans
                    .range(first..)
                    .next()
                    .is_some_and(|(start, _)| *start < last)
            {
                return Err("Overlapping flash range".into());
            }
            data[(first - offset) as usize..(last - offset) as usize]
                .copy_from_slice(&bytes[(first - at) as usize..(last - at) as usize]);
            spans.insert(first, last);
            delivered += last - first;
        }
        Ok(())
    };
    let mut progress = |_, _| Ok(());
    let mut callbacks = Callbacks {
        chunk: &mut chunk,
        progress: &mut progress,
    };
    let report = match payload {
        Payload::MappedE1(_) => {
            mapped::read(session, bulk, flash, limits, target, &mut callbacks).await?
        }
        Payload::XppCommand(p) => {
            xpp::read(
                session,
                bulk,
                flash,
                p,
                image,
                limits,
                Selection::Range(target),
                &mut callbacks,
            )
            .await?
        }
        Payload::Xp4Command(p) => {
            xp4::read(
                session,
                bulk,
                flash,
                p,
                image,
                limits,
                Selection::Range(target),
                &mut callbacks,
            )
            .await?
        }
        Payload::Xp4StockQuery(p) => {
            xp4_stock::read(
                session,
                bulk,
                flash,
                p,
                image,
                limits,
                Selection::Range(target),
                &mut callbacks,
            )
            .await?
        }
        Payload::Xp5Command(p) => {
            xp5::read(
                session,
                bulk,
                flash,
                p,
                image,
                limits,
                Selection::Range(target),
                &mut callbacks,
            )
            .await?
        }
        Payload::Exr2Query(p) => {
            exr2::read(
                session,
                bulk,
                flash,
                p,
                image,
                limits,
                Selection::Range(target),
                &mut callbacks,
            )
            .await?
        }
    };
    if !report.uncorrectable_page_offsets.is_empty() {
        return Err(bulk::BulkError::Check(
            "Requested flash range has uncorrectable NAND pages".into(),
        ));
    }
    if delivered != u64::from(size) {
        return Err(bulk::BulkError::Check("Incomplete flash range".into()));
    }
    Ok(data)
}

fn enclosing(flash: &FirmwareFlash, offset: u64, size: u32) -> bulk::Result<BulkRange> {
    let alignment = u64::from(flash.reader.as_ref().map_or(1, |reader| reader.alignment));
    enclosing_alignment(flash, offset, size, alignment)
}

fn enclosing_alignment(
    flash: &FirmwareFlash,
    offset: u64,
    size: u32,
    alignment: u64,
) -> bulk::Result<BulkRange> {
    let end = offset
        .checked_add(u64::from(size))
        .ok_or_else(|| bulk::BulkError::Check("Flash range overflow".into()))?;
    if size == 0 || alignment == 0 || end > flash.window.size {
        return Err(bulk::BulkError::Check(
            "Flash range is outside storage".into(),
        ));
    }
    let first = offset / alignment * alignment;
    let last = end
        .div_ceil(alignment)
        .checked_mul(alignment)
        .filter(|last| *last <= flash.window.size)
        .ok_or_else(|| bulk::BulkError::Check("Flash page exceeds storage".into()))?;
    Ok(BulkRange {
        address: first,
        size: last - first,
    })
}

fn valid_hash(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(super) fn read_pieces(
    target: BulkRange,
    capacity: u64,
    update_size: u64,
    total: u64,
) -> Vec<(u64, u64)> {
    if target.address == 0 && target.size == total {
        xp5::pieces(total, capacity, update_size)
    } else {
        (target.address..target.address + target.size)
            .step_by(capacity as usize)
            .map(|at| (at, capacity.min(target.address + target.size - at)))
            .collect()
    }
}

#[cfg(feature = "artifact-build")]
pub mod build;
