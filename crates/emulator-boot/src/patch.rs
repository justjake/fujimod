//! Emulator-only guest-memory patches for diagnostic runs.
//!
//! A patch file lists byte replacements at physical addresses and the guest time (milliseconds
//! after the run starts) at which each is applied. Every entry names the bytes it expects to
//! replace; a run whose guest holds other bytes stops instead of writing. Patches touch guest RAM
//! only, for the length of one run, and never write a firmware update file.
use crate::host::Memory;
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, ops::Range, path::Path};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    patch: Vec<Entry>,
}

/// One checked byte replacement. A patch file lists them; an XP5 boot manifest lists those its
/// configuration always applies (`[[patch]]`).
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub address: u64,
    pub original_hex: String,
    pub patched_hex: String,
    /// Guest milliseconds after the run starts; the code must not have run yet.
    pub at_ms: u64,
    pub reason: String,
}

pub(crate) struct Patch {
    address: u64,
    original: Vec<u8>,
    patched: Vec<u8>,
    at_ms: u64,
    reason: String,
    /// The guest may already hold the patched bytes (a snapshot saved after the patch); then
    /// the patch is skipped.
    may_be_applied: bool,
}

/// A mod build's RAM overlay (`ram-overlay.json`, the file an SD startup card is built from):
/// regions of bytes from files beside it, and checked word edits of the stock code that branch
/// into them. Code a mod writes into the image at run time is not part of it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OverlayFile {
    regions: Vec<OverlayRegion>,
    #[serde(default)]
    edits: Vec<OverlayEdit>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OverlayRegion {
    name: String,
    address: u64,
    size: u64,
    /// Relative to the overlay file's directory.
    file: String,
    sha256: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OverlayEdit {
    address: u64,
    old: u32,
    new: u32,
    what: String,
}

fn bytes(text: &str) -> Result<Vec<u8>, String> {
    let digits: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if !digits.is_ascii() {
        return Err(format!("non-ASCII hex string {text:?}"));
    }
    if !digits.len().is_multiple_of(2) {
        return Err(format!("odd hex string {text:?}"));
    }
    (0..digits.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&digits[i..i + 2], 16).map_err(|e| format!("{text:?}: {e}")))
        .collect()
}

fn check_range(ranges: &[Range<u64>], address: u64, length: u64) -> Result<(), String> {
    if let Some(end) = address.checked_add(length)
        && (ranges.is_empty()
            || ranges
                .iter()
                .any(|range| range.contains(&address) && end <= range.end))
    {
        return Ok(());
    }
    Err(format!(
        "patch at {address:#x}+{length:#x} is outside configured RAM windows"
    ))
}

/// Ordered checked byte replacements relative to the current run.
#[derive(Default)]
pub struct Schedule {
    patches: VecDeque<Patch>,
    /// A configured patch found its site empty: the run began with no firmware image in RAM (a
    /// ROM or SD card start). Its patches wait until the image runs.
    image_pending: bool,
    /// A processor has started to run the firmware image in RAM.
    image_entered: bool,
}

impl Schedule {
    pub fn from_path(path: Option<&Path>, allowed: &[Range<u64>]) -> Result<Self, String> {
        match path {
            Some(path) => Ok(Self {
                patches: load(path, allowed)?.into(),
                ..Self::default()
            }),
            None => Ok(Self::default()),
        }
    }

    /// Add a configuration's own patches. A guest that already holds the patched bytes (a run
    /// resumed from a snapshot saved after them) skips them.
    pub fn add_configured(
        &mut self,
        entries: &[Entry],
        allowed: &[Range<u64>],
    ) -> Result<(), String> {
        for entry in entries {
            let mut patch = entry_patch(entry, allowed)?;
            patch.may_be_applied = true;
            self.patches.push_back(patch);
        }
        self.patches
            .make_contiguous()
            .sort_by_key(|patch| patch.at_ms);
        Ok(())
    }

