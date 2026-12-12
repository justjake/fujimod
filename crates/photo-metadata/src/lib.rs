//! EXIF and geotagging without image decoding or filesystem access.
mod containers;
mod thumbnail;
pub use containers::heif_primary_dimensions;
pub use thumbnail::embedded_thumbnail;
mod gps;
mod gps_details;
pub use gps_details::{
    DirectionReference, GpsDetails, GpsDirection, GpsSpeed, GpsUtc, SpeedUnit, write_gps_details,
};
mod time;
pub use gps::{Location, write_heif_gps, write_jpeg_gps, write_raf_gps, write_tiff_gps};
use std::collections::BTreeMap;
pub use time::{CaptureTime, Track, TrackPoint};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Invalid(&'static str),
    Unsupported(&'static str),
    MissingExif,
    TooLarge,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub tag: u16,
    pub kind: u16,
    pub count: u32,
    pub bytes: Vec<u8>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Metadata {
    pub little_endian: bool,
    pub image: BTreeMap<u16, Field>,
    pub exif: BTreeMap<u16, Field>,
    pub gps: BTreeMap<u16, Field>,
    /// Raw values retain unknown camera-specific enum values.
    pub recipe: BTreeMap<u16, Field>,
}
impl Metadata {
    pub fn capture_time(&self) -> Result<Option<CaptureTime>> {
        let Some(date) = self.exif.get(&0x9003) else {
            return Ok(None);
        };
        CaptureTime::parse(
            ascii(date)?,
            self.exif.get(&0x9011).map(ascii).transpose()?,
            self.exif.get(&0x9291).map(ascii).transpose()?,
        )
        .map(Some)
    }
    pub fn recipe_integer(&self, tag: u16) -> Option<i64> {
        let f = self.recipe.get(&tag)?;
        if f.count != 1 {
            return None;
        }
        match f.kind {
            1 => Some(i64::from(*f.bytes.first()?)),
            3 => Some(i64::from(u16::from_le_bytes(
                f.bytes.as_slice().try_into().ok()?,
            ))),
            4 => Some(i64::from(u32::from_le_bytes(
                f.bytes.as_slice().try_into().ok()?,
            ))),
            8 => Some(i64::from(i16::from_le_bytes(
                f.bytes.as_slice().try_into().ok()?,
            ))),
            9 => Some(i64::from(i32::from_le_bytes(
                f.bytes.as_slice().try_into().ok()?,
            ))),
            _ => None,
        }
    }
}
fn ascii(f: &Field) -> Result<&str> {
    if f.kind != 2 {
        return Err(Error::Invalid("expected ASCII"));
    }
    std::str::from_utf8(f.bytes.strip_suffix(&[0]).unwrap_or(&f.bytes))
        .map_err(|_| Error::Invalid("ASCII encoding"))
}
/// Read TIFF, JPEG, RAF's embedded JPEG, or HEIF's Exif item.
pub fn read(bytes: &[u8]) -> Result<Metadata> {
    read_tiff(&containers::extract(bytes)?)
}
/// Read the first complete EXIF APP1 in a JPEG prefix. Bytes after that
/// segment are not inspected: this does not validate the complete image or
/// detect later duplicate EXIF segments. Truncation before its end is an error.
pub fn read_jpeg_prefix(bytes: &[u8]) -> Result<Metadata> {
    let (start, end) = containers::jpeg_prefix_exif(bytes)?.ok_or(Error::MissingExif)?;
    read_tiff(&bytes[start + 10..end])
}
/// Locate RAF's embedded JPEG using at least the first 92 header bytes and
/// the advertised complete file size. Validates the RAF signature and range;
/// the caller must fetch and validate the JPEG itself separately.
pub fn raf_preview_range(header: &[u8], file_size: u32) -> Result<std::ops::Range<u32>> {
    if !header.starts_with(b"FUJIFILMCCD-RAW ") {
        return Err(Error::Invalid("RAF header"));
    }
    let start = u32::from_be_bytes(slice(header, 84, 4)?.try_into().unwrap());
    let len = u32::from_be_bytes(slice(header, 88, 4)?.try_into().unwrap());
    let end = start
        .checked_add(len)
        .ok_or(Error::Invalid("RAF preview range"))?;
    if start < 92 || len < 2 || end > file_size {
        return Err(Error::Invalid("RAF preview range"));
    }
    Ok(start..end)
}
pub fn read_tiff(bytes: &[u8]) -> Result<Metadata> {
    let t = Tiff::new(bytes)?;
    let image = t.fields(t.u32(4)? as usize)?;
    let sub = |tag| -> Result<BTreeMap<u16, Field>> {
        match image.get(&tag) {
            Some(f) => t.fields(t.pointer(f)?),
            None => Ok(BTreeMap::new()),
        }
    };
    let exif = sub(0x8769)?;
    let gps = sub(0x8825)?;
    let recipe = match exif.get(&0x927c) {
        Some(f) if f.bytes.starts_with(b"FUJIFILM") => {
            let note = Tiff {
                bytes: &f.bytes,
                little: true,
            };
            note.fields(note.u32(8)? as usize)?
        }
        _ => BTreeMap::new(),
    };
    Ok(Metadata {
        little_endian: t.little,
        image,
        exif,
        gps,
        recipe,
    })
}
struct Tiff<'a> {
    bytes: &'a [u8],
    little: bool,
}
impl<'a> Tiff<'a> {
    fn new(bytes: &'a [u8]) -> Result<Self> {
        let little = match bytes.get(..4) {
            Some(b"II*\0") => true,
            Some(b"MM\0*") => false,
            _ => return Err(Error::Invalid("TIFF header")),
        };
        let t = Self { bytes, little };
        t.u32(4)?;
        Ok(t)
    }
    fn u16(&self, at: usize) -> Result<u16> {
        let b = slice(self.bytes, at, 2)?.try_into().unwrap();
        Ok(if self.little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    }
    fn u32(&self, at: usize) -> Result<u32> {
        let b = slice(self.bytes, at, 4)?.try_into().unwrap();
        Ok(if self.little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    }
    fn pointer(&self, f: &Field) -> Result<usize> {
        if f.kind != 4 || f.count != 1 {
            return Err(Error::Invalid("IFD pointer"));
        }
        let b = f
            .bytes
            .as_slice()
            .try_into()
            .map_err(|_| Error::Invalid("IFD pointer"))?;
        Ok(if self.little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        } as usize)
    }
    fn fields(&self, at: usize) -> Result<BTreeMap<u16, Field>> {
        let count = self.u16(at)? as usize;
        slice(self.bytes, at, 2 + 12 * count + 4)?;
        let mut fields = BTreeMap::new();
        for i in 0..count {
            let e = at + 2 + 12 * i;
            let tag = self.u16(e)?;
            let kind = self.u16(e + 2)?;
            let count = self.u32(e + 4)?;
            let width = match kind {
                1 | 2 | 6 | 7 => 1,
                3 | 8 => 2,
                4 | 9 | 11 | 13 => 4,
                5 | 10 | 12 => 8,
                _ => return Err(Error::Unsupported("TIFF field type")),
            };
            let len = (count as usize).checked_mul(width).ok_or(Error::TooLarge)?;
            let start = if len <= 4 {
                e + 8
            } else {
                self.u32(e + 8)? as usize
            };
            if fields
                .insert(
                    tag,
                    Field {
                        tag,
                        kind,
                        count,
                        bytes: slice(self.bytes, start, len)?.to_vec(),
                    },
                )
                .is_some()
            {
                return Err(Error::Invalid("duplicate TIFF tag"));
            }
        }
        Ok(fields)
    }
}
fn slice(b: &[u8], at: usize, len: usize) -> Result<&[u8]> {
    b.get(at..at.checked_add(len).ok_or(Error::TooLarge)?)
        .ok_or(Error::Invalid("truncated data"))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn empty(little: bool) -> Vec<u8> {
        if little {
            b"II*\0\x08\0\0\0\0\0\0\0\0\0".to_vec()
        } else {
            b"MM\0*\0\0\0\x08\0\0\0\0\0\0".to_vec()
        }
    }
    fn location() -> Location {
        Location {
            latitude: -33.858,
            longitude: 151.214,
            altitude_meters: Some(-12.345),
        }
    }
    #[test]
    fn tiff_preserves_original_data_and_byte_order() {
        for little in [true, false] {
            let mut input = empty(little);
            input.extend(b"opaque maker note and thumbnail bytes");
            let out = write_tiff_gps(&input, location()).unwrap();
            assert_eq!(&out[8..input.len()], &input[8..]);
            assert_eq!(&out[..4], &input[..4]);
            let parsed = read(&out).unwrap();
            assert_eq!(parsed.gps.len(), 7);
            let decoded = parsed.location().unwrap().unwrap();
            assert!((decoded.latitude - location().latitude).abs() < 1e-8);
            assert!((decoded.longitude - location().longitude).abs() < 1e-8);
            assert_eq!(decoded.altitude_meters, location().altitude_meters);
            assert_eq!(parsed.gps[&1].bytes, b"S\0");
            assert_eq!(parsed.gps[&3].bytes, b"E\0");
            assert_eq!(parsed.gps[&5].bytes, [1]);
            assert_eq!(parsed.little_endian, little);
            let again = write_tiff_gps(&out, location()).unwrap();
            assert_eq!(read(&again).unwrap().gps, parsed.gps);
        }
    }
    #[test]
    fn jpeg_retains_non_exif_and_scan_bytes() {
        let input = b"\xff\xd8\xff\xe0\0\x06JFIF\xff\xda\0\x02compressed\xff\0data\xff\xd9";
        let out = write_jpeg_gps(input, location()).unwrap();
        assert!(out.ends_with(&input[2..]));
        assert_eq!(read(&out).unwrap().gps.len(), 7);
        let again = write_jpeg_gps(&out, location()).unwrap();
        assert!(again.ends_with(&input[2..]));
        for n in 0..out.len() {
            let _ = read(&out[..n]);
        }
    }
    #[test]
    fn raf_preserves_raw_payload() {
        let jpeg = write_jpeg_gps(b"\xff\xd8\xff\xd9", location()).unwrap();
        let mut raf = vec![0; 100];
        raf[..16].copy_from_slice(b"FUJIFILMCCD-RAW ");
        raf[84..88].copy_from_slice(&100u32.to_be_bytes());
        raf[88..92].copy_from_slice(&(jpeg.len() as u32).to_be_bytes());
        raf.extend(jpeg);
        raf.extend(b"raw sensor payload");
        let out = write_raf_gps(&raf, location()).unwrap();
        assert_eq!(&out[92..raf.len()], &raf[92..]);
        assert_eq!(read(&out).unwrap().gps.len(), 7);
    }
    #[test]
    fn capture_offsets_and_calendar_validation() {
        let t = CaptureTime::parse("1970:01:01 01:00:00", Some("+01:00"), Some("125")).unwrap();
        assert_eq!(t.utc_seconds(None, -30).unwrap(), -30);
        assert_eq!(t.nanosecond, 125_000_000);
        assert!(CaptureTime::parse("2023:02:29 00:00:00", None, None).is_err());
        assert!(
            CaptureTime::parse("2024:02:29 00:00:00", None, None)
                .unwrap()
                .utc_seconds(None, 0)
                .is_err()
        );
        assert!(t.utc_seconds(None, i64::MIN).is_ok());
    }
    #[test]
    fn track_antimeridian_and_gap() {
        let p = |time, longitude| TrackPoint {
            nanosecond: 0,
            unix_seconds: time,
            location: Location {
                latitude: 0.0,
                longitude,
                altitude_meters: None,
            },
        };
        let track = Track::new(vec![p(0, 179.0), p(10, -179.0)]).unwrap();
        assert_eq!(track.interpolate(5, 10).unwrap().longitude, -180.0);
        assert!(track.interpolate(5, 9).is_none());
        assert!(track.interpolate(-1, 100).is_none());
        assert!(Track::new(vec![p(0, 0.0), p(0, 1.0)]).is_err());
    }
    #[test]
    fn rejects_invalid_coordinates_and_truncation() {
        assert!(
            write_tiff_gps(
                &empty(true),
                Location {
                    latitude: f64::NAN,
                    ..location()
                }
            )
            .is_err()
        );
        for n in 0..14 {
            assert!(read(&empty(true)[..n]).is_err());
        }
    }
}

#[cfg(test)]
mod recipe_tests {
    use super::*;
    #[test]
    fn reads_little_endian_fuji_note_in_big_endian_tiff() {
        let mut t = b"MM\0*\0\0\0\x08\0\x01".to_vec();
        t.extend([0x87, 0x69, 0, 4, 0, 0, 0, 1, 0, 0, 0, 26]);
        t.extend([0; 4]);
        t.extend([0, 1, 0x92, 0x7c, 0, 7, 0, 0, 0, 30, 0, 0, 0, 44]);
        t.extend([0; 4]);
        let mut note = b"FUJIFILM\x0c\0\0\0\x01\0".to_vec();
        note.extend([1, 0x14, 3, 0, 1, 0, 0, 0, 0, 7, 0, 0]);
        note.extend([0; 4]);
        t.extend(note);
        let metadata = read(&t).unwrap();
        assert_eq!(metadata.recipe_integer(0x1401), Some(0x700));
        let tagged = write_tiff_gps(
            &t,
            Location {
                latitude: 0.0,
                longitude: 0.0,
                altitude_meters: None,
            },
        )
        .unwrap();
        assert_eq!(read(&tagged).unwrap().recipe, metadata.recipe);
        let detailed = write_gps_details(
            &tagged,
            GpsDetails {
                horizontal_error_meters: Some(2.0),
                ..GpsDetails::from(read(&tagged).unwrap().location().unwrap().unwrap())
            },
        )
        .unwrap();
        let checked = read(&detailed).unwrap();
        assert_eq!(checked.recipe, metadata.recipe);
        assert_eq!(checked.exif, metadata.exif);
    }
}

/// Stable public MakerNote tag numbers. Values remain raw because supported
/// enum values and camera menu scaling vary by model.
pub mod recipe_tags {
    pub const SHARPNESS: u16 = 0x1001;
    pub const WHITE_BALANCE: u16 = 0x1002;
    pub const SATURATION: u16 = 0x1003;
    pub const FILM_MODE: u16 = 0x1401;
}

mod geotag;
pub use geotag::{GeotagOptions, GeotagOutcome, SkipReason};
mod gpx;
