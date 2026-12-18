use super::*;

const ENABLED: u32 = 0b101;

#[test]
fn region_attributes_select_the_l1_policy() {
    let region = |attributes| {
        [Region {
            base: 0,
            size: (29 << 1) | 1,
            attributes,
        }]
    };
    for (access, expected) in [
        (0x30b, Policy::WriteBackAllocate), // TEX 001, C B: write-back write-allocate
        (0x303, Policy::WriteBack),         // TEX 000, C B: write-back
        (0x302, Policy::WriteThrough),      // TEX 000, C
        (0x308, Policy::NonCacheable),      // TEX 001: Normal non-cacheable
        (0x301, Policy::NonCacheable),      // Device
        (0x30f, Policy::NonCacheable),      // Shareable write-back
        (0x321, Policy::WriteBackAllocate), // TEX 1BB, inner write-back write-allocate
    ] {
        assert_eq!(
            policy(ENABLED, &region(access), 0x1234),
            expected,
            "{access:#x}"
        );
    }
    assert_eq!(policy(0b001, &region(0x30b), 0x1234), Policy::NonCacheable);
    assert_eq!(policy(0b100, &region(0x30b), 0x1234), Policy::NonCacheable);
    assert_eq!(
        policy(ENABLED, &region(0x30b), 0x4000_0000),
        Policy::NonCacheable
    );
}

#[test]
fn higher_regions_and_disabled_subregions_split_mapped_spans() {
    // Region 0: 1 GiB write-back. Region 1: 0x1000..0x1800 non-cacheable,
    // a 4 KiB region whose upper four subregions are disabled.
    let regions = [
        Region {
            base: 0,
            size: (29 << 1) | 1,
            attributes: 0x30b,
        },
        Region {
            base: 0x1000,
            size: 0xf000 | (11 << 1) | 1,
            attributes: 0x308,
        },
    ];
    let spans = spans(ENABLED, &regions, &[(0, 0x4000, 0x8000_0000)]);
    let summary: Vec<_> = spans
        .iter()
        .map(|s| (s.begin, s.end, s.physical, s.policy))
        .collect();
    assert_eq!(
        summary,
        [
            (0, 0x1000, 0x8000_0000, Policy::WriteBackAllocate),
            (0x1000, 0x1800, 0x8000_1000, Policy::NonCacheable),
            (0x1800, 0x4000, 0x8000_1800, Policy::WriteBackAllocate),
        ]
    );
}

/// The Cortex-R4 L1D of the EXR II: 16 KiB, 4 ways of 128 sets of 32 bytes.
const GEOMETRY: Geometry = Geometry {
    line_bytes: 32,
    sets: 128,
    ways: 4,
};
const TIMING: Timing = Timing {
    fill_cycles: 50,
    write_back_cycles: 20,
};
const CACHE_BYTES: u64 = 16 << 10;

fn timed(checked: Vec<(u64, u64)>) -> Cache {
    let lines = std::sync::Arc::new(Lines::new(GEOMETRY).unwrap());
    Cache::new(0, lines, checked, Some(TIMING)).unwrap()
}

/// Word accesses over `begin..end` in address order.
fn walk(cache: &mut Cache, write: bool, begin: u64, end: u64) {
    for address in (begin..end).step_by(4) {
        let hazard = cache
            .access(write, Policy::WriteBackAllocate, address, 4, || Ok(0))
            .unwrap();
        assert_eq!(hazard, None);
    }
}

fn counts(cache: &Cache) -> (u64, u64, u64) {
    let profile = cache.profile();
    (profile.accesses, profile.fills, profile.write_backs)
}

#[test]
fn a_buffer_the_size_of_the_cache_fills_once() {
    let mut cache = timed(Vec::new());
    walk(&mut cache, false, 0, CACHE_BYTES);
    assert_eq!(counts(&cache), (4096, 512, 0));
    walk(&mut cache, false, 0, CACHE_BYTES);
    assert_eq!(counts(&cache), (8192, 512, 0));
    assert_eq!(cache.pending(), 512 * 50);
}

#[test]
fn a_buffer_twice_the_cache_misses_every_line_every_pass() {
    // Round-robin replacement evicts each line before the walk returns to it.
    let mut cache = timed(Vec::new());
    for _ in 0..3 {
        walk(&mut cache, false, 0, 2 * CACHE_BYTES);
    }
    assert_eq!(counts(&cache), (3 * 8192, 3 * 1024, 0));
}

#[test]
fn five_lines_of_one_set_thrash_four_ways() {
    let mut cache = timed(Vec::new());
    let set_stride = 128 * 32;
    for _ in 0..10 {
        for way in 0..5 {
            cache
                .access(
                    false,
                    Policy::WriteBackAllocate,
                    way * set_stride,
                    4,
                    || Ok(0),
                )
                .unwrap();
        }
    }
    assert_eq!(counts(&cache).1, 50);
    // Four lines of one set stay resident.
    let mut cache = timed(Vec::new());
    for _ in 0..10 {
        for way in 0..4 {
            cache
                .access(
                    false,
                    Policy::WriteBackAllocate,
                    way * set_stride,
                    4,
                    || Ok(0),
                )
                .unwrap();
        }
    }
    assert_eq!(counts(&cache).1, 4);
}

