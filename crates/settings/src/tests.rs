use super::*;
use fujimod_catalog_settings::{
    ConfigurationWindow, NamedSetting, NamedSettingWrite, ProfileField, ProfileFieldSource,
    ProfileRecord, SETTINGS_SCHEMA_URI, SavedConfiguration, SavedRead, SectionLength, SettingsBank,
    SettingsField, SettingsProfile, SettingsSection, SettingsSource,
};

/// An update holding one literal-only method-4 stream, stored inverted.
fn update(section: &[u8], flash_offset: usize, native: usize) -> Vec<u8> {
    let mut body = Vec::new();
    for chunk in section.chunks(127) {
        body.push(chunk.len() as u8);
        body.extend(chunk);
    }
    let packed = body.len() as u32 + 20;
    let mut stream: Vec<u8> = [
        section.len() as u32,
        packed,
        packed.div_ceil(0x4000),
        0x4000,
        4,
    ]
    .into_iter()
    .flat_map(u32::to_le_bytes)
    .collect();
    stream.extend(body);
    let mut raw = vec![0; flash_offset + native];
    raw.extend(stream);
    fujimod_firmware::invert(&raw)
}
fn range(address: u64, bytes: &[u8]) -> UpdateRange {
    UpdateRange {
        address,
        size: bytes.len() as u64,
        sha256: "unused range cache key".into(),
    }
}
fn fixture() -> (Vec<u8>, FirmwareSettings) {
    let descriptor: Vec<u8> = [2u32, 40, 931]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    let table = [0x10, 0, 9, 0, 0xf0, 0, 7, 0, 0xff, 0xff, 0, 0];
    let mut section = descriptor.clone();
    section.extend([0; 4]);
    section.extend(table);
    let layout = FirmwareSettings {
        schema_uri: SETTINGS_SCHEMA_URI.into(),
        schema: 1,
        id: "sample-1-settings".into(),
        firmware_id: "sample-1".into(),
        source: SettingsSource {
            flash_offset: 0x10,
            address: 0x1000,
            size: section.len() as u64,
            sha256: "unused source cache key".into(),
        },
        bank: Some(SettingsBank {
            descriptor: range(0x1000, &descriptor),
            kind: 2,
            blocks: 40,
            first_block: 931,
            logical_first: 41,
            bytes: 0x400,
        }),
        configuration: None,
        defaults: Some(range(0x1010, &table)),
        fields: vec![SettingsField {
            offset: 0x202,
            bytes: vec![0x55, 0xaa],
            basis: "Settings signature.".into(),
        }],
        profile: None,
        sections: vec![
            SettingsSection {
                name: "configuration".into(),
                offset: 0,
                length: SectionLength::Fixed { bytes: 0x300 },
                basis: "Sample boot read.".into(),
            },
            SettingsSection {
                name: "table".into(),
                offset: 0x380,
                length: SectionLength::Counted {
                    counts: 0x280,
                    bits: 34,
                },
                basis: "Sample counted read.".into(),
            },
            SettingsSection {
                name: "list".into(),
                offset: 0x3a0,
                length: SectionLength::CountedList {
                    count: 0x290,
                    bits: 34,
                },
                basis: "Sample single-list read.".into(),
            },
        ],
        settings: BTreeMap::from([(
            "debug".into(),
            NamedSetting {
                store: "bank".into(),
                offset: 0xf7,
                values: BTreeMap::from([("off".into(), vec![0]), ("on".into(), vec![1])]),
                mask: None,
                additional_writes: BTreeMap::new(),
            },
        )]),
    };
    (update(&section, 4, 0x10), layout)
}

