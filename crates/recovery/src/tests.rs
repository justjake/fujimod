use super::*;
use image::{Bss, Compression, Edit, HeaderWord, Packaging, Part, Region, Source};
fn source(bytes: &[u8]) -> Source {
    Source {
        dat_offset: 0,
        size: bytes.len(),
        compression: Compression::Raw,
        decoded_size: bytes.len(),
        sha256: fujimod_firmware::sha256(bytes),
        initialized_prefix: None,
    }
}
fn plan(bytes: &[u8]) -> Plan {
    Plan {
        size: 16,
        entry: 0,
        regions: vec![Region {
            name: "loader".into(),
            address: 0,
            source: source(bytes),
        }],
        bss: vec![],
        edits: vec![],
    }
}
#[test]
fn placement_and_word_edits_are_checked_before_packaging() {
    let bytes = 7u32.to_le_bytes();
    let mut p = plan(&bytes);
    p.edits.push(Edit {
        address: 0,
        old: 7,
        new: 8,
        what: "mode".into(),
    });
    p.bss.push(Bss {
        name: "zero".into(),
        address: 4,
        size: 12,
    });
    let ram = image::transform(&bytes, &p).unwrap();
    assert_eq!(&ram[..4], &8u32.to_le_bytes());
    assert_eq!(&ram[4..], &[0; 12]);
    let packaging = Packaging {
        header_parts: vec![Part {
            dat_offset: 0,
            size: 4,
        }],
        header_sha256: fujimod_firmware::sha256(&bytes),
        header_words: vec![HeaderWord {
            offset: 0,
            value: 7,
        }],
        edits: vec![],
        header_filename: "ffsys.bin".into(),
        image_filename: "ffboot.bin".into(),
        entry: 0,
        load_address: 0,
    };
    let files = packaging.package(&bytes, &p, ram).unwrap();
    assert_eq!(files[0].bytes, bytes);
    assert_eq!(files[1].bytes.len(), 16);
    p.edits[0].old = 9;
    assert!(image::transform(&bytes, &p).is_err());
}
#[test]
fn rejects_overlaps_invalid_bss_duplicate_edits_and_source_mutation() {
    let bytes = 7u32.to_le_bytes();
    let p = plan(&bytes);
    let mut bad = p.clone();
    bad.regions.push(bad.regions[0].clone());
    assert!(image::transform(&bytes, &bad).is_err());
    bad = p.clone();
    bad.bss.push(Bss {
        name: "overlap".into(),
        address: 2,
        size: 1,
    });
    assert!(image::transform(&bytes, &bad).is_err());
    bad = p.clone();
    bad.edits = vec![
        Edit {
            address: 0,
            old: 7,
            new: 7,
            what: "one".into()
        };
        2
    ];
    assert!(image::transform(&bytes, &bad).is_err());
    bad = p.clone();
    bad.edits.push(Edit {
        address: 4,
        old: 0,
        new: 1,
        what: "BSS".into(),
    });
    assert!(image::transform(&bytes, &bad).is_err());
    assert!(image::transform(&8u32.to_le_bytes(), &p).is_err());
    assert!(image::transform(&[], &p).is_err());
    bad = p.clone();
    bad.regions[0].address = usize::MAX;
    assert!(image::transform(&bytes, &bad).is_err());
    bad = p;
    bad.bss.push(Bss {
        name: "outside".into(),
        address: 16,
        size: 1,
    });
    assert!(image::transform(&bytes, &bad).is_err());
}
#[test]
fn header_old_words_power_policy_and_filenames_are_checked() {
    let bytes = 0u32.to_le_bytes();
    let mut packaging = Packaging {
        header_parts: vec![Part {
            dat_offset: 0,
            size: 4,
        }],
        header_sha256: fujimod_firmware::sha256(&bytes),
        header_words: vec![HeaderWord {
            offset: 0,
            value: 0,
        }],
        edits: vec![Edit {
            address: 0,
            old: 0,
            new: 1,
            what: "power hold".into(),
        }],
        header_filename: "ffsys.bin".into(),
        image_filename: "ffboot.bin".into(),
        entry: 0,
        load_address: 0,
    };
    assert_eq!(packaging.header(&bytes).unwrap(), 1u32.to_le_bytes());
    packaging.edits[0].old = 1;
    assert!(packaging.header(&bytes).is_err());
    for name in ["", "..", "../ffboot.bin", "A:\\DAT", "ffboot\0.bin"] {
        assert!(File::new(name, vec![]).is_err());
    }
}
#[test]
fn alternate_dram_header_requires_xpp_sd_startup() {
    let recipe = Recipe::bundled("xt5-431").unwrap().unwrap();
    let options = StartupOptions {
        alternate_dram_header: true,
        ..StartupOptions::default()
    };
    for error in [
        recipe.build_startup_with_options(&[], options).unwrap_err(),
        recipe
            .build_stage_one_with_options(&[], options)
            .unwrap_err(),
        recipe.build_boot_files(&[], options).unwrap_err(),
    ] {
        assert!(
            error
                .to_string()
                .contains("requires X-Processor Pro SD startup")
        );
    }
}

