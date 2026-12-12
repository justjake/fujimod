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