#[test]
fn masked_settings_share_a_byte_and_replace_only_their_bits() {
    let (source, mut layout) = fixture();
    let flash = flash_image(&source, 4).unwrap();
    let masked = |values: [(&str, u8); 2], mask| NamedSetting {
        store: "bank".into(),
        offset: 0x300,
        values: values
            .into_iter()
            .map(|(n, v)| (n.into(), vec![v]))
            .collect(),
        mask: Some(mask),
        additional_writes: BTreeMap::new(),
    };
    layout
        .settings
        .insert("low".into(), masked([("a", 0x01), ("b", 0x02)], 0x03));
    layout
        .settings
        .insert("high".into(), masked([("x", 0x10), ("y", 0x20)], 0x30));
    layout.validate().unwrap();
    let stock = build(&layout, &flash, &BTreeMap::new(), None)
        .unwrap()
        .bank
        .unwrap()
        .bytes[0x300];
    let requested = BTreeMap::from([("low".into(), "b".into()), ("high".into(), "y".into())]);
    let bank = build(&layout, &flash, &requested, None)
        .unwrap()
        .bank
        .unwrap();
    assert_eq!(bank.bytes[0x300], stock & !0x33 | 0x22);
    assert_eq!(value(&layout, &bank.bytes, "low").as_deref(), Some("b"));
    assert_eq!(value(&layout, &bank.bytes, "high").as_deref(), Some("y"));

    let mut overlapping = layout.clone();
    overlapping
        .settings
        .insert("wide".into(), masked([("p", 0x04), ("q", 0x08)], 0x0f));
    assert!(overlapping.validate().is_err());
    let mut outside = layout.clone();
    outside
        .settings
        .insert("loose".into(), masked([("p", 0x40), ("q", 0x80)], 0x40));
    assert!(outside.validate().is_err());
    for name in ["early", "whole"] {
        let mut whole = layout.clone();
        whole.settings.insert(
            name.into(),
            NamedSetting {
                mask: None,
                ..masked([("p", 0x40), ("q", 0x80)], 0xc0)
            },
        );
        assert!(whole.validate().is_err());
    }
}

#[test]
fn banks_take_stock_defaults_fields_and_requested_settings() {
    let (source, layout) = fixture();
    let flash = flash_image(&source, 4).unwrap();
    let requested = BTreeMap::from([("debug".into(), "on".into())]);
    let settings = build(&layout, &flash, &requested, None).unwrap();
    assert_eq!(settings.profile, None);
    let bank = settings.bank.unwrap();
    assert_eq!(
        (bank.first_block, bank.blocks, bank.logical_first),
        (931, 40, 41)
    );
    assert_eq!(bank.bytes.len(), 0x400);
    assert_eq!((bank.bytes[0x10], bank.bytes[0xf0]), (9, 7));
    assert_eq!(&bank.bytes[0x202..0x204], [0x55, 0xaa]);
    assert_eq!(value(&layout, &bank.bytes, "debug").as_deref(), Some("on"));
}

#[test]
fn unknown_settings_and_malformed_updates_refuse() {
    let (source, layout) = fixture();
    let flash = flash_image(&source, 4).unwrap();
    let unknown = BTreeMap::from([("language".into(), "en".into())]);
    assert!(
        build(&layout, &flash, &unknown, None)
            .unwrap_err()
            .contains("language")
    );
    let value = BTreeMap::from([("debug".into(), "maybe".into())]);
    assert!(
        build(&layout, &flash, &value, None)
            .unwrap_err()
            .contains("maybe")
    );
    let mut changed = flash.clone();
    *changed.last_mut().unwrap() ^= 1;
    assert!(build(&layout, &changed, &BTreeMap::new(), None).is_err());
}

/// The fixture with a profile: a header and a record of eight default bytes
/// after the bank defaults, with `language` in the record and `setup` in the header.
fn profile_fixture() -> (Vec<u8>, FirmwareSettings) {
    profile_fixture_marked(0xaa)
}