    /// Whether the patches wait for the firmware image to run. A card's loader reads the image
    /// into RAM and checks it (the SD boot v1 loader computes a CRC over what it read) before it
    /// branches there, so a patch written when its stock bytes appear would fail that check.
    pub fn image_pending(&self) -> bool {
        self.image_pending
    }

    /// A processor runs the firmware image in RAM: the waiting patches apply at this boundary.
    pub fn image_entered(&mut self) {
        self.image_pending = false;
        self.image_entered = true;
    }

    /// Add a RAM overlay, applied at the first boundary of the run (after a snapshot is loaded),
    /// ahead of every timed patch. Each region must find RAM that is all zero (unused) or that
    /// already holds the region; each edit must find its stock word or its new one.
    pub fn add_ram_overlay(&mut self, path: &Path, allowed: &[Range<u64>]) -> Result<(), String> {
        let overlay = load_overlay(path, allowed)?;
        for patch in overlay.into_iter().rev() {
            self.patches.push_front(patch);
        }
        Ok(())
    }

    /// Apply at the stopped boundary and return the next guest deadline.
    pub fn advance(
        &mut self,
        memory: &dyn Memory,
        now: u64,
        start: u64,
        ticks_per_second: u64,
    ) -> Result<Option<u64>, String> {
        let deadline = |patch: &Patch| start.saturating_add(patch.at_ticks(ticks_per_second));
        while let Some(patch) = self.patches.front() {
            let at = deadline(patch);
            if now < at {
                return Ok(Some(at));
            }
            if !self.image_entered && patch.site_is_empty(memory)? {
                self.image_pending = true;
            }
            if self.image_pending {
                // Look again a guest millisecond later.
                return Ok(Some(now.saturating_add((ticks_per_second / 1000).max(1))));
            }
            patch.apply(memory, now)?;
            self.patches.pop_front();
        }
        Ok(None)
    }
}

/// Read a patch file; entries are ordered by their time. Ticks are not needed until the run starts.
fn load(path: &Path, allowed: &[Range<u64>]) -> Result<Vec<Patch>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let file: File = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut patches = file
        .patch
        .iter()
        .map(|entry| entry_patch(entry, allowed))
        .collect::<Result<Vec<_>, String>>()?;
    patches.sort_by_key(|patch| patch.at_ms);
    Ok(patches)
}

fn entry_patch(entry: &Entry, allowed: &[Range<u64>]) -> Result<Patch, String> {
    let original = bytes(&entry.original_hex)?;
    let patched = bytes(&entry.patched_hex)?;
    if original.is_empty() || original.len() != patched.len() || entry.reason.trim().is_empty() {
        return Err(format!(
            "patch at {:#x} needs equal nonempty byte strings and a reason",
            entry.address
        ));
    }
    check_range(allowed, entry.address, original.len() as u64)?;
    Ok(Patch {
        address: entry.address,
        original,
        patched,
        at_ms: entry.at_ms,
        reason: entry.reason.clone(),
        may_be_applied: false,
    })
}

