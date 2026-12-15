use fujimod_fuji_ptp::backup::{SettingsFile, xt5::Inspector};
fn bytes() -> Vec<u8> {
    // Synthetic geometry, not a camera capture or firmware qualification.
    let mut b = vec![0; 0x977c];
    b[..16].copy_from_slice(b"FUJIFILMX-BACKUP");
    b[16..20].copy_from_slice(b"0100");
    b[20..24].copy_from_slice(b"X-T5");
    b[0x34..0x38].copy_from_slice(b"TEST");
    b[0x98..0x9c].copy_from_slice(&0xa8u32.to_le_bytes());
    b[0xa0..0xa4].copy_from_slice(&(0x977cu32 - 0xa8).to_le_bytes());
    for slot in 0..7 {
        b[0x7c00 + slot * 0x400 + 0x1cf] = b'A' + slot as u8;
    }
    b
}
#[test]
fn geometry_slots_unknowns_and_diff_are_read_only() {
    let mut b = bytes();
    b[0x9461] = 8;
    b[0x9463] = 7;
    b[0x944c] = 255;
    b[0x9494] = 20;
    b[0x9496] = 1;
    b[0x9498] = 10;
    let file = SettingsFile::parse(b.clone()).unwrap();
    let inspector = Inspector::new(&file).unwrap();
    let slot = inspector.slot(7).unwrap();
    assert_eq!(slot.name, "G");
    let field = |name| slot.fields.iter().find(|f| f.name == name).unwrap();
    assert_eq!(field("Sharpness").meaning.as_deref(), Some("-4"));
    assert_eq!(field("Highlight").meaning.as_deref(), Some("+1.5"));
    assert_eq!(field("Film simulation").meaning, None);
    assert_eq!(field("Auto ISO 3 default").meaning.as_deref(), Some("125"));
    assert_eq!(field("Auto ISO 2 maximum").meaning.as_deref(), Some("6400"));
    assert_eq!(
        field("Auto ISO 1 minimum shutter").meaning.as_deref(),
        Some("1/125")
    );
    assert!(slot.to_string().contains("Unknown (raw 0xff"));
    assert!(inspector.firmware_evidence().contains("Unrecorded"));
    assert!(inspector.slot(0).is_err());
    assert!(inspector.slot(8).is_err());
    b[0x9463] = 8;
    let after = SettingsFile::parse(b).unwrap();
    let diff = inspector.diff(&Inspector::new(&after).unwrap()).unwrap();
    assert_eq!(diff.len(), 1);
    assert_eq!(diff[0].slot, 7);
    assert_eq!(diff[0].before.offset, 0x9463);
    assert_eq!(file.bytes()[0x9463], 7);
    assert!(file.edit("4.32", &[]).is_err());
}
#[test]
fn checksum_excludes_full_counter_field_and_lens_window() {
    let b = bytes();
    let file = SettingsFile::parse(b.clone()).unwrap();
    let computed = Inspector::new(&file).unwrap().checksum().computed;
    // Seven ASCII names A..G sum to 476; all other payload bytes are zero.
    assert_eq!(computed, 0xfb12);
    assert!(!Inspector::new(&file).unwrap().checksum().matches);
    let mut b = b;
    b[0xe8..0xea].copy_from_slice(&computed.to_le_bytes());
    b[0xea] = 255;
    b[0xeb] = 255;
    b[0x7b1e] = 123;
    b[0x7b28] = 234;
    let file = SettingsFile::parse(b.clone()).unwrap();
    assert!(Inspector::new(&file).unwrap().checksum().matches);
    b[0x7b29] = 1;
    let file = SettingsFile::parse(b).unwrap();
    let check = Inspector::new(&file).unwrap().checksum();
    assert_eq!(check.computed, computed.wrapping_add(1));
    assert!(!check.matches);
}
#[test]
fn rejects_other_models_shifted_truncated_and_invalid_name_layouts() {
    for len in [0xa8, 0x95ec, 0x9800, 0x9b7c] {
        let mut b = bytes();
        b.resize(len, 0);
        b[0xa0..0xa4].copy_from_slice(&((len - 0xa8) as u32).to_le_bytes());
        assert!(Inspector::new(&SettingsFile::parse(b).unwrap()).is_err());
    }
    let mut b = bytes();
    b[20..24].copy_from_slice(b"X-T4");
    assert!(Inspector::new(&SettingsFile::parse(b).unwrap()).is_err());
    let mut b = bytes();
    b[0x7dcf..0x7de9].fill(b'A');
    assert!(Inspector::new(&SettingsFile::parse(b).unwrap()).is_err());
    let a = SettingsFile::parse(bytes()).unwrap();
    let mut b = bytes();
    b[0x34] ^= 1;
    let b = SettingsFile::parse(b).unwrap();
    assert!(
        Inspector::new(&a)
            .unwrap()
            .diff(&Inspector::new(&b).unwrap())
            .is_err()
    );
}

