//! The handover cache: the board a Hypervisor start reaches when its EL3
//! stages end on Unicorn, kept so a later start with the same inputs skips
//! those stages and resumes on the Hypervisor engine at once.
//!
//! Adapted from justjake/fujimod#1147 (8de7878216). The caller owns every
//! cache input: the directory, the size bound and the exact native build
//! identity. The library reads no environment.
//!
//! Saves live under `<directory>/<firmware>/`, one zstd file per key:
//!
//! ```text
//! v2-<key>.handover.zst = zstd( "FMHAND02"
//!                               origin tick: u64, core count: u32, counts: u64 * n
//!                               handover tick: u64, stage instructions: u64
//!                               the portable session checkpoint, rebound to Hypervisor )
//! ```
//!
//! The key hashes everything the EL3 stages can depend on: the resolved run
//! configuration, the bytes of the update, boot ROM, manifest, card image,
//! card files, scene and flash seeds, the card options, the board mode,
//! execution policy and options, quantum, camera settings, and the caller's
//! native build identity. Only Exact runs are cached: an Interactive board's
//! layout also follows process settings the key does not record. A save is used only when it imports into the freshly
//! opened Hypervisor session, whose definition must equal the saved one;
//! anything else runs the EL3 stages again and replaces it.
use super::Startup;
use crate::FirmwareFile;
use crate::media::CardFile;
use fujimod_catalog_resolution::ResolvedConfiguration;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

/// Bumped when the file layout or what a save means changes.
const FORMAT: u32 = 2;
const MAGIC: &[u8; 8] = b"FMHAND02";
const COMPRESSION: i32 = 3;
const SUFFIX: &str = ".handover.zst";

/// The exact native build that runs the EL3 stages and the handed-over board.
/// A rebuilt executable or extension has a different identity and misses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeIdentity {
    /// SHA-256 of the running command-line executable.
    Executable([u8; 32]),
    /// SHA-256 of the loaded Python extension module. The Python interpreter's
    /// own bytes never identify the emulator build.
    PythonExtension([u8; 32]),
}

impl NativeIdentity {
    /// The identity of the command-line executable at `path`, a file the caller names.
    pub fn executable_file(path: &Path) -> Result<Self, String> {
        Ok(Self::Executable(hash_file(path)?))
    }
    /// The identity of the Python extension module at `path`, a file the caller names.
    pub fn python_extension_file(path: &Path) -> Result<Self, String> {
        Ok(Self::PythonExtension(hash_file(path)?))
    }
    fn describe(&self) -> String {
        match self {
            Self::Executable(digest) => format!("executable:{}", hex(digest)),
            Self::PythonExtension(digest) => format!("python-extension:{}", hex(digest)),
        }
    }
}

/// Process settings that emulator libraries still read themselves and that can
/// change an Exact XP5 board before its handover: built into devices or flash
/// (power registers, ADC, lens, erased flash, RAW16 codes), or read while it
/// runs (M-profile and A64 store execution, IBIS settling, focus, still and
/// movie paths, DMP and SMAPH rendering). The cache key holds the caller's
/// statement of each; the library never reads them for the key.
///
/// Several are read once per process and kept for its life, so a statement
/// holds only if the caller sets these settings before the process first uses
/// the emulator and leaves them unchanged afterwards. A save made or reused
/// after one changes may not match the board the stated values describe.
pub const PROCESS_SETTINGS: &[&str] = &[
    "FUJIMOD_A64_ALL_STORES",
    "FUJIMOD_A7_PER_INSTRUCTION",
    "FUJIMOD_DMP_CPU",
    "FUJIMOD_DMP_VERIFY_GPU",
    "FUJIMOD_MPROFILE_INSTRUCTIONS",
    "FUJIMOD_SMAPH_CPU",
    "FUJIMOD_SMAPH_VERIFY_GPU",
    "XT5_ADC",
    "XT5_FLASH_ERASED",
    "XT5_FOCUS_AUX",
    "XT5_FOCUS_BLUR",
    "XT5_FOCUS_GAIN",
    "XT5_FOCUS_PHASE",
    "XT5_IBIS_SETTLE_FRAMES",
    "XT5_LENS",
    "XT5_LENS_READY",
    "XT5_MOVIE_PATH",
    "XT5_POWER_REGISTERS",
    "XT5_STILL_PATH",
    "XT5_STILL_RAW16",
];

