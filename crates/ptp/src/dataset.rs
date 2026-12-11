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
}
