//! Two parameter windows start with the same bytes from the registered GFX100S 2.13 update.
use super::{BANK_BYTES, Stabilizer, Timing};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read, path::PathBuf};

const UPDATE_BYTES: usize = 50_197_040;
const UPDATE_HASH: &str = "ea997915ac5accc79699392b47909bb29506f66ec8d571e5804dd1fb0408fd12";
const BANK_OFFSET: usize = 0x2f0c294 + 0x10c5c;
pub(super) const BANK_HASH: &str =
    "205ce19e7f6fc8434d1265e2a05801aee348c508b907244913731940592cc65b";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub registered_update: PathBuf,
}

/// Board selection. Omitting the secondary keeps the primary-only comparator.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardConfig {
    registered_update: PathBuf,
    #[serde(default)]
    secondary: Option<Secondary>,
}
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Secondary {
    PairedResetDisabledAdc,
}
impl BoardConfig {
    pub fn open(self) -> Result<Stabilizer, String> {
        let mut peer = Config {
            registered_update: self.registered_update,
        }
        .open()?;
        if self.secondary.is_some() {
            peer.attach_reset_disabled_secondary();
        }
        Ok(peer)
    }
}
impl Config {
    pub fn open(&self) -> Result<Stabilizer, String> {
        let mut file = File::open(&self.registered_update)
            .map_err(|e| format!("Cannot open registered GFX100S update: {e}"))?;
        let metadata = file.metadata().map_err(|e| e.to_string())?;
        if !metadata.is_file() || metadata.len() != UPDATE_BYTES as u64 {
            return Err("Incorrect registered GFX100S update extent".into());
        }
        let mut digest = Sha256::new();
        let mut chunk = [0; 65536];
        let mut offset = 0;
        let mut bank = Vec::with_capacity(BANK_BYTES);
        loop {
            let n = file.read(&mut chunk).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            let end = offset + n;
            if end > UPDATE_BYTES {
                return Err("GFX100S update changed during read".into());
            }
            digest.update(&chunk[..n]);
            let lo = offset.max(BANK_OFFSET);
            let hi = end.min(BANK_OFFSET + BANK_BYTES);
            if lo < hi {
                bank.extend(chunk[lo - offset..hi - offset].iter().map(|byte| !byte));
            }
            offset = end;
        }
        if offset != UPDATE_BYTES || format!("{:x}", digest.finalize()) != UPDATE_HASH {
            return Err("Incorrect registered GFX100S update digest".into());
        }
        if format!("{:x}", Sha256::digest(&bank)) != BANK_HASH {
            return Err("Incorrect GFX100S stabilizer bank digest".into());
        }
        Stabilizer::new(&bank, &bank, Timing::nominal())
    }
}

impl Timing {
    // Emulator tick intervals reproduce the observed ordering of the original workers.
    pub(super) fn nominal() -> Self {
        Self {
            compare: 500,
            worker: Some(1500),
            bank_worker: Some(1500),
            page_worker: Some(1500),
            error: 5000,
        }
    }
}
