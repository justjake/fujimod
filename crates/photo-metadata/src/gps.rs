use crate::{Error, Result, Tiff, containers};
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Location {
    pub latitude: f64,
    pub longitude: f64,
    pub altitude_meters: Option<f64>,
}
impl Location {
    pub fn validate(self) -> Result<Self> {
        if !self.latitude.is_finite()
            || self.latitude.abs() > 90.0
            || !self.longitude.is_finite()
            || self.longitude.abs() > 180.0
            || self
                .altitude_meters
                .is_some_and(|v| !v.is_finite() || v.abs() > 4_000_000.0)
        {
            return Err(Error::Invalid("GPS coordinate"));
        }
        Ok(self)
    }
}
fn u16b(v: u16, l: bool) -> [u8; 2] {
    if l { v.to_le_bytes() } else { v.to_be_bytes() }
}
fn u32b(v: u32, l: bool) -> [u8; 4] {
    if l { v.to_le_bytes() } else { v.to_be_bytes() }
}
fn entry(tag: u16, kind: u16, count: u32, value: [u8; 4], l: bool) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(u16b(tag, l));
    b.extend(u16b(kind, l));
    b.extend(u32b(count, l));
    b.extend(value);
    b
}
/// Append a replacement IFD0 and GPS IFD. Original payloads and their offsets
/// remain unchanged, including thumbnails, unknown tags and MakerNotes.
/// Previous GPS bytes remain in the file; this is not a location erasure API.
pub fn write_tiff_gps(bytes: &[u8], location: Location) -> Result<Vec<u8>> {
    write_tiff(bytes, location, None)
}
pub(crate) fn write_tiff(
    bytes: &[u8],
    location: Location,
    details: Option<&crate::GpsDetails>,
) -> Result<Vec<u8>> {
    let location = location.validate()?;
    let t = Tiff::new(bytes)?;
    let l = t.little;
    let extra = details
        .map(|d| d.fields(l))
        .transpose()?
        .unwrap_or_default();
    let at = t.u32(4)? as usize;
    let original = t.fields(at)?;
    let count = t.u16(at)? as usize;
    let mut entries = Vec::new();
    for i in 0..count {
        let e = at + 2 + 12 * i;
        if t.u16(e)? != 0x8825 {
            entries.push(bytes[e..e + 12].to_vec())
        }
    }
    let next = t.u32(at + 2 + 12 * count)?;
    let mut out = bytes.to_vec();
    if !out.len().is_multiple_of(2) {
        out.push(0)
    }
    let root = u32::try_from(out.len()).map_err(|_| Error::TooLarge)?;
    let gps = root
        .checked_add(u32::try_from(2 + 12 * (entries.len() + 1) + 4).map_err(|_| Error::TooLarge)?)
        .ok_or(Error::TooLarge)?;
    entries.push(entry(0x8825, 4, 1, u32b(gps, l), l));
    entries.sort_by_key(|e| {
        if l {
            u16::from_le_bytes([e[0], e[1]])
        } else {
            u16::from_be_bytes([e[0], e[1]])
        }
    });
    out.extend(u16b(
        u16::try_from(entries.len()).map_err(|_| Error::TooLarge)?,
        l,
    ));
    for e in entries {
        out.extend(e)
    }
    out.extend(u32b(next, l));
    let mut retained = Vec::new();
    if let Some(pointer) = original.get(&0x8825) {
        let old_gps = t.pointer(pointer)?;
        t.fields(old_gps)?;
        let last_replaced_tag = if details.is_some() { 31 } else { 6 };
        for i in 0..t.u16(old_gps)? as usize {
            let e = old_gps + 2 + 12 * i;
            if t.u16(e)? > last_replaced_tag {
                retained.push(bytes[e..e + 12].to_vec());
            }
        }
    }
    let n = (retained.len() + extra.len()) as u32
        + if location.altitude_meters.is_some() {
            7
        } else {
            5
        };
    let mut data = Vec::new();
    let base = gps.checked_add(2 + 12 * n + 4).ok_or(Error::TooLarge)?;
    base.checked_add(56).ok_or(Error::TooLarge)?;
    if n > u32::from(u16::MAX) {
        return Err(Error::TooLarge);
    }
    let mut gps_entries = vec![entry(0, 1, 4, [2, 3, 0, 0], l)];
    for (tag, value, positive, negative) in [
        (1, location.latitude, b'N', b'S'),
        (3, location.longitude, b'E', b'W'),
    ] {
        gps_entries.push(entry(
            tag,
            2,
            2,
            [
                if value.is_sign_negative() {
                    negative
                } else {
                    positive
                },
                0,
                0,
                0,
            ],
            l,
        ));
        gps_entries.push(entry(tag + 1, 5, 3, u32b(base + data.len() as u32, l), l));
        let total = (value.abs() * 3_600_000_000.0).round() as u64;
        for (num, den) in [
            (total / 3_600_000_000, 1),
            (total / 60_000_000 % 60, 1),
            (total % 60_000_000, 1_000_000),
        ] {
            data.extend(u32b(num as u32, l));
            data.extend(u32b(den, l));
        }
    }
    if let Some(alt) = location.altitude_meters {
        gps_entries.push(entry(
            5,
            1,
            1,
            [u8::from(alt.is_sign_negative()), 0, 0, 0],
            l,
        ));
        gps_entries.push(entry(6, 5, 1, u32b(base + data.len() as u32, l), l));
        data.extend(u32b((alt.abs() * 1000.0).round() as u32, l));
        data.extend(u32b(1000, l));
    }
    for field in extra {
        let value = if field.bytes.len() <= 4 {
            let mut inline = [0; 4];
            inline[..field.bytes.len()].copy_from_slice(&field.bytes);
            inline
        } else {
            let offset = base
                .checked_add(u32::try_from(data.len()).map_err(|_| Error::TooLarge)?)
                .ok_or(Error::TooLarge)?;
            data.extend(field.bytes);
            if !data.len().is_multiple_of(2) {
                data.push(0);
            }
            u32b(offset, l)
        };
        gps_entries.push(entry(field.tag, field.kind, field.count, value, l));
    }
    base.checked_add(u32::try_from(data.len()).map_err(|_| Error::TooLarge)?)
        .ok_or(Error::TooLarge)?;
    gps_entries.extend(retained);
    gps_entries.sort_by_key(|e| {
        if l {
            u16::from_le_bytes([e[0], e[1]])
        } else {
            u16::from_be_bytes([e[0], e[1]])
        }
    });
    out.extend(u16b(n as u16, l));
    for e in gps_entries {
        out.extend(e)
    }
    out.extend(u32b(0, l));
    out.extend(data);
    out[4..8].copy_from_slice(&u32b(root, l));
    Ok(out)
}
/// Replace or insert the EXIF APP1 segment, preserving every other byte.
/// Rejects duplicate EXIF segments and segments exceeding JPEG's 64 KiB limit.
pub fn write_jpeg_gps(bytes: &[u8], location: Location) -> Result<Vec<u8>> {
    write_jpeg(bytes, location, None)
}
pub(crate) fn write_jpeg(
    bytes: &[u8],
    location: Location,
    details: Option<&crate::GpsDetails>,
) -> Result<Vec<u8>> {
    let range = containers::jpeg_exif(bytes)?;
    let empty = b"II*\0\x08\0\0\0\0\0\0\0\0\0";
    let old = range.map(|(a, z)| &bytes[a + 10..z]).unwrap_or(empty);
    let tiff = write_tiff(old, location, details)?;
    let length = u16::try_from(tiff.len() + 8).map_err(|_| Error::TooLarge)?;
    let (start, end) = range.unwrap_or((2, 2));
    let mut out = bytes[..start].to_vec();
    out.extend([255, 225]);
    out.extend(length.to_be_bytes());
    out.extend(b"Exif\0\0");
    out.extend(tiff);
    out.extend_from_slice(&bytes[end..]);
    Ok(out)
}