#[test]
fn crc32_matches_the_transfer_polynomial() {
    assert_eq!(xp4::crc32(b"123456789"), 0xcbf43926);
    assert_eq!(xp4::crc32(b""), 0);
}
/// The X-T5 4.31 startup keeps the update's selector: the preloaded selector leaves its body
/// black. The recipe's facts are checked here against its own RAM image plan.
#[test]
fn xt5_431_startup_is_the_stock_selector_startup() {
    let recipe = Recipe::bundled("xt5-431").unwrap().unwrap();
    let setup = recipe.xp5.as_ref().unwrap();
    assert!(setup.card_boot.is_none());
    let stock = setup
        .stock_selector
        .as_ref()
        .expect("X-T5 4.31 names a stock-selector startup");
    // One edit, in the reset stage: `ldr x0, [x0, #8]` becomes `mov x0, #0x20000000`.
    let edits: Vec<_> = stock
        .ram_edits
        .iter()
        .map(|e| (e.address, e.old, e.new))
        .collect();
    assert_eq!(edits, [(0x2ec4, 0xf940_0400, 0xd2a4_0000)]);
    assert!(0x2ec4 < setup.reset_copy_size && setup.selector == 0x11a00);
    // The cleared extents: the controller payload cache and the overlays, which are whole
    // regions of the plan and end the image, and the erased tail of the reset stage's region.
    let plan = recipe.plan.as_ref().unwrap();
    let region = |name: &str| {
        let region = plan.regions.iter().find(|r| r.name == name).unwrap();
        (region.address, region.source.decoded_size)
    };
    let cleared: Vec<_> = stock.cleared.iter().map(|c| (c.address, c.size)).collect();
    // The first is the erased tail of the reset stage's region, past what the stock setup copies.
    let reset = region("reset stage");
    assert_eq!(reset, (0, 0x20000));
    assert_eq!(cleared[0], (0x18000, 0x8000));
    assert!(cleared[0].0 >= setup.reset_copy_size && cleared[0].0 + cleared[0].1 == reset.1);
    assert_eq!(
        cleared[1..],
        [region("controller payload cache"), region("overlays")]
    );
    assert_eq!(cleared[2].0 + cleared[2].1, plan.size);
    // The loader reads the card at the stock driver's default-speed clock divider.
    assert_eq!(stock.transfer_clock_divider, Some(4));
    assert!(stock.ram_edits.iter().all(|e| !e.what.is_empty()));
    assert!(stock.cleared.iter().all(|c| !c.what.is_empty()));
    // No other bundled recipe names one, except the X-H2 5.30's and 5.33's (their SD card starts
    // also run the stock setup, card-handoff.toml), the GFX100RF 1.14's (the same startup on a
    // reset stage that decodes section 6 in a shared routine), the X-S20 3.30's, and the
    // GFX100 II 2.50's (which booted a real body with this stock-selector startup), and the
    // X100VI 1.31's (beside its card-resident setup).
    let catalog = fujimod_catalog::ReferenceCatalog::bundled().unwrap();
    for id in catalog.firmware_ids().filter(|id| {
        !matches!(
            *id,
            "xt5-431"
                | "xh2-530"
                | "xh2-533"
                | "gfx100rf-114"
                | "xs20-330"
                | "gfx100ii-250"
                | "x100vi-131"
        )
    }) {
        if let Some(other) = Recipe::bundled(id).unwrap() {
            assert!(
                other.xp5.is_none_or(|setup| setup.stock_selector.is_none()),
                "{id}"
            );
        }
    }
}

