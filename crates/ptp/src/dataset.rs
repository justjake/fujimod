use crate::{Error, Result};

/// PTP string: a character count including the terminator, then UTF-16LE.
pub fn write_string(out: &mut Vec<u8>, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.is_empty() {
        out.push(0);
        return;
    }
    out.push((units.len() + 1) as u8);
    for unit in units.iter().chain([&0]) {
        out.extend_from_slice(&unit.to_le_bytes());
    }
}

/// Cursor over a little-endian PTP dataset.
pub struct Reader<'a> {
    pub bytes: &'a [u8],
    pub offset: usize,
}
impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.offset + n;
        let slice = self
            .bytes
            .get(self.offset..end)
            .ok_or_else(|| Error::Protocol("dataset ended early".into()))?;
        self.offset = end;
        Ok(slice)
    }
    pub fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    pub fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn string(&mut self) -> Result<String> {
        let count = self.take(1)?[0] as usize;
        let units: Vec<u16> = self
            .take(2 * count)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .take_while(|u| *u != 0)
            .collect();
        Ok(String::from_utf16_lossy(&units))
    }
    pub fn u16_array(&mut self) -> Result<Vec<u16>> {
        let count = self.u32()? as usize;
        (0..count).map(|_| self.u16()).collect()
    }
    pub fn u32_array(&mut self) -> Result<Vec<u32>> {
        let count = self.u32()? as usize;
        (0..count).map(|_| self.u32()).collect()
    }
}

pub struct DeviceInfo {
    pub manufacturer: String,
    pub model: String,
    pub device_version: String,
    pub properties: Vec<u16>,
}
impl DeviceInfo {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut r = Reader::new(data);
        r.u16()?; // StandardVersion
        r.u32()?; // VendorExtensionID
        r.u16()?; // VendorExtensionVersion
        r.string()?; // VendorExtensionDesc
        r.u16()?; // FunctionalMode
        r.u16_array()?; // OperationsSupported
        r.u16_array()?; // EventsSupported
        let properties = r.u16_array()?;
        r.u16_array()?; // CaptureFormats
        r.u16_array()?; // ImageFormats
        Ok(Self {
            manufacturer: r.string()?,
            model: r.string()?,
            device_version: r.string()?,
            properties,
        })
    }
}

/// An ObjectInfo dataset (PIMA 15740 5.5.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectInfo {
    pub storage: u32,
    pub format: u16,
    pub size: u32,
    pub width: u32,
    pub height: u32,
    pub parent: u32,
    pub filename: String,
    pub capture_date: String,
    pub modification_date: String,
}
impl ObjectInfo {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut r = Reader::new(data);
        let storage = r.u32()?;
        let format = r.u16()?;
        r.u16()?; // ProtectionStatus
        let size = r.u32()?;
        r.u16()?; // ThumbFormat
        r.u32()?; // ThumbCompressedSize
        r.u32()?; // ThumbPixWidth
        r.u32()?; // ThumbPixHeight
        let width = r.u32()?;
        let height = r.u32()?;
        r.u32()?; // ImageBitDepth
        let parent = r.u32()?;
        r.u16()?; // AssociationType
        r.u32()?; // AssociationDesc
        r.u32()?; // SequenceNumber
        let filename = r.string()?;
        let capture_date = r.string()?;
        let modification_date = r.string()?;
        Ok(Self {
            storage,
            format,
            size,
            width,
            height,
            parent,
            filename,
            capture_date,
            modification_date,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_round_trip_with_terminator() {
        let mut out = Vec::new();
        write_string(&mut out, "FUP_FILE.dat");
        assert_eq!(out[0], 13);
        assert_eq!(out.len(), 1 + 26);
        assert_eq!(Reader::new(&out).string().unwrap(), "FUP_FILE.dat");
        let mut empty = Vec::new();
        write_string(&mut empty, "");
        assert_eq!(empty, [0]);
    }

    #[test]
    fn object_info_reads_size_dimensions_and_names() {
        let mut data = Vec::new();
        data.extend_from_slice(&0x0001_0001u32.to_le_bytes());
        data.extend_from_slice(&0x3801u16.to_le_bytes());
        data.extend_from_slice(&0u16.to_le_bytes());
        data.extend_from_slice(&10_586_497u32.to_le_bytes());
        data.extend_from_slice(&0x3808u16.to_le_bytes());
        for value in [0u32, 160, 120, 4896, 3264, 24, 0] {
            data.extend_from_slice(&value.to_le_bytes());
        }
        data.extend_from_slice(&0u16.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes());
        for text in ["DSCF0001.JPG", "20261211T120000", "", ""] {
            write_string(&mut data, text);
        }
        let info = ObjectInfo::parse(&data).unwrap();
        assert_eq!(info.format, 0x3801);
        assert_eq!(info.size, 10_586_497);
        assert_eq!((info.width, info.height), (4896, 3264));
        assert_eq!(info.filename, "DSCF0001.JPG");
        assert_eq!(info.capture_date, "20261211T120000");
    }
}
