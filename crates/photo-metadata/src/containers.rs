use crate::{Error, Result, slice};
use std::borrow::Cow;

pub(crate) fn jpeg_exif(b: &[u8]) -> Result<Option<(usize, usize)>> {
    scan_jpeg_exif(b, false)
}
pub(crate) fn jpeg_prefix_exif(b: &[u8]) -> Result<Option<(usize, usize)>> {
    scan_jpeg_exif(b, true)
}
fn scan_jpeg_exif(b: &[u8], first_only: bool) -> Result<Option<(usize, usize)>> {
    if !b.starts_with(&[255, 216]) {
        return Err(Error::Invalid("JPEG header"));
    }
    let mut p = 2;
    let mut found = None;
    loop {
        if *b.get(p).ok_or(Error::Invalid("JPEG marker"))? != 255 {
            return Err(Error::Invalid("JPEG marker"));
        }
        while b.get(p) == Some(&255) {
            p += 1;
        }
        let marker = *b.get(p).ok_or(Error::Invalid("JPEG marker"))?;
        p += 1;
        if marker == 0xda || marker == 0xd9 {
            return Ok(found);
        }
        if marker == 1 || (0xd0..=0xd7).contains(&marker) {
            continue;
        }
        let len = u16::from_be_bytes(slice(b, p, 2)?.try_into().unwrap()) as usize;
        if len < 2 {
            return Err(Error::Invalid("JPEG segment length"));
        }
        let body = slice(b, p + 2, len - 2)?;
        if marker == 0xe1 && body.starts_with(b"Exif\0\0") {
            if found.is_some() {
                return Err(Error::Invalid("multiple EXIF segments"));
            }
            found = Some((p - 2, p + len));
            if first_only {
                return Ok(found);
            }
        }
        p += len;
    }
}
pub(crate) fn extract(b: &[u8]) -> Result<Cow<'_, [u8]>> {
    if b.starts_with(b"II") || b.starts_with(b"MM") {
        return Ok(Cow::Borrowed(b));
    }
    if b.starts_with(&[255, 216]) {
        let (a, z) = jpeg_exif(b)?.ok_or(Error::MissingExif)?;
        return Ok(Cow::Borrowed(&b[a + 10..z]));
    }
    if b.starts_with(b"FUJIFILMCCD-RAW ") {
        let range =
            crate::raf_preview_range(b, u32::try_from(b.len()).map_err(|_| Error::TooLarge)?)?;
        let preview = &b[range.start as usize..range.end as usize];
        if !preview.starts_with(&[255, 216]) {
            return Err(Error::Invalid("RAF preview must be JPEG"));
        }
        return extract(preview);
    }
    heif(b).map(Cow::Owned)
}
fn boxes(mut b: &[u8]) -> Result<Vec<([u8; 4], &[u8])>> {
    let mut out = Vec::new();
    // The X-T50 zero-fills a HIF to the next 512-byte boundary after its last box.
    while b.iter().any(|&byte| byte != 0) {
        let size = u32::from_be_bytes(slice(b, 0, 4)?.try_into().unwrap());
        let kind = slice(b, 4, 4)?.try_into().unwrap();
        let (size, header) = match size {
            0 => (b.len(), 8),
            1 => (
                usize::try_from(u64::from_be_bytes(slice(b, 8, 8)?.try_into().unwrap()))
                    .map_err(|_| Error::TooLarge)?,
                16,
            ),
            n => (n as usize, 8),
        };
        if size < header {
            return Err(Error::Invalid("BMFF box size"));
        }
        out.push((kind, slice(b, header, size - header)?));
        b = &b[size..];
    }
    Ok(out)
}
/// Read the primary item's untransformed spatial extents from a HEIF prefix.
///
/// Inspects at most 64 KiB and requires a complete, explicitly sized `meta`
/// before any incomplete box. Image payloads following `meta` need not be
/// present. Resolves `pitm` → `ipma` → `ipco`/`ispe`; never selects the first
/// thumbnail's dimensions. Returns the stored extents, before rotation or
/// clean-aperture cropping, not decoder/display dimensions. Rejects ambiguous
/// associations, unknown versions and missing metadata.
///
/// Wire fields independently implemented against
/// [libheif's box parsers](https://github.com/strukturag/libheif/blob/12a259a5882dd99d45ec5fc77e296a3b620d1e2e/libheif/box.cc#L1471)
/// (`pitm`, `ipma`, `ispe`) and the
/// [HEIF property definitions](https://nokiatech.github.io/heif/technical.html#properties-of-images).
pub fn heif_primary_dimensions(prefix: &[u8]) -> Result<(u32, u32)> {
    let mut rest = &prefix[..prefix.len().min(64 * 1024)];
    if slice(rest, 4, 4)? != b"ftyp" {
        return Err(Error::Invalid("HEIF file type box"));
    }
    loop {
        let size = u32::from_be_bytes(slice(rest, 0, 4)?.try_into().unwrap());
        let size = match size {
            0 => return Err(Error::Unsupported("open-ended prefix box")),
            1 => usize::try_from(u64::from_be_bytes(slice(rest, 8, 8)?.try_into().unwrap()))
                .map_err(|_| Error::TooLarge)?,
            n => n as usize,
        };
        let complete = slice(rest, 0, size)?;
        let parsed = boxes(complete)?;
        if parsed.len() != 1 {
            return Err(Error::Invalid("prefix box size"));
        }
        let (kind, body) = parsed[0];
        if &kind == b"meta" {
            return primary_extents(body);
        }
        rest = &rest[size..];
    }
}