#[test]
fn gfx100ii_250_startup_is_the_stock_selector_startup() {
    let recipe = Recipe::bundled("gfx100ii-250").unwrap().unwrap();
    let setup = recipe.xp5.as_ref().unwrap();
    assert!(setup.card_boot.is_none());
    assert!(setup.stock_stack.is_none());
    let stock = setup
        .stock_selector
        .as_ref()
        .expect("GFX100 II 2.50 names a stock-selector startup");
    let edits: Vec<_> = stock
        .ram_edits
        .iter()
        .map(|e| (e.address, e.old, e.new))
        .collect();
    assert_eq!(edits, [(0x31ec, 0xf940_0400, 0xd2a4_0000)]);
    assert!(0x31ec < setup.reset_copy_size && setup.selector == 0x124f0);
    let plan = recipe.plan.as_ref().unwrap();
    let region = |name: &str| {
        let region = plan.regions.iter().find(|r| r.name == name).unwrap();
        (region.address, region.source.decoded_size)
    };
    let cleared: Vec<_> = stock.cleared.iter().map(|c| (c.address, c.size)).collect();
    assert_eq!(
        cleared,
        [region("controller payload cache"), region("overlays")]
    );
    assert_eq!(cleared[1].0 + cleared[1].1, plan.size);
    assert_eq!(stock.transfer_clock_divider, Some(4));
}

/// The X100VI 1.31 names a stock-selector startup beside its card-resident setup. Its reset stage
/// decodes section 6 in a shared routine (as on the GFX100RF 1.14) and the running firmware
/// decodes section 7 and section 8 (overlays) itself, so all three decodes go to scratch DRAM
/// and the card's copies stay.
#[test]
fn x100vi_131_names_a_stock_selector_startup_beside_its_card_resident_setup() {
    let recipe = Recipe::bundled("x100vi-131").unwrap().unwrap();
    let setup = recipe.xp5.as_ref().unwrap();
    assert!(setup.card_boot.is_some());
    let stock = setup
        .stock_selector
        .as_ref()
        .expect("X100VI 1.31 names a stock-selector startup");
    let plan = recipe.plan.as_ref().unwrap();
    let region = |name: &str| {
        let region = plan.regions.iter().find(|r| r.name == name).unwrap();
        (region.address, region.source.decoded_size)
    };
    let edits: Vec<_> = stock
        .ram_edits
        .iter()
        .map(|e| (e.address, e.old, e.new))
        .collect();
    assert_eq!(
        edits,
        [
            (0x2dbc, 0xf940_0660, 0xd2a4_0000),
            (0x156_a834, 0xf940_0660, 0xd2a4_0000),
            (0x156_aaac, 0xf940_06e0, 0xd2a4_0000)
        ]
    );
    assert!(0x2dbc < setup.reset_copy_size && setup.selector == 0x12130);
    let (section7, _) = region("section7");
    let (section6, section6_size) = region("section6");
    assert!(section6 <= 0x156_a834 && 0x156_a834 < section6 + section6_size);
    assert!(section6 <= 0x156_aaac && 0x156_aaac < section6 + section6_size);
    assert!(section7 > 0x156_a834);
    let cleared: Vec<_> = stock.cleared.iter().map(|c| (c.address, c.size)).collect();
    assert_eq!(cleared, [region("controller payload cache")]);
    // The loader's own divider 1: the card read on an X100VI 1.32 body at it.
    assert_eq!(stock.transfer_clock_divider, None);
    assert!(stock.ram_edits.iter().all(|e| !e.what.is_empty()));
}

