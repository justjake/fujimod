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
    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self
            .offset
            .checked_add(n)
            .ok_or_else(|| Error::Protocol("dataset offset overflow".into()))?;
        let slice = self
            .bytes
            .get(self.offset..end)
            .ok_or_else(|| Error::Protocol("dataset ended early".into()))?;
        self.offset = end;
        Ok(slice)
    }
    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    pub fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    pub fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.offset)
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

/// A device can advertise different capabilities in each connection mode.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeviceInfo {
    pub standard_version: u16,
    pub vendor_extension_id: u32,
    pub vendor_extension_version: u16,
    pub vendor_extension_description: String,
    pub functional_mode: u16,
    pub operations: Vec<u16>,
    pub events: Vec<u16>,
    pub properties: Vec<u16>,
    pub capture_formats: Vec<u16>,
    pub image_formats: Vec<u16>,
    pub manufacturer: String,
    pub model: String,
    pub device_version: String,
    pub serial_number: String,
}
impl DeviceInfo {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut r = Reader::new(data);
        Ok(Self {
            standard_version: r.u16()?,
            vendor_extension_id: r.u32()?,
            vendor_extension_version: r.u16()?,
            vendor_extension_description: r.string()?,
            functional_mode: r.u16()?,
            operations: r.u16_array()?,
            events: r.u16_array()?,
            properties: r.u16_array()?,
            capture_formats: r.u16_array()?,
            image_formats: r.u16_array()?,
            manufacturer: r.string()?,
            model: r.string()?,
            device_version: r.string()?,
            serial_number: if r.remaining() == 0 {
                String::new()
            } else {
                r.string()?
            },
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageInfo {
    pub storage_type: u16,
    pub filesystem_type: u16,
    pub access: u16,
    pub capacity: u64,
    pub free_bytes: u64,
    pub free_images: u32,
    pub description: String,
    pub volume_label: String,
}
impl StorageInfo {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut r = Reader::new(data);
        Ok(Self {
            storage_type: r.u16()?,
            filesystem_type: r.u16()?,
            access: r.u16()?,
            capacity: r.u64()?,
            free_bytes: r.u64()?,
            free_images: r.u32()?,
            description: r.string()?,
            volume_label: r.string()?,
        })
    }
}

/// An ObjectInfo dataset (PIMA 15740 5.5.2).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ObjectInfo {
    pub storage: u32,
    pub format: u16,
    pub protection: u16,
    pub size: u32,
    pub thumb_format: u16,
    pub thumb_size: u32,
    pub thumb_width: u32,
    pub thumb_height: u32,
    pub width: u32,
    pub height: u32,
    pub bit_depth: u32,
    pub parent: u32,
    pub association_type: u16,
    pub association_description: u32,
    pub sequence: u32,
    pub filename: String,
    pub capture_date: String,
    pub modification_date: String,
    pub keywords: String,
}
impl ObjectInfo {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut r = Reader::new(data);
        Ok(Self {
            storage: r.u32()?,
            format: r.u16()?,
            protection: r.u16()?,
            size: r.u32()?,
            thumb_format: r.u16()?,
            thumb_size: r.u32()?,
            thumb_width: r.u32()?,
            thumb_height: r.u32()?,
            width: r.u32()?,
            height: r.u32()?,
            bit_depth: r.u32()?,
            parent: r.u32()?,
            association_type: r.u16()?,
            association_description: r.u32()?,
            sequence: r.u32()?,
            filename: r.string()?,
            capture_date: r.string()?,
            modification_date: r.string()?,
            keywords: if r.remaining() == 0 {
                String::new()
            } else {
                r.string()?
            },
        })
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        out.extend(self.storage.to_le_bytes());
        out.extend(self.format.to_le_bytes());
        out.extend(self.protection.to_le_bytes());
        out.extend(self.size.to_le_bytes());
        out.extend(self.thumb_format.to_le_bytes());
        for n in [
            self.thumb_size,
            self.thumb_width,
            self.thumb_height,
            self.width,
            self.height,
            self.bit_depth,
            self.parent,
        ] {
            out.extend(n.to_le_bytes());
        }
        out.extend(self.association_type.to_le_bytes());
        out.extend(self.association_description.to_le_bytes());
        out.extend(self.sequence.to_le_bytes());
        for s in [
            &self.filename,
            &self.capture_date,
            &self.modification_date,
            &self.keywords,
        ] {
            checked_string(&mut out, s)?;
        }
        Ok(out)
    }
}

pub fn checked_string(out: &mut Vec<u8>, value: &str) -> Result<()> {
    if value.contains('\0') || value.encode_utf16().count() > 254 {
        return Err(Error::Protocol("invalid PTP string".into()));
    }
    write_string(out, value);
    Ok(())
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
