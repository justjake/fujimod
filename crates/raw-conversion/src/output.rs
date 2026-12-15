//! Identify conversion output independently of the requested profile format.
//!
//! D185 codes: [public profile reference, pinned revision](https://github.com/zgrimz/fujifilm-ptp-reference/blob/d78c79b7558169bace8cace483daf6975eb148aa/docs/06-conversion-profile.md#parameter-table).
//! TIFF uses the classic [TIFF 6.0](https://download.osgeo.org/libtiff/doc/TIFF6.pdf)
//! header and IFD0 SHORT BitsPerSample (258). HEIF uses the first FileTypeBox
//! and HEVC still-image brands `heic`/`heix` from the
//! [HEIF brand table](https://nokiatech.github.io/heif/technical.html).
//! Header identification does not establish decodability. The parser
//! rejects BigTIFF, mixed/absent TIFF sample depths, missing metadata,
//! and generic `mif1` without a HEVC still-image brand (which could be AVIF).

mod probe;
pub use probe::Probe;

/// Maximum prefix inspected. Use [`Probe`] for streams with a late TIFF directory.
pub const PREFIX_LIMIT: usize = 64 * 1024;

/// Output formats supported by the RAW conversion profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Format {
    Jpeg,
    Tiff8,
    Tiff16,
    Heif,
}

impl Format {
    /// D185 output-format value; availability remains camera dependent.
    pub const fn code(self) -> u32 {
        match self {
            Self::Jpeg => 7,
            Self::Tiff8 => 9,
            Self::Tiff16 => 11,
            Self::Heif => 18,
        }
    }

    /// Conventional camera filename extension without a leading dot.
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Tiff8 | Self::Tiff16 => "tif",
            Self::Heif => "hif",
        }
    }

    /// Read primary dimensions within the bounded prefix. TIFF dimensions must
    /// be nonzero scalar SHORT/LONG values fitting u16. HEIF uses the primary item
    /// spatial extents, before rotation or clean-aperture cropping.
    pub fn dimensions(self, prefix: &[u8]) -> Result<(u16, u16), String> {
        let bytes = &prefix[..prefix.len().min(PREFIX_LIMIT)];
        if Self::identify(bytes)? != self {
            return Err("output format differs from dimension request".into());
        }
        match self {
            Self::Jpeg => {
                let summary = crate::jpeg::inspect(bytes)?;
                if summary.width == 0 || summary.height == 0 {
                    return Err("JPEG dimensions unavailable in prefix".into());
                }
                Ok((summary.width, summary.height))
            }
            Self::Tiff8 | Self::Tiff16 => tiff(bytes, true, None).map(|(_, dimensions)| dimensions),
            Self::Heif => {
                let (width, height) = fujimod_photo_metadata::heif_primary_dimensions(bytes)
                    .map_err(|error| error.to_string())?;
                Ok((
                    u16::try_from(width).map_err(|_| "HEIF width exceeds u16")?,
                    u16::try_from(height).map_err(|_| "HEIF height exceeds u16")?,
                ))
            }
        }
    }

    /// Identify a header, inspecting at most [`PREFIX_LIMIT`] bytes.
    ///
    /// A short prefix may return an error even for a valid file. TIFF's complete
    /// first directory and its sample depths, or HEIF's complete first `ftyp`
    /// box, must fit. JPEG requires SOI followed by a marker prefix. No pixel
    /// data, later directories, or embedded previews are inspected.
    pub fn identify(prefix: &[u8]) -> Result<Self, String> {
        let bytes = &prefix[..prefix.len().min(PREFIX_LIMIT)];
        if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
            return Ok(Self::Jpeg);
        }
        if bytes.starts_with(b"II\x2a\0") || bytes.starts_with(b"MM\0\x2a") {
            return tiff(bytes, false, None).map(|(format, _)| format);
        }
        if bytes.get(4..8) == Some(b"ftyp") {
            return heif(bytes);
        }
        Err("unrecognized or incomplete conversion output header".into())
    }
}

fn span(bytes: &[u8], offset: usize, len: usize) -> Result<&[u8], String> {
    offset
        .checked_add(len)
        .and_then(|end| bytes.get(offset..end))
        .ok_or_else(|| "output metadata exceeds available bounded prefix".into())
}