/// The profile fixture whose header carries `marker` and whose layout names it.
fn profile_fixture_marked(marker: u8) -> (Vec<u8>, FirmwareSettings) {
    let (_, mut layout) = fixture();
    let descriptor: Vec<u8> = [2u32, 40, 931]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    let table = [0x10, 0, 9, 0, 0xf0, 0, 7, 0, 0xff, 0xff, 0, 0];
    let header = [0, 0, 0, 0, 0xd0, 7, 0, 0xff, 0, 0x80, 0, 4, 0, 0, marker, 0];
    let record = [1, 2, 3, 4, 5, 6, 7, 8];
    let mut section = descriptor;
    section.extend([0; 4]);
    section.extend(table);
    section.extend(header);
    section.extend(record);
    layout.source.size = section.len() as u64;
    layout.profile = Some(SettingsProfile {
        derived_fields: vec![],
        header: range(0x101c, &header),
        marker,
        loader_offset: None,
        power_register: None,
        records: BTreeMap::from([(
            "main".into(),
            ProfileRecord {
                block: 976,
                managed_index: Some(86),
                bytes: 0x100,
                defaults: range(0x102c, &record),
                defaults_offset: 0x10,
                parity_offset: 0xe0,
                fields: vec![SettingsField {
                    offset: 2,
                    bytes: vec![0xff, 0xff],
                    basis: "Record marker.".into(),
                }],
                copies: None,
                nor_extent_bytes: None,
            },
        )]),
    });
    for (name, store, offset, values) in [
        ("language", "main", 0x12, [("en", 1u8), ("ja", 0)]),
        ("setup", "header", 11, [("done", 7), ("pending", 4)]),
    ] {
        layout.settings.insert(
            name.into(),
            NamedSetting {
                store: store.into(),
                offset,
                values: values
                    .into_iter()
                    .map(|(n, v)| (n.into(), vec![v]))
                    .collect(),
                mask: None,
                additional_writes: BTreeMap::new(),
            },
        );
    }
    (update(&section, 4, 0x10), layout)
}

#[test]
fn configuration_windows_feed_derived_fields_and_place_no_bank() {
    let (source, mut layout) = profile_fixture();
    let flash = flash_image(&source, 4).unwrap();
    let window = &flash[0x10..0x30];
    layout.bank = None;
    layout.configuration = Some(ConfigurationWindow {
        flash_offset: 0x10,
        bytes: 0x20,
        sha256: "unused window cache key".into(),
        basis: "Sample configuration copy.".into(),
        saved: None,
    });
    layout.defaults = None;
    layout.fields.clear();
    layout.sections.clear();
    layout.settings.remove("debug");
    let record = layout
        .profile
        .as_mut()
        .unwrap()
        .records
        .get_mut("main")
        .unwrap();
    record.managed_index = None;
    layout.profile.as_mut().unwrap().derived_fields = vec![ProfileField {
        store: "main".into(),
        offset: 0x20,
        bytes: 4,
        source: ProfileFieldSource::BankCopy { offset: 0x1c },
        basis: "Sample copy from the configuration store.".into(),
    }];
    let requested = BTreeMap::from([("setup".into(), "done".into())]);
    let settings = build(&layout, &flash, &requested, None).unwrap();
    assert_eq!(settings.bank, None);
    assert!(settings.saved_configuration.is_empty());
    let profile = settings.profile.unwrap();
    assert_eq!(profile.header[11], 7);
    let record = &profile.records[0];
    assert_eq!((record.block, record.managed_index), (976, None));
    assert_eq!(&record.bytes[0x20..0x24], &window[0x1c..0x20]);
    let camera = BTreeMap::from([("configuration".into(), vec![0; 4])]);
    assert!(build(&layout, &flash, &requested, Some(&camera)).is_err());
    let mut changed = flash.clone();
    changed[0x2f] ^= 1;
    let changed_profile = build(&layout, &changed, &requested, None)
        .unwrap()
        .profile
        .unwrap();
    assert_eq!(
        &changed_profile.records[0].bytes[0x20..0x24],
        &changed[0x2c..0x30]
    );
    assert_ne!(
        &changed_profile.records[0].bytes[0x20..0x24],
        &record.bytes[0x20..0x24]
    );
    let mut outside = layout.clone();
    outside.configuration.as_mut().unwrap().flash_offset = flash.len() as u64;
    assert!(build(&outside, &flash, &requested, None).is_err());
    let mut banked = layout.clone();
    banked.settings.insert(
        "debug".into(),
        NamedSetting {
            store: "bank".into(),
            offset: 0,
            values: BTreeMap::from([("on".into(), vec![1])]),
            mask: None,
            additional_writes: BTreeMap::new(),
        },
    );
    assert!(banked.validate().is_err());
    let mut both = layout.clone();
    both.bank = fixture().1.bank;
    assert!(both.validate().is_err());
}