/// Caller-owned handover cache options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandoverCache {
    directory: PathBuf,
    max_bytes: u64,
    native: NativeIdentity,
    /// The caller's value of every name in `PROCESS_SETTINGS`; `None` is unset.
    process_settings: Option<std::collections::BTreeMap<String, Option<String>>>,
}

impl HandoverCache {
    /// `directory` holds the saves; `max_bytes` is a per-firmware eviction
    /// budget, least recently used first. The newest save is retained even
    /// when it alone exceeds the budget. `native` names the exact emulator build.
    pub fn new(directory: PathBuf, max_bytes: u64, native: NativeIdentity) -> Result<Self, String> {
        if directory.as_os_str().is_empty() {
            return Err("handover cache directory is empty".into());
        }
        if max_bytes == 0 {
            return Err("handover cache size bound must be positive".into());
        }
        Ok(Self {
            directory,
            max_bytes,
            native,
            process_settings: None,
        })
    }
    pub fn native(&self) -> NativeIdentity {
        self.native
    }
    /// State the value, or absence, of every name in `PROCESS_SETTINGS` in the
    /// process that runs the board. A cache without this statement is unused.
    /// The values must be the ones the process had before it first used the
    /// emulator, unchanged since; see `PROCESS_SETTINGS`.
    pub fn with_process_settings(
        mut self,
        settings: impl IntoIterator<Item = (String, Option<String>)>,
    ) -> Result<Self, String> {
        let mut stated = std::collections::BTreeMap::new();
        for (name, value) in settings {
            if !PROCESS_SETTINGS.contains(&name.as_str()) {
                return Err(format!("{name} is not a handover cache process setting"));
            }
            if stated.insert(name.clone(), value).is_some() {
                return Err(format!("process setting {name} is stated twice"));
            }
        }
        if let Some(missing) = PROCESS_SETTINGS
            .iter()
            .find(|name| !stated.contains_key(**name))
        {
            return Err(format!("process setting {missing} is not stated"));
        }
        self.process_settings = Some(stated);
        Ok(self)
    }
}

/// What a save holds besides the checkpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Boundary {
    /// Guest tick and instruction counts at power-on.
    pub origin: (u64, Vec<u64>),
    /// Guest tick of the handover.
    pub tick: u64,
    /// Instructions the EL3 stages ran.
    pub instructions: u64,
}

/// One save's place in the cache directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    directory: PathBuf,
    file: String,
    max_bytes: u64,
}

impl Entry {
    /// The entry for this start.
    pub fn for_start(
        configuration: &ResolvedConfiguration,
        request: &Startup,
        cache: &HandoverCache,
    ) -> Result<Self, String> {
        // An Interactive XP5 board chooses its windows, Dynarmic A64 and overlap
        // settlement from the FUJIMOD_XP5_* process settings, which this key
        // does not hold. An Exact board's layout reads none of them.
        if request.execution_policy != fujimod_emulator_cpu::ExecutionPolicy::Exact {
            return Err(
                "the handover cache serves Exact runs only: an Interactive board's \
                 layout follows process settings its key does not record"
                    .into(),
            );
        }
        let settings = cache
            .process_settings
            .as_ref()
            .ok_or("the caller has not stated the process settings the handover cache keys")?;
        let mut hash = Sha256::new();
        hash.update(identity(configuration, request, &cache.native)?.as_bytes());
        for (name, value) in settings {
            for part in [Some(name.as_str()), value.as_deref()] {
                match part {
                    Some(text) => {
                        hash.update([1]);
                        hash.update((text.len() as u64).to_le_bytes());
                        hash.update(text.as_bytes());
                    }
                    None => hash.update([0]),
                }
            }
        }
        let key = hex(&hash.finalize())[..24].to_owned();
        Ok(Self::at(
            &cache.directory,
            &configuration.configuration.firmware_id,
            &key,
            cache.max_bytes,
        ))
    }

    fn at(directory: &Path, firmware: &str, key: &str, max_bytes: u64) -> Self {
        Self {
            directory: directory.join(firmware),
            file: format!("v{FORMAT}-{key}{SUFFIX}"),
            max_bytes,
        }
    }