fn tiff(
    bytes: &[u8],
    dimensions: bool,
    directory: Option<&probe::Window>,
) -> Result<(Format, (u16, u16)), String> {
    let little = bytes.starts_with(b"II");
    let short = |b: &[u8]| {
        if little {
            u16::from_le_bytes([b[0], b[1]])
        } else {
            u16::from_be_bytes([b[0], b[1]])
        }
    };
    let long = |b: &[u8]| {
        let b = [b[0], b[1], b[2], b[3]];
        if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        }
    };
    let read = |at: usize, n: usize| {
        span(bytes, at, n).or_else(|err| directory.and_then(|window| window.get(at, n)).ok_or(err))
    };
    let offset = usize::try_from(long(read(4, 4)?)).map_err(|_| "TIFF offset overflow")?;
    if offset < 8 {
        return Err("invalid TIFF IFD0 offset".into());
    }
    let count = usize::from(short(read(offset, 2)?));
    let table = read(offset + 2, count * 12 + 4)?;
    let mut depth = None;
    let mut width = None;
    let mut height = None;
    for entry in table[..count * 12].as_chunks::<12>().0 {
        let tag = short(entry);
        if dimensions && matches!(tag, 256 | 257) {
            if long(&entry[4..]) != 1 {
                return Err("TIFF dimension must be scalar".into());
            }
            let value = match short(&entry[2..]) {
                3 => u32::from(short(&entry[8..])),
                4 => long(&entry[8..]),
                _ => return Err("TIFF dimension must be SHORT or LONG".into()),
            };
            let value = u16::try_from(value)
                .ok()
                .filter(|v| *v != 0)
                .ok_or("TIFF dimension is zero or exceeds u16")?;
            let target = if tag == 256 { &mut width } else { &mut height };
            if target.replace(value).is_some() {
                return Err("duplicate TIFF dimension".into());
            }
        }
        if short(entry) != 258 {
            continue;
        }
        if depth.is_some() {
            return Err("duplicate TIFF BitsPerSample".into());
        }
        if short(&entry[2..]) != 3 {
            return Err("TIFF BitsPerSample is not SHORT".into());
        }
        let count = usize::try_from(long(&entry[4..])).map_err(|_| "TIFF sample count overflow")?;
        let size = count.checked_mul(2).ok_or("TIFF sample count overflow")?;
        if count == 0 {
            return Err("empty TIFF BitsPerSample".into());
        }
        let values = if size <= 4 {
            &entry[8..8 + size]
        } else {
            let offset =
                usize::try_from(long(&entry[8..])).map_err(|_| "TIFF sample offset overflow")?;
            if offset < 8 {
                return Err("invalid TIFF sample offset".into());
            }
            read(offset, size)?
        };
        let first = short(values);
        if !values
            .as_chunks::<2>()
            .0
            .iter()
            .all(|value| short(value) == first)
        {
            return Err("mixed TIFF sample depths".into());
        }
        depth = Some(match first {
            8 => Format::Tiff8,
            16 => Format::Tiff16,
            _ => return Err("unsupported TIFF sample depth".into()),
        });
    }
    let depth = depth.ok_or("TIFF IFD0 has no BitsPerSample")?;
    let size = if dimensions {
        (
            width.ok_or("missing TIFF width")?,
            height.ok_or("missing TIFF height")?,
        )
    } else {
        (0, 0)
    };
    Ok((depth, size))
}

fn heif(bytes: &[u8]) -> Result<Format, String> {
    let size = u32::from_be_bytes(span(bytes, 0, 4)?.try_into().unwrap());
    let (size, header) = if size == 1 {
        (
            u64::from_be_bytes(span(bytes, 8, 8)?.try_into().unwrap()),
            16,
        )
    } else {
        (u64::from(size), 8)
    };
    let size = usize::try_from(size).map_err(|_| "HEIF box size overflow")?;
    if size < header + 8 || (size - header) % 4 != 0 {
        return Err("invalid HEIF FileTypeBox size".into());
    }
    let payload = span(bytes, header, size - header)?;
    let supported = |brand: &[u8]| brand == b"heic" || brand == b"heix";
    if supported(&payload[..4])
        || payload[8..]
            .as_chunks::<4>()
            .0
            .iter()
            .any(|brand| supported(brand))
    {
        Ok(Format::Heif)
    } else {
        Err("no supported HEVC still-image brand in FileTypeBox".into())
    }
}