/// Geotag a RAF by appending a new JPEG preview and updating its header pointer.
/// The old preview and all raw data stay at their original offsets. This grows
/// the file and retains old location bytes. Only the documented RAF header
/// layout with a JPEG at offsets 84/88 is accepted.
pub fn write_raf_gps(bytes: &[u8], location: Location) -> Result<Vec<u8>> {
    write_raf(bytes, location, None)
}
pub(crate) fn write_raf(
    bytes: &[u8],
    location: Location,
    details: Option<&crate::GpsDetails>,
) -> Result<Vec<u8>> {
    if !bytes.starts_with(b"FUJIFILMCCD-RAW ") {
        return Err(Error::Invalid("RAF header"));
    }
    let offset = u32::from_be_bytes(crate::slice(bytes, 84, 4)?.try_into().unwrap()) as usize;
    let len = u32::from_be_bytes(crate::slice(bytes, 88, 4)?.try_into().unwrap()) as usize;
    if offset < 92 {
        return Err(Error::Invalid("RAF preview offset"));
    }
    let preview = write_jpeg(crate::slice(bytes, offset, len)?, location, details)?;
    let start = u32::try_from(bytes.len()).map_err(|_| Error::TooLarge)?;
    let len = u32::try_from(preview.len()).map_err(|_| Error::TooLarge)?;
    start.checked_add(len).ok_or(Error::TooLarge)?;
    let mut out = bytes.to_vec();
    out[84..88].copy_from_slice(&start.to_be_bytes());
    out[88..92].copy_from_slice(&len.to_be_bytes());
    out.extend(preview);
    Ok(out)
}