    pub fn path(&self) -> PathBuf {
        self.directory.join(&self.file)
    }

    /// The saved boundary and checkpoint, or `None` when there is no usable save.
    pub fn load(&self) -> Option<(Boundary, Vec<u8>)> {
        clean(&self.directory);
        let path = self.path();
        let stored = fs::read(&path).ok()?;
        let bytes = zstd::decode_all(stored.as_slice()).ok()?;
        let decoded = decode(bytes);
        if decoded.is_some() {
            // The save is the most recently used one from now on.
            if let Ok(file) = fs::File::options().write(true).open(&path) {
                let _ = file.set_modified(SystemTime::now());
            }
        }
        decoded
    }

    /// Write a save. A directory that refuses it leaves the run unaffected.
    pub fn store(&self, boundary: &Boundary, checkpoint: &[u8]) -> Result<u64, String> {
        let compressed = zstd::encode_all(encode(boundary, checkpoint).as_slice(), COMPRESSION)
            .map_err(|error| error.to_string())?;
        fs::create_dir_all(&self.directory)
            .map_err(|error| format!("{}: {error}", self.directory.display()))?;
        let path = self.path();
        let temporary = self
            .directory
            .join(format!("{}.{}.tmp", self.file, std::process::id()));
        let written = fs::File::create(&temporary)
            .and_then(|mut file| file.write_all(&compressed))
            .and_then(|_| fs::rename(&temporary, &path));
        if let Err(error) = written {
            let _ = fs::remove_file(&temporary);
            return Err(format!("{}: {error}", path.display()));
        }
        evict(&self.directory, self.max_bytes, &self.file);
        Ok(compressed.len() as u64)
    }

    /// Delete a save that no longer restores.
    pub fn discard(&self) {
        let _ = fs::remove_file(self.path());
    }
}

fn encode(boundary: &Boundary, checkpoint: &[u8]) -> Vec<u8> {
    let (tick, counts) = &boundary.origin;
    let mut bytes = Vec::with_capacity(checkpoint.len() + 64 + counts.len() * 8);
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&tick.to_le_bytes());
    bytes.extend_from_slice(&(counts.len() as u32).to_le_bytes());
    for count in counts {
        bytes.extend_from_slice(&count.to_le_bytes());
    }
    bytes.extend_from_slice(&boundary.tick.to_le_bytes());
    bytes.extend_from_slice(&boundary.instructions.to_le_bytes());
    bytes.extend_from_slice(checkpoint);
    bytes
}

fn decode(mut bytes: Vec<u8>) -> Option<(Boundary, Vec<u8>)> {
    fn take<'a>(bytes: &'a [u8], at: &mut usize, length: usize) -> Option<&'a [u8]> {
        let slice = bytes.get(*at..at.checked_add(length)?)?;
        *at += length;
        Some(slice)
    }
    fn word(bytes: &[u8], at: &mut usize) -> Option<u64> {
        Some(u64::from_le_bytes(take(bytes, at, 8)?.try_into().ok()?))
    }
    let mut at = 0usize;
    if take(&bytes, &mut at, 8)? != MAGIC {
        return None;
    }
    let origin_tick = word(&bytes, &mut at)?;
    let count = u32::from_le_bytes(take(&bytes, &mut at, 4)?.try_into().ok()?) as usize;
    if count > 64 {
        return None;
    }
    let mut counts = Vec::with_capacity(count);
    for _ in 0..count {
        counts.push(word(&bytes, &mut at)?);
    }
    let tick = word(&bytes, &mut at)?;
    let instructions = word(&bytes, &mut at)?;
    if at == bytes.len() || tick < origin_tick {
        return None;
    }
    let boundary = Boundary {
        origin: (origin_tick, counts),
        tick,
        instructions,
    };
    bytes.drain(..at);
    Some((boundary, bytes))
}

/// Delete leftover temporary files and saves of other formats.
fn clean(directory: &Path) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let keep = format!("v{FORMAT}-");
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let stale_temporary = name.ends_with(".tmp")
            && entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|modified| modified.elapsed().ok())
                .is_some_and(|age| age.as_secs() > 3600);
        if stale_temporary || (name.ends_with(SUFFIX) && !name.starts_with(&keep)) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Delete the least recently used saves, never `keep`, until within `limit`.
