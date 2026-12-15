//! Single-pass format detection including TIFF writers that put IFD0 after pixels.
use super::{Format, PREFIX_LIMIT, tiff};

/// Keep the prefix and a bounded region around a late TIFF directory.
/// Supply consecutive chunks in wire order. No allocation depends on a file offset.
#[derive(Debug, Default)]
pub struct Probe {
    prefix: Vec<u8>,
    directory: Option<Window>,
    position: u64,
}

#[derive(Debug)]
pub(super) struct Window {
    start: u64,
    data: Vec<u8>,
}

impl Window {
    pub(super) fn get(&self, offset: usize, size: usize) -> Option<&[u8]> {
        let start = usize::try_from((offset as u64).checked_sub(self.start)?).ok()?;
        self.data.get(start..start.checked_add(size)?)
    }

    fn append(&mut self, position: u64, bytes: &[u8]) {
        let skip = self.start.saturating_sub(position).min(bytes.len() as u64) as usize;
        let available = &bytes[skip..];
        let n = available.len().min(2 * PREFIX_LIMIT - self.data.len());
        self.data.extend_from_slice(&available[..n]);
    }
}

impl Probe {
    pub fn push(&mut self, chunk: &[u8]) {
        let old = self.prefix.len();
        let n = chunk.len().min(PREFIX_LIMIT - old);
        self.prefix.extend_from_slice(&chunk[..n]);
        if old < 8 && self.prefix.len() >= 8 {
            let raw = self.prefix[4..8].try_into().unwrap();
            let offset = match &self.prefix[..4] {
                b"II\x2a\0" => u32::from_le_bytes(raw),
                b"MM\0\x2a" => u32::from_be_bytes(raw),
                _ => 0,
            };
            if offset >= (PREFIX_LIMIT / 2) as u32 {
                // Some writers place BitsPerSample just before IFD0. Retain
                // that region even when the offset arrives across chunks.
                self.directory = Some(Window {
                    start: u64::from(offset).saturating_sub(PREFIX_LIMIT as u64).max(8),
                    data: Vec::new(),
                });
            }
        }
        if let Some(region) = &mut self.directory {
            region.append(self.position, chunk);
        }
        self.position = self.position.saturating_add(chunk.len() as u64);
    }

    /// Identify the image after the transfer completes.
    pub fn format(&self) -> Result<Format, String> {
        if self.directory.is_some() {
            tiff(&self.prefix, false, self.directory.as_ref()).map(|v| v.0)
        } else {
            Format::identify(&self.prefix)
        }
    }

    /// Get stored image dimensions, when present within the retained metadata.
    pub fn dimensions(&self) -> Result<(u16, u16), String> {
        if self.directory.is_some() {
            tiff(&self.prefix, true, self.directory.as_ref()).map(|v| v.1)
        } else {
            self.format()?.dimensions(&self.prefix)
        }
    }
}