#[test]
fn profiles_take_stock_defaults_settings_and_sealed_records() {
    let (source, layout) = profile_fixture();
    let flash = flash_image(&source, 4).unwrap();
    let requested = BTreeMap::from([
        ("language".into(), "en".into()),
        ("setup".into(), "done".into()),
    ]);
    let profile = build(&layout, &flash, &requested, None)
        .unwrap()
        .profile
        .unwrap();
    assert_eq!(profile.header[11], 7);
    assert_eq!(
        profile.header.iter().fold(0u8, |s, b| s.wrapping_add(*b)),
        0
    );
    let record = &profile.records[0];
    assert_eq!((record.block, record.managed_index), (976, Some(86)));
    assert_eq!(&record.bytes[..4], [0, 0, 0xff, 0xff]);
    assert_eq!(&record.bytes[0x10..0x18], [1, 2, 1, 4, 5, 6, 7, 8]);
    let mut sealed = record.bytes.clone();
    seal_journal(&mut sealed, 0xe0).unwrap();
    assert_eq!(sealed, record.bytes);
    let checksum = (0..0xe0 / 4).fold(0u32, |sum, i| sum ^ word(&record.bytes, i * 4));
    assert_eq!(record.bytes[0xfc..], checksum.to_le_bytes());
    // Parity bit for the word holding 0xff 0xff is clear (sixteen bits set).
    assert_eq!(record.bytes[0xe0] & 1, 0);
    let mut moved = layout.clone();
    moved.settings.get_mut("setup").unwrap().offset = 14;
    assert!(build(&moved, &flash, &requested, None).is_err());
}

#[test]
fn camera_sections_replace_the_stock_bank_and_take_requested_settings() {
    let (source, layout) = fixture();
    let flash = flash_image(&source, 4).unwrap();
    let mut configuration = vec![0x11; 0x300];
    configuration[0x202..0x204].copy_from_slice(&[0x55, 0xaa]);
    // Two 34-bit entries in the first list (two 64-bit words, 16 bytes), one in the second (5 bytes).
    configuration[0x280..0x286].copy_from_slice(&[2, 0, 0, 1, 0, 0]);
    // Three 34-bit entries in one list: 102 bits, 13 bytes.
    configuration[0x290..0x293].copy_from_slice(&[3, 0, 0]);
    let camera = BTreeMap::from([
        ("configuration".to_owned(), configuration.clone()),
        ("table".to_owned(), vec![0x22; 21]),
        ("list".to_owned(), vec![0x33; 13]),
    ]);
    let requested = BTreeMap::from([("debug".into(), "on".into())]);
    let bank = build(&layout, &flash, &requested, Some(&camera))
        .unwrap()
        .bank
        .unwrap()
        .bytes;
    assert_eq!(&bank[..0xf7], &configuration[..0xf7]);
    assert_eq!(bank[0xf7], 1, "requested bank settings still apply");
    assert_eq!(bank[0x10], 0x11, "the stock defaults table does not");
    assert_eq!(&bank[0x380..0x395], &[0x22; 21]);
    assert_eq!(&bank[0x3a0..0x3ad], &[0x33; 13]);
    assert!(
        bank[0x300..0x380]
            .iter()
            .chain(&bank[0x395..0x3a0])
            .chain(&bank[0x3ad..])
            .all(|&b| b == 0xff)
    );

    let short = BTreeMap::from([
        ("configuration".to_owned(), configuration.clone()),
        ("table".to_owned(), vec![0x22; 20]),
        ("list".to_owned(), vec![0x33; 13]),
    ]);
    assert!(
        build(&layout, &flash, &requested, Some(&short))
            .unwrap_err()
            .contains("21")
    );
    let short_list = BTreeMap::from([
        ("configuration".to_owned(), configuration.clone()),
        ("table".to_owned(), vec![0x22; 21]),
        ("list".to_owned(), vec![0x33; 12]),
    ]);
    assert!(
        build(&layout, &flash, &requested, Some(&short_list))
            .unwrap_err()
            .contains("13")
    );
    let unknown = BTreeMap::from([("extra".to_owned(), vec![0])]);
    assert!(
        build(&layout, &flash, &requested, Some(&unknown))
            .unwrap_err()
            .contains("extra")
    );
}

