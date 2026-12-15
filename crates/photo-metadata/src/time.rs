use crate::{Error, Location, Result};
/// Capture wall time. UTC is only computed with an explicit offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureTime {
    pub local_unix_seconds: i64,
    pub nanosecond: u32,
    pub utc_offset_seconds: Option<i32>,
}
impl CaptureTime {
    /// PIMA 15740 section 5.3.4.1. A local PTP clock carries no implied zone.
    /// Parse the optional tenth of a second and Z or signed HHMM offset.
    pub fn parse_ptp(value: &str) -> Result<Self> {
        if !value.is_ascii() || !(15..=22).contains(&value.len()) || value.as_bytes()[8] != b'T' {
            return Err(Error::Invalid("PTP date"));
        }
        let date = format!(
            "{}:{}:{} {}:{}:{}",
            &value[..4],
            &value[4..6],
            &value[6..8],
            &value[9..11],
            &value[11..13],
            &value[13..15]
        );
        let (tenth, zone) = match value[15..].strip_prefix('.') {
            Some("") => return Err(Error::Invalid("PTP fraction")),
            Some(s) => (Some(&s[..1]), &s[1..]),
            None => (None, &value[15..]),
        };
        let offset = match zone {
            "" => None,
            "Z" => Some("+00:00".to_owned()),
            s if s.len() == 5 => Some(format!("{}:{}", &s[..3], &s[3..])),
            _ => return Err(Error::Invalid("PTP UTC offset")),
        };
        Self::parse(&date, offset.as_deref(), tenth)
    }