#[test]
fn white_balance_preamble_and_body_settings_use_the_selected_slot() {
    let mut b = bytes();
    let anchor = 0x8000;
    b[anchor - 0x74..anchor - 0x72].copy_from_slice(&5250u16.to_le_bytes());
    b[anchor - 0x18] = 10;
    b[anchor + 6] = 7;
    b[anchor + 8] = 12;
    b[anchor + 0x4c] = 21;
    b[anchor + 0x58] = 27;
    b[anchor + 0x5a] = 8;
    b[anchor + 0x110] = 1;
    b[anchor + 0x12e] = 255;
    let file = SettingsFile::parse(b.clone()).unwrap();
    let inspector = Inspector::new(&file).unwrap();
    let slot = inspector.slot(2).unwrap();
    let get = |n| {
        slot.fields
            .iter()
            .find(|f| f.name == n)
            .unwrap()
            .meaning
            .as_deref()
    };
    assert_eq!(get("Color temperature"), Some("5250 K"));
    assert_eq!(get("WB shift red"), Some("+2"));
    assert_eq!(get("WB shift blue"), Some("-3"));
    assert_eq!(get("Monochrome MG"), Some("+9"));
    assert_eq!(get("Monochrome WC"), None);
    assert_eq!(get("Focus points"), Some("425"));
    assert_eq!(get("Shutter type"), None);
    b[anchor - 0x18] = 0;
    let other = SettingsFile::parse(b).unwrap();
    let auto = Inspector::new(&other).unwrap();
    let diff = inspector.diff(&auto).unwrap();
    assert_eq!(diff.len(), 1);
    assert_eq!(diff[0].after.name, "White balance");
    assert!(!auto.slot(2).unwrap().to_string().contains("5250 K"));
}