#[test]
fn profile_fields_use_the_requested_bank_and_preserve_masked_bits() {
    use fujimod_catalog_settings::{BankByteValue, ProfileField, ProfileFieldSource};
    let (source, mut layout) = profile_fixture();
    let flash = flash_image(&source, 4).unwrap();
    let field = |offset, bytes, source| ProfileField {
        store: "main".into(),
        offset,
        bytes,
        source,
        basis: "Synthetic initialization law.".into(),
    };
    layout.profile.as_mut().unwrap().derived_fields = vec![
        field(0x30, 16, ProfileFieldSource::Fill { value: 255 }),
        field(0x30, 4, ProfileFieldSource::BankCopy { offset: 0x200 }),
        field(
            0x35,
            1,
            ProfileFieldSource::BankMap {
                offset: 0xf7,
                mask: 0x60,
                values: vec![BankByteValue {
                    input: 1,
                    output: 0x40,
                }],
                otherwise: 0x20,
                otherwise_high: Some(0),
            },
        ),
        field(
            0x36,
            1,
            ProfileFieldSource::BankBits {
                offset: 0x10,
                mask: 15,
            },
        ),
    ];
    let language = layout.settings.get_mut("language").unwrap();
    language.values.insert("en".into(), vec![0xc1]);
    layout
        .settings
        .get_mut("debug")
        .unwrap()
        .values
        .insert("negative".into(), vec![0x80]);
    for (debug, mapped) in [("on", 0xdf), ("off", 0xbf), ("negative", 0x9f)] {
        let requested = BTreeMap::from([
            ("language".into(), "en".into()),
            ("debug".into(), debug.into()),
        ]);
        let result = build(&layout, &flash, &requested, None).unwrap();
        let record = &result.profile.unwrap().records[0].bytes;
        assert_eq!(
            &record[0x30..0x34],
            &result.bank.as_ref().unwrap().bytes[0x200..0x204]
        );
        assert_eq!((record[0x35], record[0x36]), (mapped, 0xf9));
        assert_eq!(record[0x12], 0xc1);
        let mut sealed = record.clone();
        seal_journal(&mut sealed, 0xe0).unwrap();
        assert_eq!(&sealed, record);
    }
    let mut invalid = layout.clone();
    invalid.profile.as_mut().unwrap().derived_fields[1].bytes = 0x400;
    assert!(invalid.validate().is_err());
    let mut invalid = layout;
    if let ProfileFieldSource::BankMap { values, .. } =
        &mut invalid.profile.as_mut().unwrap().derived_fields[2].source
    {
        values.push(values[0].clone());
    }
    assert!(invalid.validate().is_err());
}

#[test]
fn source_and_range_extents_remain_bounded() {
    let (update, mut layout) = fixture();
    let flash = flash_image(&update, 4).unwrap();
    layout.source.size += 1;
    assert!(
        build(&layout, &flash, &BTreeMap::new(), None)
            .unwrap_err()
            .contains("shorter")
    );
    layout.source.size -= 1;
    let mut range = layout.defaults.clone().unwrap();
    range.address = layout.source.address - 1;
    assert!(read(&[0; 32], &layout, &range).is_err());
    range.address = layout.source.address;
    range.size = u64::MAX;
    assert!(read(&[0; 32], &layout, &range).is_err());
    layout.source.flash_offset = u64::MAX;
    assert!(build(&layout, &flash, &BTreeMap::new(), None).is_err());
}