    pub fn parse(date: &str, offset: Option<&str>, subsecond: Option<&str>) -> Result<Self> {
        let b = date.as_bytes();
        if b.len() != 19
            || b[4] != b':'
            || b[7] != b':'
            || b[10] != b' '
            || b[13] != b':'
            || b[16] != b':'
        {
            return Err(Error::Invalid("EXIF date"));
        }
        let parse = |s: &[u8]| -> Result<i64> {
            if !s.iter().all(u8::is_ascii_digit) {
                return Err(Error::Invalid("date digit"));
            }
            Ok(s.iter().fold(0, |n, c| n * 10 + i64::from(c - b'0')))
        };
        let y = parse(&b[..4])?;
        let m = parse(&b[5..7])?;
        let d = parse(&b[8..10])?;
        let h = parse(&b[11..13])?;
        let min = parse(&b[14..16])?;
        let s = parse(&b[17..])?;
        let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
        let days = match m {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 => {
                if leap {
                    29
                } else {
                    28
                }
            }
            _ => 0,
        };
        if y == 0 || d < 1 || d > days || h > 23 || min > 59 || s > 59 {
            return Err(Error::Invalid("date range"));
        }
        let adjusted = y - i64::from(m <= 2);
        let era = adjusted.div_euclid(400);
        let yoe = adjusted - era * 400;
        let mp = m + if m > 2 { -3 } else { 9 };
        let day =
            era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + (153 * mp + 2) / 5 + d - 1 - 719468;
        let utc_offset_seconds = offset
            .map(|s| {
                let b = s.as_bytes();
                if b.len() != 6 || !matches!(b[0], b'+' | b'-') || b[3] != b':' {
                    return Err(Error::Invalid("UTC offset"));
                }
                let h = parse(&b[1..3])?;
                let m = parse(&b[4..6])?;
                if h > 23 || m > 59 {
                    return Err(Error::Invalid("UTC offset range"));
                }
                Ok(((h * 3600 + m * 60) * if b[0] == b'-' { -1 } else { 1 }) as i32)
            })
            .transpose()?;
        let nanosecond = match subsecond {
            None => 0,
            Some(s) => {
                if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(Error::Invalid("subsecond"));
                }
                let n = s.len().min(9);
                parse(&s.as_bytes()[..n])? as u32 * 10u32.pow(9 - n as u32)
            }
        };
        Ok(Self {
            local_unix_seconds: day * 86400 + h * 3600 + min * 60 + s,
            nanosecond,
            utc_offset_seconds,
        })
    }
    /// `clock_correction_seconds` is added to camera time. A camera running
    /// 30 seconds fast requires -30. An embedded offset takes precedence.
    pub fn utc_seconds(
        self,
        fallback_offset_seconds: Option<i32>,
        clock_correction_seconds: i64,
    ) -> Result<i64> {
        let offset = self
            .utc_offset_seconds
            .or(fallback_offset_seconds)
            .ok_or(Error::Invalid("missing UTC offset"))?;
        if !(-86399..=86399).contains(&offset) {
            return Err(Error::Invalid("UTC offset range"));
        }
        self.local_unix_seconds
            .checked_sub(i64::from(offset))
            .and_then(|v| v.checked_add(clock_correction_seconds))
            .ok_or(Error::TooLarge)
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackPoint {
    pub unix_seconds: i64,
    pub nanosecond: u32,
    pub location: Location,
}
const SECOND: i128 = 1_000_000_000;

impl TrackPoint {
    fn instant(&self) -> i128 {
        i128::from(self.unix_seconds) * SECOND + i128::from(self.nanosecond)
    }
}

#[derive(Debug, Clone)]
pub struct Track {
    points: Vec<TrackPoint>,
    breaks: Vec<usize>,
}
impl Track {
    pub fn new(points: Vec<TrackPoint>) -> Result<Self> {
        for p in &points {
            p.location.validate()?;
            if p.nanosecond >= 1_000_000_000 {
                return Err(Error::Invalid("track nanoseconds"));
            }
        }
        if points.windows(2).any(|p| p[0].instant() >= p[1].instant()) {
            return Err(Error::Invalid("track times must strictly increase"));
        }
        Ok(Self {
            points,
            breaks: Vec::new(),
        })
    }
    /// Keep pauses in location recording explicit. Points must increase across
    /// all segments. Interpolation never crosses a segment boundary.
    pub fn from_segments(segments: Vec<Vec<TrackPoint>>) -> Result<Self> {
        let mut points = Vec::new();
        let mut breaks = Vec::new();
        for segment in segments.into_iter().filter(|s| !s.is_empty()) {
            if !points.is_empty() {
                breaks.push(points.len());
            }
            points.extend(segment);
        }
        let mut track = Self::new(points)?;
        track.breaks = breaks;
        Ok(track)
    }
    /// Linear latitude/altitude interpolation with the shortest longitude arc.
    /// No extrapolation; rejects intervals larger than `max_gap_seconds`.
    pub fn interpolate(&self, unix_seconds: i64, max_gap_seconds: u64) -> Option<Location> {
        self.interpolate_at(unix_seconds, 0, max_gap_seconds)
    }
    pub fn interpolate_at(
        &self,
        unix_seconds: i64,
        nanosecond: u32,
        max_gap_seconds: u64,
    ) -> Option<Location> {
        if nanosecond >= 1_000_000_000 {
            return None;
        }
        let instant = i128::from(unix_seconds) * SECOND + i128::from(nanosecond);
        match self
            .points
            .binary_search_by_key(&instant, TrackPoint::instant)
        {
            Ok(i) => Some(self.points[i].location),
            Err(i) if i > 0 && i < self.points.len() => {
                if self.breaks.binary_search(&i).is_ok() {
                    return None;
                }
                let a = self.points[i - 1];
                let b = self.points[i];
                let gap = b.instant() - a.instant();
                if gap > i128::from(max_gap_seconds) * SECOND {
                    return None;
                }
                let f = (instant - a.instant()) as f64 / gap as f64;
                let mix = |x: f64, y: f64| x + (y - x) * f;
                let delta =
                    (b.location.longitude - a.location.longitude + 180.0).rem_euclid(360.0) - 180.0;
                Some(Location {
                    latitude: mix(a.location.latitude, b.location.latitude),
                    longitude: (a.location.longitude + delta * f + 180.0).rem_euclid(360.0) - 180.0,
                    altitude_meters: a
                        .location
                        .altitude_meters
                        .zip(b.location.altitude_meters)
                        .map(|(a, b)| mix(a, b)),
                })
            }
            _ => None,
        }
    }
}