fn look_bytes() -> Vec<u8> {
    let mut b = bytes();
    for slot in 0..7 {
        let a = 0x7c00 + slot * 0x400;
        for (offset, value) in [
            (0x4c, 1),
            (0x5e, 4),
            (0x5c, 1),
            (0x5f, 7),
            (0x61, 4),
            (0x63, 7),
            (0x65, 4),
            (0x22, 4),
            (0x25, 6),
            (0x69, 2),
            (0x6a, 255),
            (6, 9),
            (8, 9),
            (0x28, 1),
            (0x58, 18),
            (0x5a, 18),
        ] {
            b[a + offset] = value;
        }
    }
    b
}
#[test]
fn semantic_recipe_preserves_half_steps_gates_and_unresolved_values() {
    use fujimod_fuji_ptp::recipe::{Setting::*, Value};
    let mut b = look_bytes();
    let a = 0x7c00;
    b[a - 0x18] = 10;
    b[a - 0x74..a - 0x72].copy_from_slice(&5600u16.to_le_bytes());
    b[a + 6] = 7;
    b[a + 8] = 14;
    let file = SettingsFile::parse(b.clone()).unwrap();
    let look = Inspector::new(&file).unwrap().inspect_look(1).unwrap();
    assert!(look.unresolved.is_empty(), "{:?}", look.unresolved);
    assert_eq!(
        look.recipe.settings[&WhiteBalance],
        Value::Choice("KELVIN".into())
    );
    assert_eq!(look.recipe.settings[&Kelvin], Value::Integer(5600));
    assert_eq!(look.recipe.settings[&WhiteBalanceRed], Value::Integer(2));
    assert_eq!(look.recipe.settings[&WhiteBalanceBlue], Value::Integer(-5));
    assert_eq!(look.recipe.settings[&Highlight], Value::HalfSteps(3));
    assert_eq!(look.recipe.settings[&Grain], Value::Choice("OFF".into()));
    b[a + 0x4c] = 22;
    b[a + 0x5a] = 20;
    b[a + 0x58] = 17;
    b[a + 0x5f] = 255;
    b[a - 0x18] = 0;
    b[a - 0x74] = 0;
    let file = SettingsFile::parse(b.clone()).unwrap();
    let look = Inspector::new(&file).unwrap().inspect_look(1).unwrap();
    assert_eq!(
        look.recipe.settings[&FilmSimulation],
        Value::Choice("ACROS+R".into())
    );
    assert_eq!(look.recipe.settings[&MonochromeWarmCool], Value::Integer(2));
    assert!(!look.recipe.settings.contains_key(&Color));
    assert!(!look.unresolved.contains_key(&Color));
    assert!(!look.recipe.settings.contains_key(&Kelvin));
    b[a - 0x18] = 11;
    b[a + 0x4c] = 255;
    b[a + 0x29] = 2; // invalid quality pair (2,0)
    let file = SettingsFile::parse(b).unwrap();
    let inspector = Inspector::new(&file).unwrap();
    let look = inspector.inspect_look(1).unwrap();
    for setting in [
        WhiteBalance,
        WhiteBalanceRed,
        WhiteBalanceBlue,
        FilmSimulation,
        Color,
        ImageQuality,
        Clarity,
    ] {
        assert!(look.unresolved.contains_key(&setting), "{setting:?}");
        assert!(!look.recipe.settings.contains_key(&setting));
    }
    let c7 = inspector.inspect_look(7).unwrap();
    for setting in [DynamicRangePriority, DynamicRange, Highlight, Shadow] {
        assert!(c7.unresolved.contains_key(&setting));
    }
}
#[test]
fn compound_readouts_reject_mismatches_and_diff_both_bytes() {
    let mut b = look_bytes();
    let a = 0x7c00;
    b[a + 0x29] = 2;
    b[a - 0x4c] = 2;
    b[a + 0x6c] = 0;
    b[a + 0x70] = 1;
    let first = SettingsFile::parse(b.clone()).unwrap();
    let inspector = Inspector::new(&first).unwrap();
    let slot = inspector.slot(1).unwrap();
    assert_eq!(
        slot.fields
            .iter()
            .find(|f| f.name == "Image quality")
            .unwrap()
            .meaning
            .as_deref(),
        Some("FINE+RAW")
    );
    assert_eq!(
        slot.fields
            .iter()
            .find(|f| f.name == "AF mode")
            .unwrap()
            .meaning
            .as_deref(),
        Some("All")
    );
    b[a - 0x4c] = 0;
    b[a + 0x70] = 2;
    let second = SettingsFile::parse(b).unwrap();
    let diff = inspector.diff(&Inspector::new(&second).unwrap()).unwrap();
    assert_eq!(diff.len(), 2);
    assert!(diff.iter().all(|c| c.after.meaning.is_none()));
    assert!(diff.iter().all(|c| c.before.raw != c.after.raw));
}

#[test]
fn active_priority_and_heif_omit_inactive_values_without_decoding_them() {
    use fujimod_fuji_ptp::recipe::Setting::*;
    let mut b = look_bytes();
    let a = 0x7c00;
    b[a + 0x5e] = 2;
    b[a + 0x3b9] = 1;
    b[a + 0x63] = 255;
    b[a + 0x65] = 255;
    b[a + 0x5c] = 255;
    b[a + 0xeb] = 1;
    b[a + 0x25] = 255;
    b[a - 0x18] = 10;
    b[a - 0x74..a - 0x72].copy_from_slice(&1u16.to_le_bytes());
    let file = SettingsFile::parse(b).unwrap();
    let look = Inspector::new(&file).unwrap().inspect_look(1).unwrap();
    for setting in [DynamicRange, Highlight, Shadow, Clarity] {
        assert!(!look.recipe.settings.contains_key(&setting));
        assert!(!look.unresolved.contains_key(&setting));
    }
    assert_eq!(look.unresolved[&Kelvin], [1, 0]);
}