#[test]
fn dirty_victims_are_written_back() {
    // An in-place pass over twice the cache: every line is filled, made dirty
    // and later evicted by the second half, then by the next pass.
    let mut cache = timed(Vec::new());
    walk(&mut cache, true, 0, 2 * CACHE_BYTES);
    assert_eq!(counts(&cache), (8192, 1024, 512));
    walk(&mut cache, false, 0, 2 * CACHE_BYTES);
    assert_eq!(counts(&cache), (16384, 2048, 1024));
    assert_eq!(cache.pending(), 2048 * 50 + 1024 * 20);
    let profile = cache.profile();
    assert_eq!(profile.stall_entries, cache.pending());
    assert_eq!(profile.granule_bytes, 1024);
    assert_eq!(profile.granules.len(), 32);
    assert_eq!(
        profile.granules[0],
        fujimod_emulator_cpu::DataCacheGranule {
            address: 0,
            fills: 64,
            write_backs: 32,
        }
    );
}

#[test]
fn uncached_and_non_allocating_stores_cost_nothing() {
    let mut cache = timed(Vec::new());
    for policy in [
        Policy::NonCacheable,
        Policy::WriteBack,
        Policy::WriteThrough,
    ] {
        cache.access(true, policy, 0x100, 4, || Ok(0)).unwrap();
    }
    assert_eq!(counts(&cache), (2, 0, 0));
    assert_eq!(cache.pending(), 0);
    // A load through write-through memory allocates.
    cache
        .access(false, Policy::WriteThrough, 0x100, 4, || Ok(0))
        .unwrap();
    assert_eq!(counts(&cache), (3, 1, 0));
}

#[test]
fn a_clean_writes_back_and_an_invalidate_discards() {
    let mut cache = timed(Vec::new());
    walk(&mut cache, true, 0, 64);
    cache.maintain_line(0, true, false);
    cache.maintain_line(0, true, false);
    cache.maintain_line(32, false, true);
    assert_eq!(counts(&cache), (16, 2, 1));
    walk(&mut cache, true, 0, 32);
    cache.maintain_line(0, true, true);
    assert_eq!(counts(&cache), (24, 2, 2));
    walk(&mut cache, true, 0, 32);
    cache.invalidate_all();
    assert_eq!(counts(&cache), (32, 3, 2));
}

#[test]
fn execution_takes_owed_entries_up_to_its_limit() {
    let mut cache = timed(Vec::new());
    walk(&mut cache, false, 0, 96);
    assert_eq!(cache.pending(), 150);
    assert_eq!(cache.take_pending(100), 100);
    assert_eq!(cache.take_pending(100), 50);
    assert_eq!(cache.take_pending(100), 0);
    // The profile keeps what was owed; a reset starts it again.
    assert_eq!(cache.profile().stall_entries, 150);
    cache.reset_profile();
    assert_eq!(
        cache.profile(),
        fujimod_emulator_cpu::DataCacheProfile {
            granule_bytes: 1024,
            ..Default::default()
        }
    );
}

#[test]
fn timing_still_refuses_hazards_in_checked_lines_only() {
    let lines = std::sync::Arc::new(Lines::new(GEOMETRY).unwrap());
    let mut core0 = Cache::new(0, lines.clone(), vec![(0, 0x1000)], Some(TIMING)).unwrap();
    let mut core1 = Cache::new(1, lines, vec![(0, 0x1000)], Some(TIMING)).unwrap();
    for (address, refused) in [(0x800, true), (0x2000, false)] {
        core1
            .access(true, Policy::WriteBackAllocate, address, 4, || Ok(0x10))
            .unwrap();
        let hazard = core0
            .access(false, Policy::WriteBackAllocate, address, 4, || Ok(0))
            .unwrap();
        assert_eq!(hazard.is_some(), refused, "{address:#x}");
    }
}

#[test]
fn snapshots_keep_dirty_ways_and_owed_entries() {
    let mut cache = timed(Vec::new());
    walk(&mut cache, true, 0, 32);
    let saved = cache.save();
    let mut restored = timed(Vec::new());
    restored.restore(&saved).unwrap();
    assert_eq!(restored.pending(), 50);
    // The restored dirty line is written back when the set's ways refill.
    for way in 1..=4 {
        restored
            .access(false, Policy::WriteBackAllocate, way * 128 * 32, 4, || {
                Ok(0)
            })
            .unwrap();
    }
    assert_eq!(counts(&restored), (4, 4, 1));
}