fn unique_box<'a>(list: &[([u8; 4], &'a [u8])], kind: &[u8; 4]) -> Result<&'a [u8]> {
    let mut matches = list.iter().filter(|(k, _)| k == kind);
    let body = matches
        .next()
        .ok_or(Error::Invalid("missing HEIF dimension box"))?
        .1;
    if matches.next().is_some() {
        return Err(Error::Invalid("duplicate HEIF dimension box"));
    }
    Ok(body)
}

fn primary_extents(meta: &[u8]) -> Result<(u32, u32)> {
    if slice(meta, 0, 4)? != [0; 4] {
        return Err(Error::Unsupported("meta version or flags"));
    }
    let children = boxes(&meta[4..])?;
    let pitm = unique_box(&children, b"pitm")?;
    let header = slice(pitm, 0, 4)?;
    if header[0] > 1 || header[1..] != [0; 3] {
        return Err(Error::Unsupported("pitm version or flags"));
    }
    let mut cursor = 4;
    let primary = number(pitm, &mut cursor, if header[0] == 0 { 2 } else { 4 })?;
    if primary == 0 || cursor != pitm.len() {
        return Err(Error::Invalid("primary item identifier"));
    }
    let iprp = boxes(unique_box(&children, b"iprp")?)?;
    let properties = boxes(unique_box(&iprp, b"ipco")?)?;
    let mut dimensions = None;
    let mut primary_seen = false;
    for (_, ipma) in iprp.iter().filter(|(kind, _)| kind == b"ipma") {
        let header = slice(ipma, 0, 4)?;
        if header[0] > 1 || header[1] != 0 || header[2] != 0 || header[3] > 1 {
            return Err(Error::Unsupported("ipma version or flags"));
        }
        let wide = header[3] == 1;
        let mut cursor = 4;
        let count = number(ipma, &mut cursor, 4)?;
        // Every entry needs an item ID and association count, even if empty.
        let id_width = if header[0] == 0 { 2 } else { 4 };
        if count > ((ipma.len() - cursor) / (id_width + 1)) as u64 {
            return Err(Error::Invalid("ipma entry count"));
        }
        for _ in 0..count {
            let id = number(ipma, &mut cursor, id_width)?;
            if id == primary && std::mem::replace(&mut primary_seen, true) {
                return Err(Error::Invalid("duplicate primary property association"));
            }
            let associations = number(ipma, &mut cursor, 1)?;
            for _ in 0..associations {
                let index = number(ipma, &mut cursor, if wide { 2 } else { 1 })?
                    & if wide { 0x7fff } else { 0x7f };
                if index == 0 {
                    continue;
                }
                let (kind, value) = properties
                    .get(index as usize - 1)
                    .ok_or(Error::Invalid("HEIF property index"))?;
                if id != primary || kind != b"ispe" {
                    continue;
                }
                if value.len() != 12 || value[..4] != [0; 4] {
                    return Err(Error::Unsupported("ispe version or length"));
                }
                let width = u32::from_be_bytes(value[4..8].try_into().unwrap());
                let height = u32::from_be_bytes(value[8..12].try_into().unwrap());
                if width == 0 || height == 0 || dimensions.replace((width, height)).is_some() {
                    return Err(Error::Invalid("ambiguous or zero HEIF extents"));
                }
            }
        }
        if cursor != ipma.len() {
            return Err(Error::Invalid("trailing ipma data"));
        }
    }
    dimensions.ok_or(Error::Invalid("primary image has no spatial extents"))
}