fn main_record(layout: &mut FirmwareSettings) -> &mut ProfileRecord {
    let profile = layout.profile.as_mut().unwrap();
    profile.records.get_mut("main").unwrap()
}

#[test]
fn the_layout_names_the_header_marker() {
    let requested = BTreeMap::from([("language".into(), "en".into())]);
    let (source, mut layout) = profile_fixture_marked(0x36);
    let flash = flash_image(&source, 4).unwrap();
    let header = build(&layout, &flash, &requested, None)
        .unwrap()
        .profile
        .unwrap()
        .header;
    assert_eq!(header[14], 0x36);
    assert_eq!(
        header.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
        0
    );
    // A layout that names another marker refuses the stock header.
    layout.profile.as_mut().unwrap().marker = 0xaa;
    assert!(
        build(&layout, &flash, &requested, None)
            .unwrap_err()
            .contains("no marker")
    );
}

#[test]
fn virtual_nor_journal_preserves_its_sealed_record_and_erases_the_spare_space() {
    let (source, mut layout) = profile_fixture();
    let flash = flash_image(&source, 4).unwrap();
    let requested = BTreeMap::new();
    let record = main_record(&mut layout);
    record.managed_index = None;
    let read = |layout: &FirmwareSettings| {
        build(layout, &flash, &requested, None)
            .unwrap()
            .profile
            .unwrap()
            .records
            .remove(0)
            .bytes
    };
    let sealed = read(&layout);
    main_record(&mut layout).nor_extent_bytes = Some(0x40000);
    let media = read(&layout);
    assert_eq!(media.len(), 0x40000);
    assert_eq!(&media[..sealed.len()], &sealed);
    assert!(media[sealed.len()..].iter().all(|&value| value == 0xff));
    main_record(&mut layout).nor_extent_bytes = Some(0x800);
    assert!(
        layout
            .validate()
            .unwrap_err()
            .contains("NOR journal extent")
    );
}

#[test]
fn an_erased_tail_cannot_overlap_the_next_nor_record() {
    let (_, mut layout) = profile_fixture();
    let main = main_record(&mut layout);
    main.managed_index = None;
    main.nor_extent_bytes = Some(0x20000);
    let mut next = main.clone();
    next.nor_extent_bytes = None;
    next.block += 1;
    let records = &mut layout.profile.as_mut().unwrap().records;
    records.insert("next".into(), next);
    assert!(
        layout
            .validate()
            .unwrap_err()
            .contains("overlaps another record")
    );
    layout
        .profile
        .as_mut()
        .unwrap()
        .records
        .get_mut("next")
        .unwrap()
        .block += 1;
    assert!(layout.validate().is_ok());
}

#[test]
fn sixteen_byte_headers_take_eight_power_registers() {
    let (_, mut layout) = profile_fixture();
    for (register, fits) in [(48, true), (248, true), (249, false)] {
        layout.profile.as_mut().unwrap().power_register = Some(register);
        assert_eq!(layout.validate().is_ok(), fits, "register {register}");
    }
}

