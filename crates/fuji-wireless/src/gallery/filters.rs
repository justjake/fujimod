//! Typed forms of the two documented XApp filter encodings. No date-list
//! layout, folder/type identifiers, or automatic-transfer queue is inferred.
use super::{Filter, Gallery, apply_filter};
use crate::{Error, Result};
use fujimod_ptp::{Session, Transport, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FilterDate {
    year: u16,
    month: u8,
    day: u8,
}
impl FilterDate {
    pub fn new(year: u16, month: u8, day: u8) -> Result<Self> {
        let leap =
            year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
        let days = match month {
            2 if leap => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            _ => 0,
        };
        if !(1..=9999).contains(&year) || day == 0 || day > days {
            return Err(invalid("invalid calendar date"));
        }
        Ok(Self { year, month, day })
    }
    pub fn year(self) -> u16 {
        self.year
    }
    pub fn month(self) -> u8 {
        self.month
    }
    pub fn day(self) -> u8 {
        self.day
    }
    fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != 8 || !bytes.iter().all(u8::is_ascii_digit) {
            return Err(invalid("expected YYYYMMDD"));
        }
        let number = |part: &[u8]| part.iter().fold(0u16, |n, b| n * 10 + u16::from(b - b'0'));
        Self::new(
            number(&bytes[..4]),
            number(&bytes[4..6]) as u8,
            number(&bytes[6..]) as u8,
        )
    }
    fn text(self) -> String {
        format!("{:04}{:02}{:02}", self.year, self.month, self.day)
    }
}
/// Camera calendar dates, with no assumed timezone or end-date inclusivity.
/// The documented wildcard is an open upper endpoint only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateRange {
    start: FilterDate,
    end: Option<FilterDate>,
}
impl DateRange {
    pub fn new(start: FilterDate, end: Option<FilterDate>) -> Result<Self> {
        if end.is_some_and(|end| end < start) {
            return Err(invalid("date range is reversed"));
        }
        Ok(Self { start, end })
    }
    pub fn start(self) -> FilterDate {
        self.start
    }
    pub fn end(self) -> Option<FilterDate> {
        self.end
    }
    pub fn from_value(value: &Value) -> Result<Self> {
        let Value::String(text) = value else {
            return Err(invalid("date filter requires a PTP string"));
        };
        let bytes = text.as_bytes();
        if bytes.len() != 17 || bytes[8] != b'-' {
            return Err(invalid("invalid date range encoding"));
        }
        let start = FilterDate::parse(&bytes[..8])?;
        let end = if &bytes[9..] == b"********" {
            None
        } else {
            Some(FilterDate::parse(&bytes[9..])?)
        };
        Self::new(start, end)
    }
    pub fn value(self) -> Value {
        Value::String(format!(
            "{}-{}",
            self.start.text(),
            self.end
                .map(FilterDate::text)
                .unwrap_or_else(|| "********".into())
        ))
    }
}
/// Bits 0–5 select ratings 0–5. Zero retains its raw meaning: no selected bits;
/// it is not described as "all photos" or a filter-reset command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StarRatings(u16);
impl StarRatings {
    pub fn new(ratings: impl IntoIterator<Item = u8>) -> Result<Self> {
        let mut bits = 0;
        for rating in ratings {
            if rating > 5 {
                return Err(invalid("rating must be 0 through 5"));
            }
            bits |= 1u16 << rating;
        }
        Ok(Self(bits))
    }
    pub fn from_value(value: &Value) -> Result<Self> {
        match value {
            Value::U16(bits) if bits & !0x3f == 0 => Ok(Self(*bits)),
            _ => Err(invalid("invalid 16-bit rating mask")),
        }
    }
    pub fn contains(self, rating: u8) -> bool {
        rating <= 5 && self.0 & (1u16 << rating) != 0
    }
    pub fn bits(self) -> u16 {
        self.0
    }
    pub fn value(self) -> Value {
        Value::U16(self.0)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypedFilter {
    DateRange(DateRange),
    StarRatings(StarRatings),
}
impl TypedFilter {
    pub(super) fn parts(self) -> (Filter, Value) {
        match self {
            Self::DateRange(range) => (Filter::DateRange, range.value()),
            Self::StarRatings(ratings) => (Filter::StarRating, ratings.value()),
        }
    }
}
/// Reuses descriptor validation and filtered-only relisting. The active gallery
/// schema must accept the type and value; a typed value alone grants no support.
pub async fn apply_typed_filter<T: Transport>(
    session: &mut Session<T>,
    gallery: &mut Gallery,
    filter: TypedFilter,
    max_objects: usize,
) -> Result<()> {
    let (code, value) = filter.parts();
    apply_filter(session, gallery, code, &value, max_objects).await
}
fn invalid(message: &str) -> Error {
    Error::Protocol(message.into())
}