/// A recipe declares the stock stack's extent exactly when the bootstrap puts the stack inside
/// the copied setup, and the declaration ends at the stack top. The GFX100RF 1.14 boot header
/// copies 0x20000 bytes and its bootstrap puts the stack's 0x4000 bytes at 0x1b600 of them.
#[test]
fn recipes_declare_a_stock_stack_exactly_when_it_lies_inside_the_copied_setup() {
    let catalog = fujimod_catalog::ReferenceCatalog::bundled().unwrap();
    let mut declaring = vec![];
    for id in catalog.firmware_ids() {
        let Some(setup) = Recipe::bundled(id).unwrap().and_then(|recipe| recipe.xp5) else {
            continue;
        };
        let copied_end = setup.base + setup.low_length as u64;
        match &setup.stock_stack {
            None => assert!(copied_end < setup.stack, "{id}"),
            Some(declared) => {
                assert!(setup.stack <= copied_end, "{id}");
                assert_eq!(
                    setup.base + (declared.offset + declared.size) as u64,
                    setup.stack,
                    "{id}"
                );
                declaring.push((id.to_string(), declared.offset, declared.size));
            }
        }
    }
    assert!(declaring.contains(&("gfx100rf-114".to_string(), 0x1b600, 0x4000)));
    let setup = Recipe::bundled("gfx100rf-114")
        .unwrap()
        .unwrap()
        .xp5
        .unwrap();
    assert_eq!(
        (setup.base, setup.low_length, setup.stack),
        (0xff80_0000, 0x20000, 0xff81_f600)
    );
}

#[test]
fn xm5_has_a_bundled_startup_recipe() {
    let recipe = Recipe::bundled("xm5-130").unwrap().unwrap();
    assert!(recipe.missing_facts().is_empty());
    assert!(recipe.plan.is_some());
    assert!(recipe.updater.is_some());
    let setup = recipe.xp5.unwrap();
    assert_eq!(setup.card_loader, xp5::CardLoader::Xm5);
    assert_eq!(setup.extension_alignment, xp5::ExtensionAlignment::Page4KiB);
    assert_eq!(setup.preloaded_ram_edits.len(), 1);
    assert!(setup.card_boot.is_none());
}

#[test]
fn xe5_has_a_bundled_startup_recipe() {
    let recipe = Recipe::bundled("xe5-112").unwrap().unwrap();
    assert!(recipe.missing_facts().is_empty());
    assert!(recipe.plan.is_some());
    assert!(recipe.updater.is_some());
    let setup = recipe.xp5.unwrap();
    assert_eq!(setup.card_loader, xp5::CardLoader::Xe5);
    assert_eq!(setup.extension_alignment, xp5::ExtensionAlignment::Page4KiB);
    assert!(setup.card_boot.is_none());
}

#[test]
fn recipes_match_catalog_identities_and_generation() {
    let catalog = fujimod_catalog::ReferenceCatalog::bundled().unwrap();
    for id in catalog.firmware_ids() {
        let selected = catalog.resolve_firmware(id).unwrap();
        if let Some(recipe) = Recipe::bundled(id).unwrap() {
            let identity = selected.firmware.update.as_ref().unwrap();
            assert_eq!(recipe.source_sha256, identity.sha256);
            assert_eq!(recipe.source_size as u64, identity.size);
            assert_eq!(
                selected.soc.id,
                match recipe.generation {
                    Generation::Exr => "exr",
                    Generation::ExrPro => "exrpro",
                    Generation::Exr2 => "exr2",
                    Generation::Xpp => "xpp",
                    Generation::Xp4 => "xp4",
                    Generation::Xp5 => "xp5",
                }
            );
        }
        let status = availability(id).unwrap();
        assert_eq!(status.can_build, status.missing.is_empty());
        // A firmware without a recovery recipe has no SD boot controls to offer.
        if status.generation.is_none() {
            assert_eq!(
                status.sd_boot_combination, None,
                "SD boot controls for {id}"
            );
            continue;
        }
        assert_eq!(
            serde_json::to_value(status.sd_boot_combination).unwrap(),
            selected
                .physical_controls
                .as_ref()
                .and_then(|c| c.pointer("/boot/sd"))
                .cloned()
                .unwrap_or(serde_json::Value::Null),
            "SD boot controls for {id}"
        );
    }
}

