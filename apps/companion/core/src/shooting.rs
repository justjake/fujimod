//! Only retain displayable shooting data, never the raw EXIF or GPS directory.
//! Tag types and units: https://exiv2.org/tags (Exif.Photo).
use fujimod_fuji_ptp::recipe::{Setting, Value};
use fujimod_photo_metadata::{Field, Metadata, read_jpeg_prefix};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Shooting {
    pub lens: Option<String>,
    pub rating: Option<u8>,
    pub captured: Option<String>,
    pub film: Option<String>,
    pub dimensions: Option<[u32; 2]>,
    focal_mm: Option<f64>,
    aperture: Option<f64>,
    seconds: Option<f64>,
    iso: Option<u32>,
}

fn ascii(field: &Field, limit: usize) -> Option<&str> {
    if field.kind != 2 {
        return None;
    }
    let value = std::str::from_utf8(&field.bytes)
        .ok()?
        .trim_end_matches([' ', '\0'])
        .trim_start_matches(' ');
    (!value.is_empty() && value.len() <= limit && value.bytes().all(|b| (32..=126).contains(&b)))
        .then_some(value)
}

fn camera_model(m: &Metadata) -> Option<String> {
    if !ascii(m.image.get(&0x010f)?, 48)?.eq_ignore_ascii_case("FUJIFILM") {
        return None;
    }
    let name = ascii(m.image.get(&0x0110)?, 48)?;
    Some(name.strip_prefix("FUJIFILM ").unwrap_or(name).to_owned())
}

struct Reader<'a>(&'a Metadata);
impl Reader<'_> {
    fn word(&self, bytes: &[u8]) -> Option<u32> {
        let raw = bytes.try_into().ok()?;
        Some(if self.0.little_endian {
            u32::from_le_bytes(raw)
        } else {
            u32::from_be_bytes(raw)
        })
    }
    fn integer(&self, tag: u16) -> Option<u32> {
        let f = self.0.exif.get(&tag)?;
        if f.count != 1 {
            return None;
        }
        let value = match f.kind {
            3 => {
                let bytes = f.bytes.as_slice().try_into().ok()?;
                u32::from(if self.0.little_endian {
                    u16::from_le_bytes(bytes)
                } else {
                    u16::from_be_bytes(bytes)
                })
            }
            4 => self.word(&f.bytes)?,
            _ => return None,
        };
        (value != 0).then_some(value)
    }
    fn rational(&self, tag: u16) -> Option<f64> {
        let f = self.0.exif.get(&tag)?;
        if f.kind != 5 || f.count != 1 || f.bytes.len() != 8 {
            return None;
        }
        let (n, d) = f.bytes.split_at(4);
        let n = self.word(n)?;
        let d = self.word(d)?;
        if n == 0 || d == 0 {
            return None;
        }
        Some(f64::from(n) / f64::from(d))
    }
    fn shooting(&self) -> Shooting {
        let m = self.0;
        let film = if m.recipe.is_empty() {
            None
        } else {
            let mut look = fujimod_raw_conversion::recipe::from_fujifilm_metadata(m);
            match look.recipe.settings.remove(&Setting::FilmSimulation) {
                Some(Value::Choice(value)) => Some(value),
                _ => None,
            }
        };
        Shooting {
            film,
            // Preserve the local wall clock. Some PTP catalogs supply the
            // filesystem time for every photo instead of DateTimeOriginal.
            captured: m.capture_time().ok().flatten().and_then(|_| {
                let date = ascii(m.exif.get(&0x9003)?, 19)?;
                Some(date.replace(':', "").replace(' ', "T"))
            }),
            // Stock X70 playback writes the rating into the Fujifilm MakerNote.
            rating: m
                .recipe_integer(0x1431)
                .filter(|n| (0..=5).contains(n))
                .map(|n| n as u8),
            lens: m
                .exif
                .get(&0xa434)
                .and_then(|f| ascii(f, 128))
                .map(str::to_owned),
            dimensions: self
                .integer(0xa002)
                .zip(self.integer(0xa003))
                .map(|(w, h)| [w, h]),
            focal_mm: self.rational(0x920a),
            aperture: self.rational(0x829d),
            seconds: self.rational(0x829a),
            iso: self.integer(0x8827).filter(|v| *v != 65535),
        }
    }
}

/// The APP1 segment often ends with the redundant embedded thumbnail.
/// Read only self-contained TIFF directories in a truncated JPEG prefix.
pub fn from_header(prefix: &[u8]) -> Option<Box<Shooting>> {
    let metadata = read_jpeg_prefix(prefix).ok().or_else(|| {
        if !prefix.starts_with(&[255, 216, 255, 225]) || prefix.get(6..12)? != b"Exif\0\0" {
            return None;
        }
        let end = 4 + u16::from_be_bytes([prefix[4], prefix[5]]) as usize;
        if end <= prefix.len() {
            return None;
        }
        fujimod_photo_metadata::read_tiff(&prefix[12..]).ok()
    })?;
    let shot = Reader(&metadata).shooting();
    (shot != Shooting::default()).then(|| Box::new(shot))
}