#[test]
fn copied_records_number_and_seal_each_copy() {
    let (source, mut layout) = profile_fixture();
    let flash = flash_image(&source, 4).unwrap();
    let requested = BTreeMap::from([("language".into(), "en".into())]);
    main_record(&mut layout).copies = Some(2);
    // The record marker at offset 2 would overwrite the copy number.
    assert!(layout.validate().unwrap_err().contains("copy number"));
    main_record(&mut layout).fields[0].offset = 4;
    main_record(&mut layout).copies = None;
    let single = build(&layout, &flash, &requested, None)
        .unwrap()
        .profile
        .unwrap()
        .records
        .remove(0);
    main_record(&mut layout).copies = Some(2);
    let copied = build(&layout, &flash, &requested, None)
        .unwrap()
        .profile
        .unwrap()
        .records
        .remove(0);
    assert_eq!((copied.block, copied.bytes.len()), (976, 0x200));
    assert_eq!(copied.bytes[..0x100], single.bytes);
    for (number, copy) in copied.bytes.as_chunks::<0x100>().0.iter().enumerate() {
        assert_eq!(copy[..4], (number as u32).to_le_bytes());
        assert_eq!(copy[4..0xe0], single.bytes[4..0xe0]);
        let mut sealed = *copy;
        seal_journal(&mut sealed, 0xe0).unwrap();
        assert_eq!(&sealed, copy);
    }
    let mut numbered = layout.clone();
    numbered.settings.get_mut("language").unwrap().offset = 1;
    assert!(numbered.validate().is_err());
    for copies in [1, 9] {
        main_record(&mut layout).copies = Some(copies);
        assert!(layout.validate().is_err(), "{copies} copies");
    }
}

#[test]
fn compound_named_settings_write_only_for_the_selected_value() {
    let (source, mut layout) = profile_fixture();
    let flash = flash_image(&source, 4).unwrap();
    layout
        .settings
        .get_mut("setup")
        .unwrap()
        .additional_writes
        .insert(
            "done".into(),
            vec![NamedSettingWrite {
                store: "main".into(),
                offset: 0x20,
                bytes: vec![1],
            }],
        );
    let make = |requested| {
        build(&layout, &flash, &requested, None)
            .unwrap()
            .profile
            .unwrap()
    };
    let untouched = make(BTreeMap::new());
    let pending = make(BTreeMap::from([("setup".into(), "pending".into())]));
    let done = make(BTreeMap::from([("setup".into(), "done".into())]));
    assert_eq!(untouched.records[0].bytes[0x20], 0);
    assert_eq!(pending.records[0].bytes[0x20], 0);
    assert_eq!(done.records[0].bytes[0x20], 1);
    assert_eq!(done.header[11], 7);
    assert_eq!(done.header.iter().fold(0u8, |a, b| a.wrapping_add(*b)), 0);
    let mut resealed = done.records[0].bytes.clone();
    seal_journal(&mut resealed, 0xe0).unwrap();
    assert_eq!(resealed, done.records[0].bytes);
    assert!(
        build(
            &layout,
            &flash,
            &BTreeMap::from([("setup".into(), "unknown".into())]),
            None
        )
        .is_err()
    );
}

#[test]
fn compound_named_settings_validate_values_stores_bounds_and_overlaps() {
    let (_, mut layout) = profile_fixture();
    let set = |layout: &mut FirmwareSettings, value: &str, writes: Vec<NamedSettingWrite>| {
        layout
            .settings
            .get_mut("setup")
            .unwrap()
            .additional_writes
            .insert(value.into(), writes);
    };
    let write = |store: &str, offset, bytes: Vec<u8>| NamedSettingWrite {
        store: store.into(),
        offset,
        bytes,
    };
    set(&mut layout, "done", vec![write("main", 0x20, vec![1, 2])]);
    assert!(layout.validate().is_ok());
    let mut alt = layout.clone();
    set(&mut alt, "pending", vec![write("main", 0x20, vec![3])]);
    assert!(
        alt.validate().is_ok(),
        "exclusive values may share a target"
    );
    for (value, writes) in [
        ("missing", vec![write("main", 0x20, vec![1])]),
        ("done", vec![]),
        ("done", vec![write("missing", 0, vec![1])]),
        ("done", vec![write("main", 0x20, vec![])]),
        ("done", vec![write("main", 0x20, vec![1; 129])]),
        ("done", vec![write("main", 0xdf, vec![1, 2])]),
        ("done", vec![write("main", u64::MAX, vec![1])]),
        ("done", vec![write("header", 14, vec![1])]),
        ("done", vec![write("bank", 0x20, vec![1])]),
        ("done", vec![write("main", 1, vec![1, 2])]),
        ("done", vec![write("main", 0x11, vec![1, 2])]),
        (
            "done",
            vec![
                write("main", 0x20, vec![1, 2]),
                write("main", 0x21, vec![3]),
            ],
        ),
    ] {
        let mut invalid = layout.clone();
        invalid
            .settings
            .get_mut("setup")
            .unwrap()
            .additional_writes
            .clear();
        set(&mut invalid, value, writes);
        assert!(
            invalid.validate().is_err(),
            "invalid additional write accepted"
        );
    }
    let mut copied = layout.clone();
    copied
        .profile
        .as_mut()
        .unwrap()
        .records
        .get_mut("main")
        .unwrap()
        .copies = Some(2);
    // The fixture's existing record field overlaps the copy number, so clear it.
    copied
        .profile
        .as_mut()
        .unwrap()
        .records
        .get_mut("main")
        .unwrap()
        .fields
        .clear();
    set(&mut copied, "done", vec![write("main", 3, vec![1])]);
    assert!(copied.validate().is_err());
}