/// Read a RAM overlay: its regions (hash-checked files beside it) and its word edits, as
/// patches at the start of the run. Regions and edits must not overlap one another.
fn load_overlay(path: &Path, allowed: &[Range<u64>]) -> Result<Vec<Patch>, String> {
    use sha2::{Digest, Sha256};
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let file: OverlayFile =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let directory = path.parent().unwrap_or(Path::new("."));
    let mut patches = Vec::new();
    for region in file.regions {
        if !Path::new(&region.file)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
        {
            return Err(format!(
                "RAM overlay region {}: {} leaves the overlay's directory",
                region.name, region.file
            ));
        }
        let source = directory.join(&region.file);
        let bytes = std::fs::read(&source).map_err(|e| format!("{}: {e}", source.display()))?;
        let digest: String = Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        if !digest.eq_ignore_ascii_case(&region.sha256) || bytes.len() as u64 != region.size {
            return Err(format!(
                "RAM overlay region {}: {} has {} bytes with SHA-256 {digest}, the overlay names {} bytes with {}",
                region.name,
                source.display(),
                bytes.len(),
                region.size,
                region.sha256
            ));
        }
        if bytes.is_empty() {
            return Err(format!("RAM overlay region {} is empty", region.name));
        }
        check_range(allowed, region.address, region.size)?;
        patches.push(Patch {
            address: region.address,
            original: vec![0; bytes.len()],
            patched: bytes,
            at_ms: 0,
            reason: format!("RAM overlay region {}", region.name),
            may_be_applied: true,
        });
    }
    for edit in file.edits {
        if !edit.address.is_multiple_of(4) {
            return Err(format!(
                "RAM overlay edit {} at {:#x} is not word-aligned",
                edit.what, edit.address
            ));
        }
        check_range(allowed, edit.address, 4)?;
        patches.push(Patch {
            address: edit.address,
            original: edit.old.to_le_bytes().to_vec(),
            patched: edit.new.to_le_bytes().to_vec(),
            at_ms: 0,
            reason: format!("RAM overlay edit {}", edit.what),
            may_be_applied: true,
        });
    }
    let mut spans: Vec<(u64, u64)> = patches
        .iter()
        .map(|patch| (patch.address, patch.address + patch.original.len() as u64))
        .collect();
    spans.sort_unstable();
    if let Some(pair) = spans.windows(2).find(|pair| pair[0].1 > pair[1].0) {
        return Err(format!(
            "RAM overlay {}: {:#x}..{:#x} overlaps {:#x}..{:#x}",
            path.display(),
            pair[0].0,
            pair[0].1,
            pair[1].0,
            pair[1].1
        ));
    }
    Ok(patches)
}

/// The first byte at which `current` and `expected` differ, for a message about a long span.
fn first_difference(current: &[u8], expected: &[u8]) -> String {
    match current.iter().zip(expected).position(|(a, b)| a != b) {
        Some(offset) if current.len() > 16 => format!(
            "differs first at +{offset:#x} ({:#04x}, expected {:#04x}; {} of {} bytes differ)",
            current[offset],
            expected[offset],
            current.iter().zip(expected).filter(|(a, b)| a != b).count(),
            current.len()
        ),
        _ => format!("holds {current:02x?}, expected {expected:02x?}"),
    }
}

impl Patch {
    /// Guest ticks after the run starts at which the patch applies.
    pub(crate) fn at_ticks(&self, ticks_per_second: u64) -> u64 {
        (u128::from(self.at_ms) * u128::from(ticks_per_second) / 1000).min(u128::from(u64::MAX))
            as u64
    }

    /// Whether a configured patch's site is all zero while its stock bytes are not: the
    /// firmware image is not in RAM yet, as at the first boundary of a ROM or SD card start.
    fn site_is_empty(&self, memory: &dyn Memory) -> Result<bool, String> {
        if !self.may_be_applied || self.original.iter().all(|byte| *byte == 0) {
            return Ok(false);
        }
        let mut current = vec![0u8; self.original.len()];
        memory
            .read(self.address, &mut current)
            .map_err(|e| format!("patch at {:#x}: {e}", self.address))?;
        Ok(current.iter().all(|byte| *byte == 0))
    }