/// Update an existing HEIF Exif item without moving image items. Supports local
/// single-extent file-offset items with 32/64-bit iloc fields. The old Exif item
/// remains byte-for-byte in place; only the active iloc is redirected.
pub fn write_heif_gps(bytes: &[u8], location: Location) -> Result<Vec<u8>> {
    write_heif(bytes, location, None)
}
pub(crate) fn write_heif(
    bytes: &[u8],
    location: Location,
    details: Option<&crate::GpsDetails>,
) -> Result<Vec<u8>> {
    let tiff = containers::extract(bytes)?;
    let updated = write_tiff(&tiff, location, details)?;
    containers::rewrite_heif(bytes, &updated)
}

impl crate::Metadata {
    /// Decode standard EXIF GPS coordinates, rejecting invalid rationals/ranges.
    pub fn location(&self) -> Result<Option<Location>> {
        if !self.gps.contains_key(&2) && !self.gps.contains_key(&4) {
            return Ok(None);
        }
        let rational = |tag: u16, count: u32| -> Result<Vec<f64>> {
            let f = self
                .gps
                .get(&tag)
                .ok_or(Error::Invalid("missing GPS value"))?;
            if f.kind != 5 || f.count != count {
                return Err(Error::Invalid("GPS rational type"));
            }
            let mut values = Vec::new();
            for bytes in f.bytes.as_chunks::<8>().0 {
                let n = if self.little_endian {
                    u32::from_le_bytes(bytes[..4].try_into().unwrap())
                } else {
                    u32::from_be_bytes(bytes[..4].try_into().unwrap())
                };
                let d = if self.little_endian {
                    u32::from_le_bytes(bytes[4..].try_into().unwrap())
                } else {
                    u32::from_be_bytes(bytes[4..].try_into().unwrap())
                };
                if d == 0 {
                    return Err(Error::Invalid("zero GPS denominator"));
                }
                values.push(f64::from(n) / f64::from(d));
            }
            if values.len() != count as usize {
                return Err(Error::Invalid("GPS rational length"));
            }
            Ok(values)
        };
        let coordinate = |tag, positive, negative| -> Result<f64> {
            let v = rational(tag, 3)?;
            if v[1] >= 60.0 || v[2] >= 60.0 {
                return Err(Error::Invalid("GPS DMS range"));
            }
            let reference = self
                .gps
                .get(&(tag - 1))
                .ok_or(Error::Invalid("missing GPS reference"))?;
            let text = crate::ascii(reference)?;
            let sign = match text.as_bytes() {
                [b] if *b == positive => 1.0,
                [b] if *b == negative => -1.0,
                _ => return Err(Error::Invalid("GPS reference")),
            };
            Ok(sign * (v[0] + v[1] / 60.0 + v[2] / 3600.0))
        };
        let altitude_meters = if self.gps.contains_key(&6) {
            let value = rational(6, 1)?[0];
            let reference = self
                .gps
                .get(&5)
                .ok_or(Error::Invalid("missing altitude reference"))?;
            if reference.kind != 1 || reference.count != 1 {
                return Err(Error::Invalid("altitude reference type"));
            }
            Some(match reference.bytes.as_slice() {
                [0] => value,
                [1] => -value,
                _ => return Err(Error::Invalid("altitude reference")),
            })
        } else {
            None
        };
        Location {
            latitude: coordinate(2, b'N', b'S')?,
            longitude: coordinate(4, b'E', b'W')?,
            altitude_meters,
        }
        .validate()
        .map(Some)
    }
}
