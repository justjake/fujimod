//! The boot cache: an open saves its compressed checkpoint and a later open
//! with the same inputs restores it instead of booting.
//!
//! Set `FUJIMOD_FIRMWARE_LIBRARY` to a firmware library. Without it a
//! test returns without opening a camera. The SD card is the published release
//! card, downloaded once into the state directory.
use crate::support;
use support::{FIRMWARE, library, request, rom_library, state};

use fujimod_camera::{BootCache, Library, Preset, Request, Stage, StateDir, open};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};
use support::CardSource;

/// The saved boots of one slot, sorted.
fn saved(directory: &Path, slot: &str) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = fs::read_dir(directory)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.contains(&format!("-{slot}-")))
                })
                .collect()
        })
        .unwrap_or_default();
    entries.sort();
    entries
}

fn stamp(path: &Path) -> (u64, SystemTime) {
    let metadata = fs::metadata(path).unwrap();
    (metadata.len(), metadata.modified().unwrap())
}

fn open_rec(library: &Library, state: &StateDir, request: Request) -> bool {
    let opened = open(library, state, request).expect("open the X70 at REC");
    assert_eq!(opened.stage, Stage::Rec);
    let report = fujimod_emulator_boot::status(opened.session()).unwrap();
    assert_eq!(report.status, "rec");
    opened.cached
}

#[test]
fn the_x70_sd_card_boot_is_saved_and_restored() {
    let Some(library) = rom_library(FIRMWARE) else {
        return;
    };
    let state = state();
    let directory = state.boot_cache().join(FIRMWARE);
    let _ = fs::remove_dir_all(&directory);
    let boot = || request(FIRMWARE, Preset::SdCard, None, BootCache::Reuse, true);

    let started = Instant::now();
    let first_cached = open_rec(&library, &state, boot());
    let booted = started.elapsed();
    assert!(!first_cached, "the first open boots");
    let entries = saved(&directory, "held-sd-interactive");
    assert_eq!(entries.len(), 1, "one saved boot: {entries:?}");
    let saved_boot = entries[0].clone();

    let started = Instant::now();
    let second_cached = open_rec(&library, &state, boot());
    let restored = started.elapsed();
    assert!(second_cached, "the second open restores the saved boot");
    // A restore marks the save as the most recently used one.
    let before = stamp(&saved_boot);

    let started = Instant::now();
    let third_cached = open_rec(
        &library,
        &state,
        request(FIRMWARE, Preset::SdCard, None, BootCache::Bypass, true),
    );
    let bypassed = started.elapsed();
    assert!(!third_cached, "a bypass boots");
    assert_eq!(
        saved(&directory, "held-sd-interactive"),
        entries,
        "a bypass saves nothing"
    );
    assert_eq!(stamp(&saved_boot), before, "a bypass leaves the save alone");

    eprintln!("X70 boot cache: boot {booted:?}, restore {restored:?}, bypass {bypassed:?}");
    assert!(
        restored < booted,
        "a restore is faster than a boot: {restored:?} vs {booted:?}"
    );
    assert!(booted < Duration::from_secs(60));
}

#[test]
fn a_changed_card_saves_its_own_x70_boot() {
    let Some(library) = library() else {
        eprintln!("skipped: set FUJIMOD_FIRMWARE_LIBRARY");
        return;
    };
    let state = state();
    let directory = state.boot_cache().join(FIRMWARE);
    let slot = "stock-interactive";
    for entry in saved(&directory, slot) {
        fs::remove_file(entry).unwrap();
    }
    let one = vec![("CACHE.TXT".to_owned(), b"one".to_vec())];
    let two = vec![("CACHE.TXT".to_owned(), b"two".to_vec())];

    let first_cached = open_rec(
        &library,
        &state,
        request(
            FIRMWARE,
            Preset::Stock,
            Some(CardSource::Files(one.clone())),
            BootCache::Reuse,
            true,
        ),
    );
    assert!(!first_cached);
    assert_eq!(saved(&directory, slot).len(), 1);

    let reused = open_rec(
        &library,
        &state,
        request(
            FIRMWARE,
            Preset::Stock,
            Some(CardSource::Files(one)),
            BootCache::Reuse,
            true,
        ),
    );
    assert!(reused, "the same card restores");

    let changed_cached = open_rec(
        &library,
        &state,
        request(
            FIRMWARE,
            Preset::Stock,
            Some(CardSource::Files(two.clone())),
            BootCache::Reuse,
            true,
        ),
    );
    assert!(!changed_cached, "a changed card boots");
    assert_eq!(
        saved(&directory, slot).len(),
        1,
        "the slot keeps one key: {:?}",
        saved(&directory, slot)
    );

    let reused = open_rec(
        &library,
        &state,
        request(
            FIRMWARE,
            Preset::Stock,
            Some(CardSource::Files(two)),
            BootCache::Reuse,
            true,
        ),
    );
    assert!(reused, "the changed card's boot was saved");
}