fn number(b: &[u8], p: &mut usize, n: usize) -> Result<u64> {
    if n > 8 {
        return Err(Error::Unsupported("HEIF integer width"));
    }
    let mut v = 0;
    for x in slice(b, *p, n)? {
        v = (v << 8) | u64::from(*x)
    }
    *p += n;
    Ok(v)
}
fn heif(b: &[u8]) -> Result<Vec<u8>> {
    let top = boxes(b)?;
    if !top.iter().any(|(k, _)| k == b"ftyp") {
        return Err(Error::Unsupported("image container"));
    }
    let meta = top
        .iter()
        .find(|(k, _)| k == b"meta")
        .ok_or(Error::MissingExif)?
        .1;
    let children = boxes(slice(
        meta,
        4,
        meta.len().checked_sub(4).ok_or(Error::Invalid("meta"))?,
    )?)?;
    let iinf = children
        .iter()
        .find(|(k, _)| k == b"iinf")
        .ok_or(Error::MissingExif)?
        .1;
    let skip = if *iinf.first().ok_or(Error::Invalid("iinf"))? == 0 {
        6
    } else {
        8
    };
    let infos = boxes(slice(
        iinf,
        skip,
        iinf.len().checked_sub(skip).ok_or(Error::Invalid("iinf"))?,
    )?)?;
    let mut id = None;
    for (k, v) in infos {
        if &k != b"infe" {
            continue;
        }
        let version = *v.first().ok_or(Error::Invalid("infe"))?;
        let mut p = 4;
        let width = match version {
            2 => 2,
            3 => 4,
            _ => continue,
        };
        let candidate = number(v, &mut p, width)?;
        p += 2;
        if slice(v, p, 4)? == b"Exif" && id.replace(candidate).is_some() {
            return Err(Error::Unsupported("multiple HEIF Exif items"));
        }
    }
    let id = id.ok_or(Error::MissingExif)?;
    let loc = children
        .iter()
        .find(|(k, _)| k == b"iloc")
        .ok_or(Error::MissingExif)?
        .1;
    let version = *loc.first().ok_or(Error::Invalid("iloc"))?;
    if version > 2 {
        return Err(Error::Unsupported("iloc version"));
    }
    let a = *loc.get(4).ok_or(Error::Invalid("iloc"))?;
    let c = *loc.get(5).ok_or(Error::Invalid("iloc"))?;
    let mut p = 6;
    let count = number(loc, &mut p, if version < 2 { 2 } else { 4 })?;
    for _ in 0..count {
        let candidate = number(loc, &mut p, if version < 2 { 2 } else { 4 })?;
        let method = if version > 0 {
            number(loc, &mut p, 2)? & 15
        } else {
            0
        };
        let reference = number(loc, &mut p, 2)?;
        let base = number(loc, &mut p, (c >> 4) as usize)?;
        let extents = number(loc, &mut p, 2)?;
        let mut out = Vec::new();
        for _ in 0..extents {
            if version > 0 {
                number(loc, &mut p, (c & 15) as usize)?;
            }
            let offset = number(loc, &mut p, (a >> 4) as usize)?;
            let len = number(loc, &mut p, (a & 15) as usize)?;
            if candidate == id {
                if reference != 0 {
                    return Err(Error::Unsupported("external HEIF item"));
                }
                let data = match method {
                    0 => b,
                    1 => {
                        children
                            .iter()
                            .find(|(k, _)| k == b"idat")
                            .ok_or(Error::Invalid("missing idat"))?
                            .1
                    }
                    _ => return Err(Error::Unsupported("HEIF construction method")),
                };
                if len == 0 {
                    return Err(Error::Unsupported("unbounded HEIF extent"));
                }
                let start = usize::try_from(base.checked_add(offset).ok_or(Error::TooLarge)?)
                    .map_err(|_| Error::TooLarge)?;
                let len = usize::try_from(len).map_err(|_| Error::TooLarge)?;
                if out.len().checked_add(len).ok_or(Error::TooLarge)? > b.len() {
                    return Err(Error::TooLarge);
                }
                out.extend_from_slice(slice(data, start, len)?);
            }
        }
        if candidate == id {
            let offset = u32::from_be_bytes(slice(&out, 0, 4)?.try_into().unwrap()) as usize;
            return Ok(slice(
                &out,
                4usize.checked_add(offset).ok_or(Error::TooLarge)?,
                out.len()
                    .checked_sub(4 + offset)
                    .ok_or(Error::Invalid("Exif item offset"))?,
            )?
            .to_vec());
        }
    }
    Err(Error::MissingExif)
}

