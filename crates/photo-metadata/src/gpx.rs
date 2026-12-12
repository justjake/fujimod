use crate::{CaptureTime, Error, Location, Result, Track, TrackPoint};
use quick_xml::{Reader, events::Event};
fn invalid() -> Error {
    Error::Invalid("GPX document")
}
fn timestamp(text: &str) -> Result<(i64, u32)> {
    let b = text.as_bytes();
    if b.len() < 20 || !text.is_ascii() || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' {
        return Err(Error::Invalid("GPX timestamp"));
    }
    let (offset, end) = if b.last() == Some(&b'Z') {
        ("+00:00", b.len() - 1)
    } else {
        if b.len() < 25 {
            return Err(Error::Invalid("GPX timezone"));
        }
        (&text[text.len() - 6..], text.len() - 6)
    };
    let sub = if end == 19 {
        None
    } else if b.get(19) == Some(&b'.') {
        Some(&text[20..end])
    } else {
        return Err(Error::Invalid("GPX timestamp suffix"));
    };
    let mut date = b[..19].to_vec();
    date[4] = b':';
    date[7] = b':';
    date[10] = b' ';
    let time = CaptureTime::parse(
        std::str::from_utf8(&date).map_err(|_| invalid())?,
        Some(offset),
        sub,
    )?;
    Ok((time.utc_seconds(None, 0)?, time.nanosecond))
}
impl Track {
    /// Import GPX track segments. Segment boundaries never interpolate. Requires
    /// strictly increasing, timezone-qualified timestamps. Bounds:
    /// 16 MiB XML, 64 nesting levels, 100,000 fixes; DTDs are rejected.
    pub fn from_gpx(xml: &[u8]) -> Result<Self> {
        if xml.len() > 16 * 1024 * 1024 {
            return Err(Error::TooLarge);
        }
        let mut reader = Reader::from_reader(xml);
        reader.config_mut().trim_text(true);
        let mut stack: Vec<Vec<u8>> = Vec::new();
        let mut segments = Vec::new();
        let mut segment = Vec::new();
        let mut point: Option<(Location, Option<(i64, u32)>)> = None;
        let mut field = Vec::new();
        let mut text = String::new();
        let mut seen_root = false;
        let mut count = 0;
        loop {
            match reader.read_event().map_err(|_| invalid())? {
                Event::Start(e) => {
                    if !field.is_empty() {
                        return Err(invalid());
                    }
                    let name = e.local_name().as_ref().as_bytes().to_vec();
                    if stack.is_empty() {
                        if seen_root || name != b"gpx" {
                            return Err(invalid());
                        }
                        seen_root = true;
                    }
                    if stack.len() >= 64 {
                        return Err(Error::TooLarge);
                    }
                    if name == b"trkseg" {
                        if stack.last().map(Vec::as_slice) != Some(b"trk") {
                            return Err(invalid());
                        }
                        segment = Vec::new();
                    }
                    if name == b"trkpt" {
                        if stack.last().map(Vec::as_slice) != Some(b"trkseg") || point.is_some() {
                            return Err(invalid());
                        }
                        let mut lat = None;
                        let mut lon = None;
                        for a in e.attributes() {
                            let a = a.map_err(|_| invalid())?;
                            let value = a
                                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                                .map_err(|_| invalid())?;
                            match a.key.as_ref().as_bytes() {
                                b"lat" => lat = Some(value.parse::<f64>().map_err(|_| invalid())?),
                                b"lon" => lon = Some(value.parse::<f64>().map_err(|_| invalid())?),
                                _ => {}
                            }
                        }
                        point = Some((
                            Location {
                                latitude: lat.ok_or_else(invalid)?,
                                longitude: lon.ok_or_else(invalid)?,
                                altitude_meters: None,
                            }
                            .validate()?,
                            None,
                        ));
                    }
                    if matches!(name.as_slice(), b"time" | b"ele")
                        && stack.last().map(Vec::as_slice) == Some(b"trkpt")
                    {
                        field = name.clone();
                        text.clear();
                    }
                    stack.push(name);
                }
                Event::Text(e) => {
                    let value = e.xml10_content();
                    if !field.is_empty() {
                        text.push_str(&value);
                    } else if stack.is_empty() && !value.trim().is_empty() {
                        return Err(invalid());
                    }
                }
                Event::End(e) => {
                    let name = e.local_name().as_ref().as_bytes().to_vec();
                    if stack.pop() != Some(name.clone()) {
                        return Err(invalid());
                    }
                    if name == field {
                        let (location, time) = point.as_mut().ok_or_else(invalid)?;
                        match name.as_slice() {
                            b"time" => {
                                if time.is_some() {
                                    return Err(invalid());
                                }
                                *time = Some(timestamp(&text)?);
                            }
                            b"ele" => {
                                if location.altitude_meters.is_some() {
                                    return Err(invalid());
                                }
                                location.altitude_meters =
                                    Some(text.parse().map_err(|_| invalid())?);
                            }
                            _ => {}
                        }
                        field.clear();
                    }
                    if name == b"trkpt" {
                        let (location, time) = point.take().ok_or_else(invalid)?;
                        count += 1;
                        if count > 100000 {
                            return Err(Error::TooLarge);
                        }
                        let (unix_seconds, nanosecond) = time.ok_or_else(invalid)?;
                        segment.push(TrackPoint {
                            unix_seconds,
                            nanosecond,
                            location: location.validate()?,
                        });
                    }
                    if name == b"trkseg" {
                        segments.push(std::mem::take(&mut segment));
                    }
                }
                Event::DocType(_) => return Err(Error::Unsupported("GPX DTD")),
                Event::Empty(e)
                    if matches!(
                        e.local_name().as_ref().as_bytes(),
                        b"trkpt" | b"time" | b"ele" | b"gpx"
                    ) =>
                {
                    return Err(invalid());
                }
                Event::Eof => break,
                Event::CData(_) | Event::GeneralRef(_) => {
                    return Err(Error::Unsupported("GPX text encoding"));
                }
                _ => {}
            }
        }
        if !stack.is_empty() || !seen_root || point.is_some() || count == 0 {
            return Err(invalid());
        }
        Self::from_segments(segments)
    }
}