/// A configuration setting is carried by the saved copy: the window,
/// zero-filled to the copy's reads, with the requested byte, at the flash
/// offsets the reads name. Without such a request no copy is placed.
#[test]
fn configuration_settings_place_the_saved_copy_of_the_store() {
    let (source, mut layout) = profile_fixture();
    let flash = flash_image(&source, 4).unwrap();
    layout.bank = None;
    layout.defaults = None;
    layout.fields.clear();
    layout.sections.clear();
    layout.configuration = Some(ConfigurationWindow {
        flash_offset: 0x10,
        bytes: 0x20,
        sha256: "unused window cache key".into(),
        basis: "Sample configuration copy.".into(),
        saved: Some(SavedConfiguration {
            flash_offset: 0x1000,
            reads: vec![
                SavedRead {
                    offset: 0,
                    bytes: 0x30,
                },
                SavedRead {
                    offset: 0x40,
                    bytes: 0x8,
                },
            ],
            basis: "Sample saved copy.".into(),
        }),
    });
    layout.settings.insert(
        "debug".into(),
        NamedSetting {
            store: "configuration".into(),
            offset: 0x1d,
            values: BTreeMap::from([("off".into(), vec![0]), ("on".into(), vec![1])]),
            mask: None,
            additional_writes: BTreeMap::new(),
        },
    );
    layout.validate().unwrap();
    let setup = BTreeMap::from([("setup".into(), "done".into())]);
    let plain = build(&layout, &flash, &setup, None).unwrap();
    assert!(plain.saved_configuration.is_empty());
    let mut requested = setup.clone();
    requested.insert("debug".into(), "on".into());
    let settings = build(&layout, &flash, &requested, None).unwrap();
    assert_eq!(settings.profile, plain.profile);
    let [(first, head), (second, tail)] = settings.saved_configuration.as_slice() else {
        panic!("one range per saved read");
    };
    assert_eq!(
        (*first, head.len(), *second, tail.len()),
        (0x1000, 0x30, 0x1040, 8)
    );
    let mut expected = flash[0x10..0x30].to_vec();
    expected[0x1d] = 1;
    expected.resize(0x30, 0);
    assert_eq!(head, &expected);
    assert_eq!(tail, &vec![0; 8]);

    let mut outside = layout.clone();
    outside.settings.get_mut("debug").unwrap().offset = 0x38;
    assert!(outside.validate().is_err());
    let mut unsaved = layout.clone();
    unsaved.configuration.as_mut().unwrap().saved = None;
    assert!(unsaved.validate().is_err());
    let mut overlapping = layout.clone();
    overlapping
        .configuration
        .as_mut()
        .unwrap()
        .saved
        .as_mut()
        .unwrap()
        .reads[1]
        .offset = 0x2f;
    assert!(overlapping.validate().is_err());
}
