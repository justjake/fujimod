//! Opt-in standard EXIF GPS fix details; no camera wire protocol or I/O.
use crate::{CaptureTime, Error, Field, Location, Metadata, Result, gps};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpsUtc {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub microsecond: u32,
}
impl GpsUtc {
    pub fn validate(self) -> Result<Self> {
        if self.year > 9999 || self.microsecond >= 1_000_000 {
            return Err(Error::Invalid("GPS UTC range"));
        }
        CaptureTime::parse(
            &format!(
                "{:04}:{:02}:{:02} {:02}:{:02}:{:02}",
                self.year, self.month, self.day, self.hour, self.minute, self.second
            ),
            Some("+00:00"),
            None,
        )?;
        Ok(self)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeedUnit {
    KilometersPerHour,
    MilesPerHour,
    Knots,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GpsSpeed {
    pub value: f64,
    pub unit: SpeedUnit,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectionReference {
    TrueNorth,
    MagneticNorth,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GpsDirection {
    pub degrees: f64,
    pub reference: DirectionReference,
}
/// A complete new GPS fix. Omitted standard GPS fields are removed by the
/// detailed writer, preventing fields from a previous fix remaining active.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GpsDetails {
    pub location: Location,
    pub utc: Option<GpsUtc>,
    pub horizontal_error_meters: Option<f64>,
    pub speed: Option<GpsSpeed>,
    /// Direction of travel, distinct from camera orientation.
    pub track: Option<GpsDirection>,
    pub image_direction: Option<GpsDirection>,
}
impl From<Location> for GpsDetails {
    fn from(location: Location) -> Self {
        Self {
            location,
            utc: None,
            horizontal_error_meters: None,
            speed: None,
            track: None,
            image_direction: None,
        }
    }
}
impl GpsDetails {
    pub fn validate(self) -> Result<Self> {
        self.location.validate()?;
        if let Some(utc) = self.utc {
            utc.validate()?;
        }
        for value in [self.horizontal_error_meters, self.speed.map(|s| s.value)]
            .into_iter()
            .flatten()
        {
            rational(value)?;
        }
        for d in [self.track, self.image_direction].into_iter().flatten() {
            if !(0.0..360.0).contains(&d.degrees) {
                return Err(Error::Invalid("GPS direction range"));
            }
        }
        Ok(self)
    }
    pub(crate) fn fields(&self, little: bool) -> Result<Vec<Field>> {
        self.validate()?;
        let mut fields = Vec::new();
        let rational_field = |tag, values: &[(u32, u32)]| {
            let mut bytes = Vec::new();
            for (n, d) in values {
                bytes.extend(if little {
                    n.to_le_bytes()
                } else {
                    n.to_be_bytes()
                });
                bytes.extend(if little {
                    d.to_le_bytes()
                } else {
                    d.to_be_bytes()
                });
            }
            Field {
                tag,
                kind: 5,
                count: values.len() as u32,
                bytes,
            }
        };
        if let Some(t) = self.utc {
            fields.push(rational_field(
                7,
                &[
                    (u32::from(t.hour), 1),
                    (u32::from(t.minute), 1),
                    (u32::from(t.second) * 1_000_000 + t.microsecond, 1_000_000),
                ],
            ));
            fields.push(text(
                29,
                &format!("{:04}:{:02}:{:02}", t.year, t.month, t.day),
            ));
        }
        if let Some(error) = self.horizontal_error_meters {
            fields.push(rational_field(31, &[rational(error)?]));
        }
        if let Some(speed) = self.speed {
            fields.push(text(
                12,
                match speed.unit {
                    SpeedUnit::KilometersPerHour => "K",
                    SpeedUnit::MilesPerHour => "M",
                    SpeedUnit::Knots => "N",
                },
            ));
            fields.push(rational_field(13, &[rational(speed.value)?]));
        }
        for (tag, direction) in [(14, self.track), (16, self.image_direction)] {
            if let Some(d) = direction {
                fields.push(text(
                    tag,
                    match d.reference {
                        DirectionReference::TrueNorth => "T",
                        DirectionReference::MagneticNorth => "M",
                    },
                ));
                let value = rational(d.degrees)?;
                if value.0 >= 360 * value.1 {
                    return Err(Error::Invalid("GPS direction precision"));
                }
                fields.push(rational_field(tag + 1, &[value]));
            }
        }
        Ok(fields)
    }
}
// Prefer thousandth-unit precision, reducing precision only for large values
// that cannot fit the unsigned TIFF numerator at that denominator.
fn rational(value: f64) -> Result<(u32, u32)> {
    if !value.is_finite() || value < 0.0 || value > f64::from(u32::MAX) {
        return Err(Error::Invalid("GPS rational range"));
    }
    for denominator in [1000, 100, 10, 1] {
        let scaled = (value * f64::from(denominator)).round();
        if scaled <= f64::from(u32::MAX) {
            return Ok((scaled as u32, denominator));
        }
    }
    Err(Error::Invalid("GPS rational range"))
}
fn text(tag: u16, s: &str) -> Field {
    let mut bytes = s.as_bytes().to_vec();
    bytes.push(0);
    Field {
        tag,
        kind: 2,
        count: bytes.len() as u32,
        bytes,
    }
}
/// Replace standard GPS fix fields in JPEG, RAF, TIFF or supported HEIF. Unknown
/// GPS tags (>31) and unrelated metadata survive. Old bytes remain in the file;
/// this is not a privacy-erasure operation. Simple write_*_gps APIs are unchanged.
pub fn write_gps_details(bytes: &[u8], details: GpsDetails) -> Result<Vec<u8>> {
    details.validate()?;
    if bytes.starts_with(&[255, 216]) {
        gps::write_jpeg(bytes, details.location, Some(&details))
    } else if bytes.starts_with(b"FUJIFILMCCD-RAW ") {
        gps::write_raf(bytes, details.location, Some(&details))
    } else if bytes.starts_with(b"II") || bytes.starts_with(b"MM") {
        gps::write_tiff(bytes, details.location, Some(&details))
    } else {
        gps::write_heif(bytes, details.location, Some(&details))
    }
}
impl Metadata {
    /// Decode a complete GPS location and optional paired standard fix fields.
    /// Partial date/time or value/reference pairs and invalid values are errors.
    pub fn gps_details(&self) -> Result<Option<GpsDetails>> {
        self.pair(5, 6)?;
        let Some(location) = self.location()? else {
            if self
                .gps
                .keys()
                .any(|tag| matches!(tag, 1..=7 | 12..=17 | 29 | 31))
            {
                return Err(Error::Invalid("GPS details without location"));
            }
            return Ok(None);
        };
        let mut details = GpsDetails::from(location);
        if self.pair(7, 29)? {
            let date = self.gps_text(29)?;
            if date.len() != 10 {
                return Err(Error::Invalid("GPS date"));
            }
            CaptureTime::parse(&format!("{date} 00:00:00"), Some("+00:00"), None)?;
            let n = |s: &str| s.parse::<u16>().map_err(|_| Error::Invalid("GPS date"));
            let time = self.gps_numbers(7, 3)?;
            if time[0].fract() != 0.0
                || time[1].fract() != 0.0
                || !(0.0..24.0).contains(&time[0])
                || !(0.0..60.0).contains(&time[1])
                || !(0.0..60.0).contains(&time[2])
            {
                return Err(Error::Invalid("GPS time"));
            }
            let micros = (time[2] * 1_000_000.0).round() as u32;
            if micros >= 60_000_000 {
                return Err(Error::Invalid("GPS time precision"));
            }
            details.utc = Some(GpsUtc {
                year: n(&date[..4])?,
                month: n(&date[5..7])? as u8,
                day: n(&date[8..])? as u8,
                hour: time[0] as u8,
                minute: time[1] as u8,
                second: (micros / 1_000_000) as u8,
                microsecond: micros % 1_000_000,
            });
        }
        if self.gps.contains_key(&31) {
            details.horizontal_error_meters = Some(self.gps_numbers(31, 1)?[0]);
        }
        if self.pair(12, 13)? {
            let unit = match self.gps_text(12)? {
                "K" => SpeedUnit::KilometersPerHour,
                "M" => SpeedUnit::MilesPerHour,
                "N" => SpeedUnit::Knots,
                _ => return Err(Error::Invalid("GPS speed unit")),
            };
            details.speed = Some(GpsSpeed {
                value: self.gps_numbers(13, 1)?[0],
                unit,
            });
        }
        for (tag, target) in [(14, &mut details.track), (16, &mut details.image_direction)] {
            if self.pair(tag, tag + 1)? {
                let reference = match self.gps_text(tag)? {
                    "T" => DirectionReference::TrueNorth,
                    "M" => DirectionReference::MagneticNorth,
                    _ => return Err(Error::Invalid("GPS direction reference")),
                };
                *target = Some(GpsDirection {
                    degrees: self.gps_numbers(tag + 1, 1)?[0],
                    reference,
                });
            }
        }
        details.validate().map(Some)
    }
    fn pair(&self, a: u16, b: u16) -> Result<bool> {
        if self.gps.contains_key(&a) != self.gps.contains_key(&b) {
            return Err(Error::Invalid("incomplete GPS pair"));
        }
        Ok(self.gps.contains_key(&a))
    }
    fn gps_text(&self, tag: u16) -> Result<&str> {
        let f = self
            .gps
            .get(&tag)
            .ok_or(Error::Invalid("missing GPS text"))?;
        if f.count as usize != f.bytes.len() || f.bytes.last() != Some(&0) {
            return Err(Error::Invalid("GPS text length"));
        }
        crate::ascii(f)
    }
    fn gps_numbers(&self, tag: u16, count: u32) -> Result<Vec<f64>> {
        let f = self
            .gps
            .get(&tag)
            .ok_or(Error::Invalid("missing GPS rational"))?;
        if f.kind != 5 || f.count != count || f.bytes.len() != count as usize * 8 {
            return Err(Error::Invalid("GPS rational type"));
        }
        f.bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|b| {
                let value = |v: &[u8]| {
                    if self.little_endian {
                        u32::from_le_bytes(v.try_into().unwrap())
                    } else {
                        u32::from_be_bytes(v.try_into().unwrap())
                    }
                };
                let denominator = value(&b[4..]);
                if denominator == 0 {
                    return Err(Error::Invalid("zero GPS denominator"));
                }
                Ok(f64::from(value(&b[..4])) / f64::from(denominator))
            })
            .collect()
    }
}
