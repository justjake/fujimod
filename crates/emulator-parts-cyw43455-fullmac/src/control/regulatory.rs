//! Virtual CLM download endpoint. It checks the container and target chip,
//! never interprets channel rules or authorizes radio use.
//!
//! DHD framing, country query, limits and chip mismatch status:
//! <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_common.c#5037>
//! (also dhd.h MAX_CLM_BUF_SIZE, WL_CCODE_NULL_COUNTRY and include/wlioctl.h).
//! Linux brcmf_c_download sends an unpadded final chunk:
//! <https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/common.c>
//!
//! Supported BLOB v1 subset inferred from public 43455 samples. Two contiguous
//! segments carry CLM data and a little-endian chip ID. Each has an IEEE CRC32,
//! as does the descriptor table starting at the version word.
//! <https://github.com/murata-wireless/cyw-fmac-fw/blob/252affb95ba08cf78a359de212595d2aff19592b/cyfmac43455-sdio.1MW.clm_blob>
//! <https://github.com/RPi-Distro/firmware-nonfree/blob/323b1ec66b69c7b8f0f5cfa47e282d085b2e129e/debian/added-firmware/cypress/cyfmac43455-sdio.clm_blob>

use super::word;
use serde::{Deserialize, Serialize};

/// wl_country_t with the DHD null country marker.
pub const NULL_COUNTRY: [u8; 12] = *b"#n\0\0\0\0\0\0#n\0\0";
/// Virtual worldwide profile. Both strings and revision zero are model choices.
pub const WORLD_COUNTRY: [u8; 12] = *b"X2\0\0\0\0\0\0X2\0\0";

const HEADER: usize = 60;
const TAG: &[u8] = b"CLM DATA";
const BEGIN: u32 = 2;
const END: u32 = 4;

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Regulatory {
    loaded: bool,
    mismatch: bool,
    download: Option<Download>,
}

// Checkpoints need only the header, running checksum and chip trailer.
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Download {
    header: Vec<u8>,
    consumed: usize,
    crc: u32,
    chip: [u8; 4],
}

fn crc32(previous: u32, bytes: &[u8]) -> u32 {
    let mut crc = !previous;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ ((crc & 1).wrapping_neg() & 0xedb8_8320);
        }
    }
    !crc
}

impl Download {
    fn payload_len(&self) -> Result<Option<usize>, String> {
        let h = &self.header;
        if h.len() > HEADER || !h.starts_with(&b"BLOB"[..h.len().min(4)]) {
            return Err("invalid CLM signature or header extent".into());
        }
        if h.len() < HEADER {
            return Ok(None);
        }
        let len = word(h, 28);
        if !(8..48 * 1024 - 64).contains(&len)
            || word(h, 4) != HEADER as u32
            || word(h, 8) != crc32(0, &h[12..])
            || word(h, 12) != 1
            || word(h, 16) != 2
            || word(h, 20) != 0
            || word(h, 24) != HEADER as u32
            || word(h, 36) != 0
            || word(h, 40) != 0
            || word(h, 44) != HEADER as u32 + len
            || word(h, 48) != 4
            || word(h, 56) != 0
        {
            return Err("unsupported CLM segment table".into());
        }
        Ok(Some(len as usize))
    }

    fn append(&mut self, bytes: &[u8], last: bool) -> Result<(), String> {
        let (prefix, bytes) = bytes.split_at(bytes.len().min(HEADER - self.header.len()));
        self.header.extend_from_slice(prefix);
        let Some(len) = self.payload_len()? else {
            return if last {
                Err("truncated CLM header".into())
            } else {
                Ok(())
            };
        };
        let start = self.consumed;
        let end = start + bytes.len();
        if end > len + 4 || last != (end == len + 4) {
            return Err("CLM download end disagrees with segment table".into());
        }
        if start < TAG.len() && !bytes.starts_with(&TAG[start..end.min(TAG.len())]) {
            return Err("invalid CLM data signature".into());
        }
        let (body, trailer) = bytes.split_at(bytes.len().min(len.saturating_sub(start)));
        self.crc = crc32(self.crc, body);
        self.chip[start.saturating_sub(len)..end.saturating_sub(len)].copy_from_slice(trailer);
        self.consumed = end;
        if (end >= len && self.crc != word(&self.header, 32))
            || (last && crc32(0, &self.chip) != word(&self.header, 52))
        {
            return Err("CLM segment checksum mismatch".into());
        }
        Ok(())
    }
}

impl Regulatory {
    pub fn validate(&self) -> Result<(), String> {
        let Some(d) = &self.download else {
            return Ok(());
        };
        let len = d.payload_len()?;
        if self.mismatch
            || d.header.is_empty()
            || len.is_none() && d.consumed != 0
            || d.consumed >= len.unwrap_or(0) + 4
            || d.chip[d.consumed.saturating_sub(len.unwrap_or(0))..]
                .iter()
                .any(|&x| x != 0)
            || d.consumed <= TAG.len() && d.crc != crc32(0, &TAG[..d.consumed])
            || len.is_some_and(|n| d.consumed >= n && d.crc != word(&d.header, 32))
        {
            return Err("invalid pending CLM download".into());
        }
        Ok(())
    }

    pub fn country(&self) -> [u8; 12] {
        if self.loaded {
            WORLD_COUNTRY
        } else {
            NULL_COUNTRY
        }
    }

    pub fn clmload_status(&self) -> i32 {
        if self.mismatch { 8 } else { 0 }
    }