pub fn read(prefix: &[u8]) -> (Option<String>, Option<Box<Shooting>>) {
    let Ok(m) = read_jpeg_prefix(prefix) else {
        return (None, None);
    };
    let shot = Reader(&m).shooting();
    (
        camera_model(&m),
        (shot != Shooting::default()).then(|| Box::new(shot)),
    )
}

#[derive(Serialize)]
pub struct Reading {
    pub title: &'static str,
    pub value: String,
}
fn decimal(value: f64) -> String {
    format!("{value:.3}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .into()
}

impl Shooting {
    pub fn exposure(&self) -> Vec<Reading> {
        let mut readings = Vec::new();
        let mut add = |title, value| readings.push(Reading { title, value });
        if let Some(mm) = self.focal_mm {
            add("Focal length", format!("{} mm", decimal(mm)));
        }
        if let Some(f) = self.aperture {
            add("Aperture", format!("ƒ/{}", decimal(f)));
        }
        if let Some(s) = self.seconds {
            let reciprocal = s.recip();
            let value = if s <= 0.5 && (reciprocal - reciprocal.round()).abs() < 0.01 {
                format!("1/{reciprocal:.0} s")
            } else if s < 0.001 {
                format!("1/{} s", decimal(reciprocal))
            } else {
                format!("{} s", decimal(s))
            };
            add("Shutter", value);
        }
        if let Some(iso) = self.iso {
            add("ISO", iso.to_string());
        }
        readings
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn field(tag: u16, kind: u16, bytes: Vec<u8>) -> (u16, Field) {
        (
            tag,
            Field {
                tag,
                kind,
                count: 1,
                bytes,
            },
        )
    }

    #[test]
    fn both_byte_orders_and_monochrome_film_override() {
        for little_endian in [true, false] {
            let short = |n: u16| {
                if little_endian {
                    n.to_le_bytes()
                } else {
                    n.to_be_bytes()
                }
            };
            let long = |n: u32| {
                if little_endian {
                    n.to_le_bytes()
                } else {
                    n.to_be_bytes()
                }
            };
            let fraction = |n, d| [long(n), long(d)].concat();
            let m = Metadata {
                little_endian,
                image: BTreeMap::new(),
                exif: BTreeMap::from([
                    field(0x9003, 2, b"2026:12:17 14:04:00\0".to_vec()),
                    field(0x829a, 5, fraction(10, 2500)),
                    field(0x829d, 5, fraction(28, 10)),
                    field(0x920a, 5, fraction(185, 10)),
                    field(0x8827, 3, short(400).into()),
                    field(0xa002, 4, long(4896).into()),
                    field(0xa003, 3, short(3264).into()),
                    field(0xa434, 2, b"Test lens\0".to_vec()),
                ]),
                gps: BTreeMap::new(),
                recipe: BTreeMap::from([
                    field(0x1431, 4, 4u32.to_le_bytes().into()),
                    field(0x1401, 3, 0x600u16.to_le_bytes().into()),
                    field(0x1003, 3, 0x300u16.to_le_bytes().into()),
                ]),
            };
            let shot = Reader(&m).shooting();
            assert_eq!(shot.captured.as_deref(), Some("20261217T140400"));
            assert_eq!(shot.rating, Some(4));
            assert_eq!(shot.dimensions, Some([4896, 3264]));
            assert_eq!(shot.lens.as_deref(), Some("Test lens"));
            assert_eq!(shot.film.as_deref(), Some("Monochrome"));
            let values: Vec<_> = shot.exposure().into_iter().map(|r| r.value).collect();
            assert_eq!(values, ["18.5 mm", "ƒ/2.8", "1/250 s", "400"]);
        }
    }
    #[test]
    fn malformed_values_are_absent_and_long_exposures_are_seconds() {
        let m = Metadata {
            little_endian: true,
            image: BTreeMap::new(),
            gps: BTreeMap::new(),
            recipe: BTreeMap::new(),
            exif: BTreeMap::from([
                field(0x829a, 5, vec![15, 0, 0, 0, 10, 0, 0, 0]),
                field(0x829d, 5, vec![8, 0, 0, 0, 0, 0, 0, 0]),
                field(0x920a, 5, vec![1]),
                field(0x8827, 3, vec![255, 255]),
                field(0xa434, 2, b"bad\0name".to_vec()),
            ]),
        };
        let shot = Reader(&m).shooting();
        assert_eq!(shot.lens, None);
        let readings = shot.exposure();
        assert_eq!(readings.len(), 1);
        assert_eq!(readings[0].value, "1.5 s");
    }
}
