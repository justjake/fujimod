//! Borrowed JPEG-compressed EXIF IFD1 thumbnails; see THUMBNAIL.md.
use crate::{Error, Result, Tiff, containers, raf_preview_range, slice};

const MAX_SCAN: usize = 1024 * 1024;
/// Extract an embedded thumbnail from a JPEG or RAF prefix without copying it.
/// Only the first complete EXIF APP1 is inspected. Unsupported containers and
/// absent thumbnails return None; truncated or contradictory metadata errors.
pub fn embedded_thumbnail(prefix: &[u8], file_size: u32) -> Result<Option<&[u8]>> {
    if prefix.len() > file_size as usize {
        return Err(Error::Invalid("prefix exceeds declared file size"));
    }
    let jpeg = if prefix.starts_with(b"FUJIFILMCCD-RAW ") {
        let range = raf_preview_range(prefix, file_size)?;
        let start = range.start as usize;
        if start >= prefix.len() {
            return Ok(None);
        }
        &prefix[start..prefix.len().min(range.end as usize)]
    } else if prefix.starts_with(&[255, 216]) {
        prefix
    } else {
        return Ok(None);
    };
    let jpeg = &jpeg[..jpeg.len().min(MAX_SCAN)];
    let Some((start, end)) = containers::jpeg_prefix_exif(jpeg)? else {
        return Ok(None);
    };
    let t = Tiff::new(&jpeg[start + 10..end])?;
    let first = t.u32(4)? as usize;
    if first == 0 {
        return Ok(None);
    }
    let first_end = ifd_end(&t, first)?;
    let next = t.u32(first_end - 4)? as usize;
    if next == 0 {
        return Ok(None);
    }
    let next_end = ifd_end(&t, next)?;
    if next < first_end && first < next_end {
        return Err(Error::Invalid("overlapping thumbnail directories"));
    }
    let mut offset = None;
    let mut length = None;
    let mut compression = None;
    for n in 0..t.u16(next)? as usize {
        let at = next + 2 + n * 12;
        let tag = t.u16(at)?;
        if !matches!(tag, 0x0103 | 0x0201 | 0x0202) {
            continue;
        }
        let target = match tag {
            0x0103 => &mut compression,
            0x0201 => &mut offset,
            _ => &mut length,
        };
        if target.is_some() {
            return Err(Error::Invalid("duplicate thumbnail tag"));
        }
        if t.u32(at + 4)? != 1 || t.u16(at + 2)? != if tag == 0x0103 { 3 } else { 4 } {
            return Err(Error::Invalid("thumbnail tag type or count"));
        }
        *target = Some(if tag == 0x0103 {
            u32::from(t.u16(at + 8)?)
        } else {
            t.u32(at + 8)?
        });
    }
    if compression.is_some_and(|c| c != 6) {
        return Ok(None);
    }
    let (offset, length) = match (offset, length) {
        (None, None) => return Ok(None),
        (Some(a), Some(b)) => (a as usize, b as usize),
        _ => return Err(Error::Invalid("incomplete thumbnail location")),
    };
    let finish = offset.checked_add(length).ok_or(Error::TooLarge)?;
    if offset < 8
        || length < 4
        || (offset < first_end && first < finish)
        || (offset < next_end && next < finish)
    {
        return Err(Error::Invalid("thumbnail overlaps TIFF structure"));
    }
    let thumbnail = slice(t.bytes, offset, length)?;
    if !thumbnail.starts_with(&[255, 216]) || !thumbnail.ends_with(&[255, 217]) {
        return Err(Error::Invalid("thumbnail JPEG boundary"));
    }
    Ok(Some(thumbnail))
}
fn ifd_end(t: &Tiff<'_>, at: usize) -> Result<usize> {
    if at < 8 {
        return Err(Error::Invalid("thumbnail IFD offset"));
    }
    let length = 2 + 12 * usize::from(t.u16(at)?) + 4;
    slice(t.bytes, at, length)?;
    at.checked_add(length).ok_or(Error::TooLarge)
}