fn evict(directory: &Path, limit: u64, keep: &str) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let mut saves = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_owned();
            if !name.ends_with(SUFFIX) {
                return None;
            }
            let metadata = entry.metadata().ok()?;
            let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            Some((modified, metadata.len(), name, entry.path()))
        })
        .collect::<Vec<_>>();
    let mut total: u64 = saves.iter().map(|save| save.1).sum();
    saves.sort();
    for (_, size, name, path) in saves {
        if total <= limit {
            break;
        }
        if name != keep && fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(size);
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn hash_file(path: &Path) -> Result<[u8; 32], String> {
    let mut file = fs::File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
    }
    Ok(hash.finalize().into())
}

/// The key of a start's handover: every input its EL3 stages can depend on.
pub(crate) fn identity(
    configuration: &ResolvedConfiguration,
    request: &Startup,
    native: &NativeIdentity,
) -> Result<String, String> {
    let mut hash = Sha256::new();
    let mut part = |bytes: &[u8]| {
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    };
    part(b"fujimod XP5 engine handover");
    part(&FORMAT.to_le_bytes());
    part(native.describe().as_bytes());
    part(&serde_json::to_vec(configuration).map_err(|error| error.to_string())?);
    let file = |file: &FirmwareFile| -> Result<[u8; 32], String> {
        match file {
            FirmwareFile::Path(path) => hash_file(path),
            FirmwareFile::Bytes(bytes) => Ok(Sha256::digest(bytes).into()),
            FirmwareFile::Measured(measured) => Ok(Sha256::digest(measured.bytes()).into()),
        }
    };
    part(b"update");
    part(&file(&request.update)?);
    match &request.boot_rom {
        Some(rom) => {
            part(b"boot-rom");
            part(&file(rom)?);
        }
        None => part(b"catalog-boot-rom"),
    }
    match &request.manifest {
        Some(path) => {
            part(b"manifest");
            part(&hash_file(path)?);
        }
        None => part(b"catalog-manifest"),
    }
    for (slot, card) in &request.cards {
        part(b"card");
        part(&[*slot, card.present as u8, card.write_protected as u8]);
        if let Some(image) = &card.image {
            part(b"card-image");
            part(&hash_file(image)?);
        }
        for (name, source) in &card.files {
            part(b"card-file");
            part(name.as_bytes());
            match source {
                CardFile::Path(path) => part(&hash_file(path)?),
                CardFile::Bytes(bytes) => part(&Sha256::digest(bytes)),
            }
        }
    }
    if let Some(scene) = &request.scene {
        part(b"scene");
        part(&hash_file(scene)?);
    }
    part(format!("{:?}", request.mode).as_bytes());
    part(request.execution_policy.name().as_bytes());
    part(&serde_json::to_vec(&request.execution_options).map_err(|error| error.to_string())?);
    part(format!("{:?}", request.quantum).as_bytes());
    for (name, value) in &request.camera_settings {
        part(b"camera-setting");
        part(name.as_bytes());
        part(value.as_bytes());
    }
    for (offset, path) in &request.flash_seeds {
        part(b"flash-seed");
        part(&offset.to_le_bytes());
        part(&hash_file(path)?);
    }
    Ok(hex(&hash.finalize())[..24].to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_catalog_configuration::RunEngine;

    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "fujimod-handover-cache-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn sd_start(directory: &Path, card: &[u8]) -> (ResolvedConfiguration, Startup) {
        let mut configuration = ResolvedConfiguration::with_overlays(
            "x100vi-131",
            &["x100vi-131-sd-card-start".into()],
        )
        .unwrap();
        configuration
            .override_engine(RunEngine::Hypervisor)
            .unwrap();
        let update = directory.join("FWUP0031.DAT");
        fs::write(&update, b"update bytes").unwrap();
        let card_file = directory.join("stage.bin");
        fs::write(&card_file, card).unwrap();
        let request = Startup {
            update: FirmwareFile::Path(update),
            manifest: None,
            boot_rom: None,
            cards: [(
                1,
                crate::media::CardInsert {
                    files: vec![("stage.bin".into(), CardFile::Path(card_file))],
                    ..Default::default()
                },
            )]
            .into(),
            scene: None,
            output: Some(directory.join("run-a")),
            mode: fujimod_emulator::board::bus::Mode::Strict,
            execution_policy: fujimod_emulator_cpu::ExecutionPolicy::Exact,
            execution_options: Default::default(),
            quantum: Some(1000),
            camera_settings: Default::default(),
            flash_seeds: Vec::new(),
            handover: None,
        };
        (configuration, request)
    }

    const BUILD_A: NativeIdentity = NativeIdentity::Executable([0xa; 32]);

    #[test]
    fn the_key_follows_every_input_of_the_el3_stages_and_the_exact_native_build() {
        let directory = scratch("key");
        let (configuration, request) = sd_start(&directory, b"stage one");
        let key = |configuration: &ResolvedConfiguration, request: &Startup, native| {
            identity(configuration, request, &native).unwrap()
        };
        let base = key(&configuration, &request, BUILD_A);
        // Rebuilt from the same catalog: the same key.
        let (again, _) = sd_start(&directory, b"stage one");
        assert_eq!(base, key(&again, &request, BUILD_A));
        // The run directory does not matter.
        let mut moved = request.clone();
        moved.output = Some(directory.join("run-b"));
        assert_eq!(base, key(&configuration, &moved, BUILD_A));
        // Another executable, or the same digest from another kind of build, misses.
        assert_ne!(
            base,
            key(
                &configuration,
                &request,
                NativeIdentity::Executable([0xb; 32])
            )
        );
        assert_ne!(
            base,
            key(
                &configuration,
                &request,
                NativeIdentity::PythonExtension([0xa; 32])
            )
        );
        // Every input the EL3 stages read changes the key.
        fs::write(directory.join("stage.bin"), b"stage two").unwrap();
        assert_ne!(base, key(&configuration, &request, BUILD_A));
        fs::write(directory.join("stage.bin"), b"stage one").unwrap();
        assert_eq!(base, key(&configuration, &request, BUILD_A));
        fs::write(directory.join("FWUP0031.DAT"), b"other update").unwrap();
        assert_ne!(base, key(&configuration, &request, BUILD_A));
        fs::write(directory.join("FWUP0031.DAT"), b"update bytes").unwrap();
        let mut rom = request.clone();
        rom.boot_rom = Some(FirmwareFile::Bytes(b"mask rom".to_vec()));
        assert_ne!(base, key(&configuration, &rom, BUILD_A));
        let mut policy = request.clone();
        policy.execution_policy = fujimod_emulator_cpu::ExecutionPolicy::Interactive;
        assert_ne!(base, key(&configuration, &policy, BUILD_A));
        let mut polling = request.clone();
        polling.execution_options.poll_loops = !polling.execution_options.poll_loops;
        assert_ne!(base, key(&configuration, &polling, BUILD_A));
        let mut protected = request.clone();
        protected.cards.get_mut(&1).unwrap().write_protected = true;
        assert_ne!(base, key(&configuration, &protected, BUILD_A));
        let mut quantum = request.clone();
        quantum.quantum = Some(64);
        assert_ne!(base, key(&configuration, &quantum, BUILD_A));
        let stock = ResolvedConfiguration::bundled("x100vi-131").unwrap();
        assert_ne!(base, key(&stock, &request, BUILD_A));
        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn a_native_identity_hashes_the_file_the_caller_names_and_keeps_its_kind() {
        let directory = scratch("native");
        let build = directory.join("build.bin");
        fs::write(&build, b"one build").unwrap();
        let digest: [u8; 32] = Sha256::digest(b"one build").into();
        assert_eq!(
            NativeIdentity::executable_file(&build).unwrap(),
            NativeIdentity::Executable(digest)
        );
        assert_eq!(
            NativeIdentity::python_extension_file(&build).unwrap(),
            NativeIdentity::PythonExtension(digest)
        );
        assert!(NativeIdentity::executable_file(&directory.join("missing")).is_err());
        fs::remove_dir_all(&directory).unwrap();
    }

    /// Process settings a library still reads (crates/crate-graph/environment.json)
    /// that cannot change an Exact XP5 board up to its handover, with the reason.
    const EXCLUDED: &[(&str, &str)] = &[
        (
            "FUJIMOD_XP5_DYNARMIC_A64",
            "Exact layout; boot::handover_layout_tests",
        ),
        (
            "FUJIMOD_XP5_PARALLEL_WINDOWS",
            "Exact layout; boot::handover_layout_tests",
        ),
        (
            "FUJIMOD_XP5_OVERLAP_SETTLEMENT",
            "read only with parallel windows",
        ),
        (
            "FUJIMOD_HVF_TIME_SCALE",
            "Interactive Hypervisor pacing; cache is Exact",
        ),
        (
            "FUJIMOD_HANDOFF_SPIN_US",
            "host spin before blocking; no guest effect",
        ),
        ("FUJIMOD_EXECUTION_COUNTERS", "counters and reports"),
        ("FUJIMOD_ACCESS_HISTOGRAM", "access histogram report"),
        ("FUJIMOD_LOOP_MODEL_FAILURES", "loop-model failure report"),
        ("FUJIMOD_BLOCK_PHASES", "callback timing statistics"),
        ("FUJIMOD_DEVICE_COSTS", "device access cost measurement"),
        ("FUJIMOD_VERIFY_SETTLED", "settlement self-check period"),
        ("FUJIMOD_WATCH_HASH", "watch report"),
        (
            "XT5_WATCH_ALL",
            "watch hooks; removal differs only with parallel windows",
        ),
        ("XT5_WATCH_AFTER_MS", "watch report start"),
        ("XT5_CODEC_TRACE", "codec trace"),
        ("XT5_RIFP_TRACE", "RIFP trace file"),
        ("XT5_RIFP_CAPTURE", "RIFP capture directory"),
        ("XT5_FFMPEG", "host live-output encoder path"),
        ("FUJIMOD_DMP_CAPTURE_DIR", "DMP capture directory"),
        ("FUJIMOD_DMP_DRAW_TIMING", "DMP draw timing report"),
        ("FUJIMOD_DMP_SHADER_CACHE_STATS", "shader cache report"),
        ("FUJIMOD_VECTOR_GPU_RECORD", "EXR II vector GPU recording"),
        ("FUJIMOD_EXR2_CPU_GPU", "EXR II only"),
        ("FUJIMOD_XP4_DUMP", "XP4 application startup only"),
        ("FUJIMOD_XP4_FRAMES", "XP4 application startup only"),
        ("FUJIMOD_XP4_INSTRUCTIONS", "XP4 application startup only"),
        ("FUJIMOD_XP4_PLAN", "XP4 application startup only"),
        ("FUJIMOD_XP4_STATE", "XP4 application startup only"),
        ("FUJIMOD_XP4_BOARD_DUMP", "XP4 board only"),
        ("FUJIMOD_XP4_CATALOG_DIR", "XP4 board only"),
        ("FUJIMOD_XP4_CATALOG_DUMP", "XP4 board only"),
        ("FUJIMOD_EMULATOR_GUI", "desktop window launch"),
        (
            "FUJIMOD_BOOT_CACHE_MAX",
            "camera boot cache bound, not the startup path",
        ),
        (
            "FUJIMOD_FIRMWARE_LIBRARY",
            "camera firmware location, not the startup path",
        ),
        (
            "FUJIMOD_STATE_DIR",
            "camera state location, not the startup path",
        ),
    ];
    /// Files whose reads are tests, or serve USB, mounts and networking only.
    const OUTSIDE: &[&str] = &[
        "crates/camera-mount/",
        "crates/usb/",
        "crates/usb-proxy/",
        "crates/webrtc/",
        "tests.rs",
        "_tests.rs",
        "crates/emulator-boot/src/xp5/profile.rs",
        "crates/emulator-xp5-imaging/src/imaging_still.rs:XT5_TEST_RAF",
        "crates/emulator-image-codecs/src/h264.rs",
        "crates/emulator-image-processing/src/scene/raf.rs",
        "crates/emulator-cpu-unicorn/src/worker.rs",
    ];
    /// The names behind each file's `<computed>` reads, by count.
    const COMPUTED: &[(&str, usize, &[&str])] = &[
        (
            "crates/emulator-imaging/src/focus.rs",
            1,
            &["XT5_FOCUS_BLUR", "XT5_FOCUS_PHASE"],
        ),
        (
            "crates/emulator-sensor-input/src/statistics.rs",
            1,
            &["XT5_FOCUS_GAIN", "XT5_FOCUS_AUX"],
        ),
        (
            "crates/emulator-xp5-io/src/x_mount.rs",
            2,
            &["XT5_LENS", "XT5_LENS_READY"],
        ),
        (
            "crates/emulator-ip-dmp/src/gles/mod.rs",
            1,
            &["FUJIMOD_DMP_CPU", "FUJIMOD_DMP_VERIFY_GPU"],
        ),
        (
            "crates/emulator-camera/src/cache.rs",
            2,
            &["FUJIMOD_BOOT_CACHE_MAX"],
        ),
        (
            "crates/emulator-camera/src/library.rs",
            1,
            &["FUJIMOD_FIRMWARE_LIBRARY"],
        ),
        (
            "crates/emulator-camera/src/state.rs",
            1,
            &["FUJIMOD_STATE_DIR"],
        ),
    ];

    #[test]
    fn every_library_process_setting_is_keyed_or_excluded_with_a_reason() {
        let listed: serde_json::Value = serde_json::from_slice(
            &fs::read(
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../crate-graph/environment.json"),
            )
            .unwrap(),
        )
        .unwrap();
        let classify = |name: &str| {
            PROCESS_SETTINGS.contains(&name)
                || EXCLUDED.iter().any(|(excluded, _)| *excluded == name)
        };
        for (file, reads) in listed["remaining"].as_object().unwrap() {
            for (name, count) in reads.as_object().unwrap() {
                let outside = OUTSIDE.iter().any(|entry| match entry.split_once(':') {
                    Some((path, prefix)) => file == path && name.starts_with(prefix),
                    None => file.starts_with(entry) || file.ends_with(entry),
                });
                if outside {
                    continue;
                }
                if name == "<computed>" {
                    let (_, expected, names) = COMPUTED
                        .iter()
                        .find(|(path, _, _)| path == file)
                        .unwrap_or_else(|| panic!("{file}: unresolved computed reads"));
                    assert_eq!(count.as_u64(), Some(*expected as u64), "{file}");
                    for name in *names {
                        assert!(
                            classify(name),
                            "{file}: {name} is neither keyed nor excluded"
                        );
                    }
                } else {
                    assert!(
                        classify(name),
                        "{file}: {name} is neither keyed nor excluded"
                    );
                }
            }
        }
        for name in PROCESS_SETTINGS {
            assert!(
                !EXCLUDED.iter().any(|(excluded, _)| excluded == name),
                "{name}"
            );
        }
    }

    fn stated(changed: Option<(&str, &str)>) -> Vec<(String, Option<String>)> {
        PROCESS_SETTINGS
            .iter()
            .map(|name| {
                let value = changed
                    .filter(|(changed, _)| changed == name)
                    .map(|(_, value)| value.to_owned());
                (name.to_string(), value)
            })
            .collect()
    }

    #[test]
    fn a_cache_needs_every_behavioral_process_setting_stated_and_keys_their_values() {
        let directory = scratch("settings");
        let (configuration, request) = sd_start(&directory, b"stage one");
        let bare = HandoverCache::new(directory.clone(), 1 << 20, BUILD_A).unwrap();
        let error = Entry::for_start(&configuration, &request, &bare)
            .err()
            .unwrap();
        assert!(error.contains("process settings"), "{error}");
        // The statement names every setting once, and nothing else.
        let mut missing = stated(None);
        missing.pop();
        assert!(bare.clone().with_process_settings(missing).is_err());
        let mut unknown = stated(None);
        unknown.push(("XT5_NOT_A_SETTING".into(), None));
        assert!(bare.clone().with_process_settings(unknown).is_err());
        let mut twice = stated(None);
        twice.push(twice[0].clone());
        assert!(bare.clone().with_process_settings(twice).is_err());
        let path = |settings| {
            let cache = bare.clone().with_process_settings(settings).unwrap();
            Entry::for_start(&configuration, &request, &cache)
                .unwrap()
                .path()
        };
        let base = path(stated(None));
        assert_eq!(base, path(stated(None)));
        for name in PROCESS_SETTINGS {
            assert_ne!(base, path(stated(Some((name, "1")))), "{name}");
            // Set to the empty string differs from unset.
            assert_ne!(base, path(stated(Some((name, "")))), "{name}");
        }
        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn cache_options_are_explicit_and_validated() {
        let directory = scratch("options");
        assert!(HandoverCache::new(PathBuf::new(), 1, BUILD_A).is_err());
        assert!(HandoverCache::new(directory.clone(), 0, BUILD_A).is_err());
        let cache = HandoverCache::new(directory.clone(), 1 << 20, BUILD_A)
            .unwrap()
            .with_process_settings(stated(None))
            .unwrap();
        let (configuration, request) = sd_start(&directory, b"stage one");
        let entry = Entry::for_start(&configuration, &request, &cache).unwrap();
        assert!(entry.path().starts_with(directory.join("x100vi-131")));
        // Another build of the same inputs uses another save.
        let rebuilt = HandoverCache::new(
            directory.clone(),
            1 << 20,
            NativeIdentity::Executable([1; 32]),
        )
        .unwrap()
        .with_process_settings(stated(None))
        .unwrap();
        assert_ne!(
            Entry::for_start(&configuration, &request, &rebuilt)
                .unwrap()
                .path(),
            entry.path()
        );
        // An Interactive board's layout follows process settings the key does
        // not hold, so its start has no cache entry.
        let mut interactive = request.clone();
        interactive.execution_policy = fujimod_emulator_cpu::ExecutionPolicy::Interactive;
        let error = Entry::for_start(&configuration, &interactive, &cache)
            .err()
            .unwrap();
        assert!(error.contains("Exact"), "{error}");
        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn a_save_is_found_by_its_key_only_and_a_damaged_one_misses() {
        let state = scratch("store");
        let boundary = Boundary {
            origin: (7, vec![0, 1, 2, 3, 4]),
            tick: 261_000_000,
            instructions: 283_278_467,
        };
        let checkpoint = (0..100_000u32)
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        let entry = Entry::at(&state, "x100vi-131", "aaaa", 4 << 30);
        assert_eq!(entry.load(), None, "an empty cache misses");
        entry.store(&boundary, &checkpoint).unwrap();
        assert_eq!(entry.load(), Some((boundary.clone(), checkpoint.clone())));
        assert_eq!(
            Entry::at(&state, "x100vi-131", "bbbb", 4 << 30).load(),
            None
        );
        assert_eq!(Entry::at(&state, "xh2-530", "aaaa", 4 << 30).load(), None);
        // A truncated, foreign or inconsistent file is a miss, not an error.
        fs::write(entry.path(), b"not zstd").unwrap();
        assert_eq!(entry.load(), None);
        fs::write(
            entry.path(),
            zstd::encode_all(&b"FMHAND02\x01"[..], 1).unwrap(),
        )
        .unwrap();
        assert_eq!(entry.load(), None);
        let backwards = Boundary {
            origin: (500, vec![0]),
            tick: 499,
            instructions: 1,
        };
        fs::write(
            entry.path(),
            zstd::encode_all(encode(&backwards, b"x").as_slice(), 1).unwrap(),
        )
        .unwrap();
        assert_eq!(entry.load(), None, "a handover before power-on is refused");
        entry.discard();
        assert!(!entry.path().exists());
        fs::remove_dir_all(&state).unwrap();
    }

    #[test]
    fn eviction_keeps_the_newest_save_and_drops_other_formats() {
        let directory = scratch("evict");
        let save = |name: &str, ago: u64| {
            let path = directory.join(format!("v{FORMAT}-{name}{SUFFIX}"));
            fs::write(&path, vec![0u8; 100]).unwrap();
            fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(SystemTime::now() - std::time::Duration::from_secs(ago))
                .unwrap();
            path
        };
        let old = save("old", 30);
        let new = save("new", 10);
        let other_format = directory.join(format!("v1-x{SUFFIX}"));
        fs::write(&other_format, b"x").unwrap();
        clean(&directory);
        assert!(!other_format.exists());
        evict(&directory, 150, &format!("v{FORMAT}-new{SUFFIX}"));
        assert!(!old.exists());
        assert!(new.exists());
        evict(&directory, 1, &format!("v{FORMAT}-new{SUFFIX}"));
        assert!(new.exists(), "the save just written is never evicted");
        fs::remove_dir_all(&directory).unwrap();
    }
}