/// Append a replacement Exif item in a new mdat and patch its existing iloc.
/// Supports a single, local, file-offset extent with 32/64-bit offset and length.
/// Other construction methods and layouts are rejected before producing output.
pub(crate) fn rewrite_heif(b: &[u8], tiff: &[u8]) -> Result<Vec<u8>> {
    let top = boxes(b)?;
    // A size-zero final box would swallow an appended mdat.
    let mut pos = 0;
    for (_, body) in &top {
        let size = u32::from_be_bytes(slice(b, pos, 4)?.try_into().unwrap());
        if size == 0 {
            return Err(Error::Unsupported("open-ended BMFF box"));
        }
        pos += body.len() + if size == 1 { 16 } else { 8 };
    }
    // Zero padding left before the appended mdat would read as an open-ended box.
    let b = &b[..pos];
    let meta = top
        .iter()
        .find(|(k, _)| k == b"meta")
        .ok_or(Error::MissingExif)?
        .1;
    let children = boxes(slice(
        meta,
        4,
        meta.len().checked_sub(4).ok_or(Error::Invalid("meta"))?,
    )?)?;
    let iinf = children
        .iter()
        .find(|(k, _)| k == b"iinf")
        .ok_or(Error::MissingExif)?
        .1;
    let skip = if *iinf.first().ok_or(Error::Invalid("iinf"))? == 0 {
        6
    } else {
        8
    };
    let mut id = None;
    for (kind, v) in boxes(slice(
        iinf,
        skip,
        iinf.len().checked_sub(skip).ok_or(Error::Invalid("iinf"))?,
    )?)? {
        if &kind != b"infe" {
            continue;
        }
        let version = *v.first().ok_or(Error::Invalid("infe"))?;
        let width = match version {
            2 => 2,
            3 => 4,
            _ => continue,
        };
        let mut p = 4;
        let candidate = number(v, &mut p, width)?;
        p += 2;
        if slice(v, p, 4)? == b"Exif" && id.replace(candidate).is_some() {
            return Err(Error::Unsupported("multiple HEIF Exif items"));
        }
    }
    let id = id.ok_or(Error::MissingExif)?;
    let loc = children
        .iter()
        .find(|(k, _)| k == b"iloc")
        .ok_or(Error::MissingExif)?
        .1;
    let loc_start = loc.as_ptr() as usize - b.as_ptr() as usize;
    let version = *loc.first().ok_or(Error::Invalid("iloc"))?;
    if version > 2 {
        return Err(Error::Unsupported("iloc version"));
    }
    let a = *loc.get(4).ok_or(Error::Invalid("iloc"))?;
    let c = *loc.get(5).ok_or(Error::Invalid("iloc"))?;
    let ow = (a >> 4) as usize;
    let lw = (a & 15) as usize;
    if !matches!(ow, 4 | 8) || !matches!(lw, 4 | 8) {
        return Err(Error::Unsupported("HEIF writable extent widths"));
    }
    let mut p = 6;
    let count = number(loc, &mut p, if version < 2 { 2 } else { 4 })?;
    for _ in 0..count {
        let candidate = number(loc, &mut p, if version < 2 { 2 } else { 4 })?;
        let method = if version > 0 {
            number(loc, &mut p, 2)? & 15
        } else {
            0
        };
        let reference = number(loc, &mut p, 2)?;
        let base = number(loc, &mut p, (c >> 4) as usize)?;
        let extents = number(loc, &mut p, 2)?;
        for _ in 0..extents {
            if version > 0 {
                number(loc, &mut p, (c & 15) as usize)?;
            }
            let op = p;
            number(loc, &mut p, ow)?;
            let lp = p;
            number(loc, &mut p, lw)?;
            if candidate == id {
                if method != 0 || reference != 0 || extents != 1 {
                    return Err(Error::Unsupported("HEIF writable extent layout"));
                }
                let offset = (b.len() as u64)
                    .checked_add(8)
                    .and_then(|v| v.checked_sub(base))
                    .ok_or(Error::TooLarge)?;
                let length = (tiff.len() as u64).checked_add(4).ok_or(Error::TooLarge)?;
                let size = u32::try_from(length + 8).map_err(|_| Error::TooLarge)?;
                if ow == 4 && offset > u64::from(u32::MAX) {
                    return Err(Error::TooLarge);
                }
                let mut out = b.to_vec();
                out[loc_start + op..loc_start + op + ow]
                    .copy_from_slice(&offset.to_be_bytes()[8 - ow..]);
                out[loc_start + lp..loc_start + lp + lw]
                    .copy_from_slice(&length.to_be_bytes()[8 - lw..]);
                out.extend(size.to_be_bytes());
                out.extend(b"mdat");
                out.extend([0; 4]);
                out.extend(tiff);
                return Ok(out);
            }
        }
    }
    Err(Error::MissingExif)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn bx(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend(kind);
        out.extend(body);
        out
    }
    fn fixture() -> Vec<u8> {
        let mut infe = vec![2, 0, 0, 0, 0, 1, 0, 0];
        infe.extend(b"Exif");
        infe.push(0);
        let mut iinf = vec![0, 0, 0, 0, 0, 1];
        iinf.extend(bx(b"infe", &infe));
        let mut iloc = vec![0, 0, 0, 0, 0x44, 0, 0, 1, 0, 1, 0, 0, 0, 1];
        iloc.extend([0; 4]);
        iloc.extend(18u32.to_be_bytes());
        let make_meta = |iloc: &[u8]| {
            let mut meta = vec![0; 4];
            meta.extend(bx(b"iinf", &iinf));
            meta.extend(bx(b"iloc", iloc));
            bx(b"meta", &meta)
        };
        let mut out = bx(b"ftyp", b"heic\0\0\0\0heic");
        let start = out.len() + make_meta(&iloc).len() + 8;
        iloc[14..18].copy_from_slice(&(start as u32).to_be_bytes());
        out.extend(make_meta(&iloc));
        let mut item = vec![0; 4];
        item.extend(b"II*\0\x08\0\0\0\0\0\0\0\0\0");
        out.extend(bx(b"mdat", &item));
        out.extend(bx(b"mdat", b"opaque encoded image"));
        out
    }
    #[test]
    fn heif_read_write_preserves_image_and_old_exif() {
        let b = fixture();
        assert!(crate::read(&b).unwrap().gps.is_empty());
        let location = crate::Location {
            latitude: 48.0,
            longitude: 2.0,
            altitude_meters: None,
        };
        let out = crate::write_heif_gps(&b, location).unwrap();
        assert_eq!(crate::read(&out).unwrap().gps.len(), 5);
        // Only iloc offset/length bytes change in the old file.
        let diffs: Vec<_> = b
            .iter()
            .zip(&out)
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(i, _)| i)
            .collect();
        assert!(!diffs.is_empty());
        assert!(diffs.last().unwrap() - diffs.first().unwrap() < 8);
        assert!(out.windows(20).any(|v| v == b"opaque encoded image"));
        for n in 0..b.len() {
            let _ = crate::read(&b[..n]);
        }
    }
    #[test]
    fn heif_detailed_gps_roundtrip() {
        let b = fixture();
        let details = crate::GpsDetails {
            horizontal_error_meters: Some(1.25),
            ..crate::GpsDetails::from(crate::Location {
                latitude: 1.0,
                longitude: 2.0,
                altitude_meters: None,
            })
        };
        let out = crate::write_gps_details(&b, details).unwrap();
        assert_eq!(
            crate::read(&out).unwrap().gps_details().unwrap(),
            Some(details)
        );
        assert!(out.windows(20).any(|v| v == b"opaque encoded image"));
        let diffs: Vec<_> = b
            .iter()
            .zip(&out)
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(i, _)| i)
            .collect();
        assert!(diffs.last().unwrap() - diffs.first().unwrap() < 8);
    }
    #[test]
    fn heif_zero_padding_after_the_last_box_is_dropped() {
        let location = crate::Location {
            latitude: 48.0,
            longitude: 2.0,
            altitude_meters: None,
        };
        let unpadded = fixture();
        let expected = crate::write_heif_gps(&unpadded, location).unwrap();
        // 7 zeros cannot hold a box header; 8 would read as an open-ended box.
        for padding in [1, 7, 8, 511] {
            let mut b = unpadded.clone();
            b.resize(unpadded.len() + padding, 0);
            assert_eq!(crate::read(&b), crate::read(&unpadded), "{padding}");
            assert_eq!(
                crate::write_heif_gps(&b, location).as_ref(),
                Ok(&expected),
                "{padding}"
            );
        }
        let mut open_ended = unpadded.clone();
        open_ended.extend(b"\0\0\0\0mdat");
        assert_eq!(
            crate::write_heif_gps(&open_ended, location),
            Err(Error::Unsupported("open-ended BMFF box"))
        );
        let mut trailing = unpadded;
        trailing.extend([0, 0, 1]);
        assert_eq!(
            crate::read(&trailing),
            Err(Error::Invalid("truncated data"))
        );
    }
    #[test]
    fn invalid_box_sizes_are_errors() {
        assert!(boxes(b"\0\0\0\x04free").is_err());
        assert!(boxes(b"\0\0\0\x20free").is_err());
    }
}