    /// Consume one wl_dload_data_t after the iovar name. Framing errors
    /// leave the transfer retryable. A confirmed wrong chip ends it.
    pub fn clmload(&mut self, input: &[u8]) -> Result<(), String> {
        self.validate()?;
        if input.len() < 12 {
            return Err("truncated CLM download request".into());
        }
        let flags = word(input, 0);
        let len = word(input, 4) as usize;
        // Version 1, DL_TYPE_CLM. DHD rounds to eight bytes and may reuse
        // padding from a prior chunk. Only declared data enters the CRC.
        if flags & !(BEGIN | END) != 0x0002_1000
            || word(input, 8) != 0
            || !(1..=1408).contains(&len)
            || (input.len() != 12 + len && input.len() != (12 + len).next_multiple_of(8))
            || (flags & BEGIN != 0) != self.download.is_none()
        {
            return Err("invalid CLM download framing or sequence".into());
        }
        let last = flags & END != 0;
        let mut next = self.download.clone().unwrap_or_default();
        next.append(&input[12..12 + len], last)?;
        self.mismatch = false;
        if last {
            self.download = None;
            if u32::from_le_bytes(next.chip) != 0x4345 {
                self.mismatch = true;
                return Err("CLM chip ID mismatch".into());
            }
            self.loaded = true;
        } else {
            self.download = Some(next);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::checkpoint::Checkpoint;

    fn blob(len: u32, chip: u32) -> Vec<u8> {
        let mut body = TAG.to_vec();
        body.resize(len as usize, 0x37);
        let trailer = chip.to_le_bytes();
        let words = [
            0x424f4c42,
            60,
            0,
            1,
            2,
            0,
            60,
            len,
            crc32(0, &body),
            0,
            0,
            60 + len,
            4,
            crc32(0, &trailer),
            0,
        ];
        let mut data: Vec<_> = words.into_iter().flat_map(u32::to_le_bytes).collect();
        let crc = crc32(0, &data[12..]);
        data[8..12].copy_from_slice(&crc.to_le_bytes());
        data.extend(body);
        data.extend(trailer);
        data
    }

    fn frame(flags: u32, body: &[u8]) -> Vec<u8> {
        let mut data: Vec<_> = [0x0002_1000 | flags, body.len() as u32, 0]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        data.extend(body);
        data
    }

    #[test]
    fn arbitrary_boundaries_survive_restore() {
        assert_eq!(crc32(0, b"123456789"), 0xcbf4_3926);
        let data = blob(23, 0x4345);
        for split in 1..data.len() {
            let mut reg = Regulatory::default();
            reg.clmload(&frame(BEGIN, &data[..split])).unwrap();
            assert_eq!(reg.country(), NULL_COUNTRY);
            let saved = Checkpoint::encode("clm", &reg).unwrap();
            let mut restored: Regulatory = saved.decode("clm").unwrap();
            restored.validate().unwrap();
            restored.clmload(&frame(END, &data[split..])).unwrap();
            assert_eq!(restored.country(), WORLD_COUNTRY);
            assert_eq!(restored.clmload_status(), 0);
            restored.validate().unwrap();
        }
    }

    #[test]
    fn dhd_padding_and_failed_retry() {
        let data = blob(1501, 0x4345);
        let mut reg = Regulatory::default();
        for (i, chunk) in data.chunks(1408).enumerate() {
            let mut request = frame(if i == 0 { BEGIN } else { END }, chunk);
            request.resize(request.len().next_multiple_of(8), 0xab);
            if i == 1 {
                let mut broken = request.clone();
                broken[12] ^= 1;
                assert!(reg.clmload(&broken).is_err());
                assert_eq!(reg.country(), NULL_COUNTRY);
            }
            reg.clmload(&request).unwrap();
        }
        assert_eq!(reg.country(), WORLD_COUNTRY);
    }

    #[test]
    fn only_valid_other_chip_reports_mismatch() {
        let mut reg = Regulatory::default();
        assert!(reg.clmload(&frame(BEGIN | END, &blob(8, 0x4346))).is_err());
        assert_eq!(reg.clmload_status(), 8);
        assert_eq!(reg.country(), NULL_COUNTRY);
        reg.validate().unwrap();
        reg.clmload(&frame(BEGIN | END, &blob(8, 0x4345))).unwrap();
        assert_eq!(reg.clmload_status(), 0);
        assert_eq!(reg.country(), WORLD_COUNTRY);
    }

    #[test]
    fn rejects_bad_frames_and_invalid_checkpoints() {
        let mut reg = Regulatory::default();
        let data = blob(8, 0x4345);
        let valid = frame(BEGIN | END, &data);
        for i in 0..valid.len() {
            let mut broken = valid.clone();
            broken[i] ^= 1;
            assert!(reg.clmload(&broken).is_err());
            assert!(reg.download.is_none());
            assert_eq!(reg.clmload_status(), 0);
        }
        for bad in [
            vec![0; 11],
            frame(BEGIN, &[]),
            frame(BEGIN, &[0; 1409]),
            frame(BEGIN | END, &data[..59]),
            frame(BEGIN, &blob(48 * 1024 - 64, 0x4345)[..60]),
            [valid.as_slice(), &[0]].concat(),
        ] {
            assert!(reg.clmload(&bad).is_err());
        }
        reg.clmload(&frame(BEGIN, &data[..61])).unwrap();
        assert!(reg.clmload(&valid).is_err());
        reg.download.as_mut().unwrap().consumed = usize::MAX;
        assert!(reg.validate().is_err());
        assert!(reg.clmload(&valid).is_err());
    }
}