    pub(crate) fn apply(&self, memory: &dyn Memory, now: u64) -> Result<(), String> {
        let mut current = vec![0u8; self.original.len()];
        memory
            .read(self.address, &mut current)
            .map_err(|e| format!("patch at {:#x}: {e}", self.address))?;
        if self.may_be_applied && current == self.patched {
            eprintln!(
                "FUJIMOD patch: {:#x}+{:#x} already holds its bytes at {now}: {}",
                self.address,
                self.patched.len(),
                self.reason
            );
            return Ok(());
        }
        if current != self.original {
            return Err(format!(
                "patch at {:#x}+{:#x} ({}): the guest {}",
                self.address,
                self.original.len(),
                self.reason,
                first_difference(&current, &self.original)
            ));
        }
        memory
            .write(self.address, &self.patched)
            .map_err(|e| format!("patch at {:#x}: {e}", self.address))?;
        if self.patched.len() <= 32 {
            eprintln!(
                "FUJIMOD patch: {:#x} {:02x?} -> {:02x?} at {now}: {}",
                self.address, self.original, self.patched, self.reason
            );
        } else {
            eprintln!(
                "FUJIMOD patch: {:#x}+{:#x} written at {now}: {}",
                self.address,
                self.patched.len(),
                self.reason
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const RANGES: [Range<u64>; 2] = [0..0x8000_0000, 0xfa20_0000..0xfa30_0000];
    /// The test RAM the overlay and configured-patch tests allow.
    const OVERLAY_RAM: &[Range<u64>] = std::slice::from_ref(&(0..0x200));
    const PATCH_RAM: &[Range<u64>] = std::slice::from_ref(&(0..0x40));

    #[test]
    fn hex_strings_decode_and_odd_ones_are_refused() {
        assert_eq!(bytes("f9 d0").unwrap(), [0xf9, 0xd0]);
        assert_eq!(bytes("00bf").unwrap(), [0x00, 0xbf]);
        assert!(bytes("f9d").is_err());
        assert!(bytes("zz").is_err());
    }

    #[test]
    fn patches_may_name_companion_sram_or_dram_and_nothing_else() {
        assert!(check_range(&RANGES, 0xfa20_0000, 2).is_ok());
        assert!(check_range(&RANGES, 0x100, 4).is_ok());
        assert!(check_range(&RANGES, 0x3000_0100, 4).is_ok());
        assert!(check_range(&RANGES, 0x7fff_fffc, 4).is_ok());
        assert!(check_range(&RANGES, 0x7fff_fffe, 4).is_err());
        assert!(check_range(&RANGES, 0xf000_0000, 4).is_err());
        assert!(check_range(&RANGES, 0xff90_7200, 4).is_err());
        assert!(check_range(&RANGES, u64::MAX, 4).is_err());
    }

    fn sample(name: &str) -> std::path::PathBuf {
        let path =
            std::env::temp_dir().join(format!("patch-sample-{name}-{}.toml", std::process::id()));
        std::fs::write(
            &path,
            "[[patch]]\naddress = 0xfa2057f6\noriginal_hex = \"0000\"\npatched_hex = \"00bf\"\nat_ms = 5\nreason = \"x\"\n\
             [[patch]]\naddress = 0x30000100\noriginal_hex = \"00000000\"\npatched_hex = \"01000000\"\nat_ms = 9\nreason = \"y\"\n",
        )
        .unwrap();
        path
    }

    #[test]
    fn a_patch_file_loads_its_entries() {
        let path = sample("entries");
        let patches = load(&path, &RANGES).unwrap();
        std::fs::remove_file(&path).ok();
        assert_eq!(patches.len(), 2);
    }

    #[test]
    fn patch_times_convert_to_ticks_when_the_run_starts() {
        let path = sample("ticks");
        let patches = load(&path, &RANGES).unwrap();
        std::fs::remove_file(&path).ok();
        assert_eq!(patches[0].at_ticks(1_000), 5);
        assert_eq!(patches[0].at_ticks(2_000), 10);
    }

    struct Ram(std::cell::RefCell<Vec<u8>>);
    impl Memory for Ram {
        fn read(&self, address: u64, data: &mut [u8]) -> Result<(), String> {
            let ram = self.0.borrow();
            data.copy_from_slice(&ram[address as usize..address as usize + data.len()]);
            Ok(())
        }
        fn write(&self, address: u64, data: &[u8]) -> Result<(), String> {
            self.0.borrow_mut()[address as usize..address as usize + data.len()]
                .copy_from_slice(data);
            Ok(())
        }
    }

    /// An overlay of one 6-byte region at 0x100 and one edit at 0x40 in a fresh directory.
    fn overlay(name: &str, region: &[u8], sha256: &str) -> std::path::PathBuf {
        let directory =
            std::env::temp_dir().join(format!("ram-overlay-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("region.bin"), region).unwrap();
        let path = directory.join("ram-overlay.json");
        std::fs::write(
            &path,
            format!(
                r#"{{"regions":[{{"name":"r","address":256,"size":{},"file":"region.bin","sha256":"{sha256}"}}],
                    "edits":[{{"address":64,"old":3,"new":4,"what":"hook"}}]}}"#,
                region.len()
            ),
        )
        .unwrap();
        path
    }

    const REGION: [u8; 6] = [1, 2, 3, 4, 5, 6];
    const REGION_SHA256: &str = "7192385c3c0605de55bb9476ce1d90748190ecb32a8eed7f5207b30cf6a1fe89";

    #[test]
    fn a_ram_overlay_writes_its_region_and_edits_once() {
        let path = overlay("once", &REGION, REGION_SHA256);
        let ram = Ram(std::cell::RefCell::new(vec![0; 0x200]));
        ram.0.borrow_mut()[0x40] = 3;
        let mut schedule = Schedule::default();
        schedule.add_ram_overlay(&path, OVERLAY_RAM).unwrap();
        assert_eq!(schedule.advance(&ram, 0, 0, 1000).unwrap(), None);
        assert_eq!(&ram.0.borrow()[0x100..0x106], &REGION);
        assert_eq!(&ram.0.borrow()[0x40..0x44], &[4, 0, 0, 0]);
        // A run resumed from a snapshot saved after the overlay finds it in place.
        let mut again = Schedule::default();
        again.add_ram_overlay(&path, OVERLAY_RAM).unwrap();
        assert_eq!(again.advance(&ram, 0, 0, 1000).unwrap(), None);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn a_ram_overlay_refuses_used_memory_a_wrong_word_or_a_wrong_hash() {
        let path = overlay("refuse", &REGION, REGION_SHA256);
        let ram = Ram(std::cell::RefCell::new(vec![0; 0x200]));
        ram.0.borrow_mut()[0x40] = 3;
        ram.0.borrow_mut()[0x102] = 9;
        let mut schedule = Schedule::default();
        schedule.add_ram_overlay(&path, OVERLAY_RAM).unwrap();
        let error = schedule.advance(&ram, 0, 0, 1000).unwrap_err();
        assert!(error.contains("RAM overlay region r"), "{error}");
        let ram = Ram(std::cell::RefCell::new(vec![0; 0x200]));
        ram.0.borrow_mut()[0x40] = 7;
        let mut schedule = Schedule::default();
        schedule.add_ram_overlay(&path, OVERLAY_RAM).unwrap();
        let error = schedule.advance(&ram, 0, 0, 1000).unwrap_err();
        assert!(error.contains("RAM overlay edit hook"), "{error}");
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
        let path = overlay("hash", &REGION, &"0".repeat(64));
        let mut schedule = Schedule::default();
        assert!(schedule.add_ram_overlay(&path, OVERLAY_RAM).is_err());
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn configured_patches_skip_bytes_a_snapshot_already_holds() {
        let entry = Entry {
            address: 0x10,
            original_hex: "0000".into(),
            patched_hex: "00bf".into(),
            at_ms: 1,
            reason: "x".into(),
        };
        let ram = Ram(std::cell::RefCell::new(vec![0; 0x40]));
        ram.0.borrow_mut()[0x11] = 0xbf;
        let mut schedule = Schedule::default();
        schedule.add_configured(&[entry], PATCH_RAM).unwrap();
        assert_eq!(schedule.advance(&ram, 1, 0, 1000).unwrap(), None);
    }

    #[test]
    fn patches_outside_the_companion_sram_and_dram_are_refused() {
        assert!(check_range(&RANGES, 0xfa20_57f6, 2).is_ok());
        assert!(check_range(&RANGES, 0xfa2f_fffe, 2).is_ok());
        assert!(check_range(&RANGES, 0xfa2f_ffff, 2).is_err());
        assert!(check_range(&RANGES, 0x8000_0000, 2).is_err());
        assert!(check_range(&RANGES, u64::MAX, 2).is_err());
    }
}