#[test]
fn cold_worker_requires_the_checked_condition_call_and_barrier_join() {
    let mut code = vec![0; 0x100];
    for (index, value) in [
        0xe3003030, 0xe3403000, 0xe5933000, 0xe3530001, 0x0a000012, 0xe3003070, 0xe3403000,
        0xe3a02000, 0xe583200c, 0xf57ff04f,
    ]
    .into_iter()
    .enumerate()
    {
        image::put(&mut code, index * 4, value).unwrap();
    }
    image::put(&mut code, 0x60, 0xeb000006).unwrap();
    image::put(&mut code, 0x64, 0xeaffffea).unwrap();
    let worker = xp4::worker(&code, 0x30).unwrap();
    assert_eq!(
        (worker.compare, worker.call, worker.entry, worker.join),
        (12, 0x60, 0x80, 20)
    );
    for address in [12, 0x64] {
        let mut changed = code.clone();
        changed[address] ^= 1;
        assert!(xp4::worker(&changed, 0x30).is_err());
    }
    assert!(xp4::worker(&code, 0x34).is_err());
}

#[test]
fn boot_files_are_an_allowlist_and_never_the_update() {
    let file = |name: &str| File::new(name, vec![1]).unwrap();
    let names = |files: &[File]| files.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
    let all = || {
        vec![
            file("marble_init.bin"),
            file("ffboot.bin"),
            file("FPUPDATE.DAT"),
        ]
    };
    assert_eq!(
        names(&boot_files_only(all(), "FPUPDATE.DAT").unwrap()),
        ["marble_init.bin", "ffboot.bin"]
    );
    // The update is dropped whatever its case.
    assert_eq!(
        names(&boot_files_only(all(), "fpupdate.dat").unwrap()),
        ["marble_init.bin", "ffboot.bin"]
    );
    // Anything else, a missing file, a repeat or another order is refused.
    for bad in [
        vec![
            file("marble_init.bin"),
            file("ffboot.bin"),
            file("extra.bin"),
        ],
        vec![file("marble_init.bin"), file("FFBOOT.BIN")],
        vec![file("marble_init.bin")],
        vec![file("ffboot.bin"), file("marble_init.bin")],
        vec![
            file("marble_init.bin"),
            file("ffboot.bin"),
            file("ffboot.bin"),
        ],
        vec![file("FPUPDATE.DAT")],
    ] {
        assert!(boot_files_only(bad, "FPUPDATE.DAT").is_err());
    }
}

#[test]
fn updater_proofs_past_a_card_end_are_left_to_the_flash() {
    let full: Vec<u8> = (0..0x3000u32).map(|i| (i * 7 + 3) as u8).collect();
    let proof = |address: usize| Proof {
        address,
        size: 0x40,
        sha256: fujimod_firmware::sha256(&full[address..address + 0x40]),
    };
    let contract = VersionContract {
        public_version: [1, 0],
        version_getter: proof(0x100),
        configuration: VersionConfiguration::Reader { address: 0 },
        getter_arguments: 0,
        comparison: proof(0x2100),
        comparison_inputs: Vec::new(),
        version_producer: proof(0x200),
        producer_stop: 0,
        version_context_pointer: 0,
        version_context: 0,
        current_major_setter: proof(0x300),
        current_minor_setter: proof(0x400),
        target_major: 1,
        target_minor: 5,
        current_major: 9,
        current_minor: 13,
    };
    contract.verify(&full, false).unwrap();
    let cut = &full[..0x2000];
    // Uncut, a proof outside the image is an error; cut, it belongs to the flash.
    assert!(contract.verify(cut, false).is_err());
    contract.verify(cut, true).unwrap();
    // A proof across the end, or a changed one before it, is still refused.
    assert!(contract.verify(&full[..0x2120], true).is_err());
    let mut changed = cut.to_vec();
    changed[0x210] ^= 1;
    assert!(contract.verify(&changed, true).is_err());
}

#[test]
fn ram_overlays_apply_to_the_whole_image_generations_only() {
    for generation in [Generation::Exr, Generation::ExrPro, Generation::Xp5] {
        assert!(generation.takes_ram_overlay(), "{generation:?}");
    }
    for generation in [Generation::Exr2, Generation::Xpp, Generation::Xp4] {
        assert!(!generation.takes_ram_overlay(), "{generation:?}");
    }
}
