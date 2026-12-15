use fujimod_fuji_ptp::{
    recipe::{Recipe, Setting, Value},
    settings::*,
};
use fujimod_ptp::{self as ptp, DeviceInfo};
use std::collections::BTreeMap;
fn info() -> DeviceInfo {
    DeviceInfo {
        standard_version: 100,
        vendor_extension_id: 0,
        vendor_extension_version: 0,
        vendor_extension_description: String::new(),
        functional_mode: 0,
        operations: vec![ptp::GET_DEVICE_PROP_VALUE, ptp::SET_DEVICE_PROP_VALUE],
        events: vec![],
        properties: [vec![0xd16e], (0xd18c..=0xd1a5).collect()].concat(),
        capture_formats: vec![],
        image_formats: vec![],
        manufacturer: "FUJIFILM".into(),
        model: "X-S20".into(),
        device_version: "synthetic-firmware".into(),
        serial_number: "synthetic".into(),
    }
}
#[test]
fn snapshot_requires_explicit_advertisements_and_keeps_identity() {
    let i = info();
    let caps = Capabilities::xs20_bank_snapshot(&i).unwrap();
    assert_eq!(caps.slots, 4);
    assert_eq!(caps.selector, Some(0xd18c));
    assert_eq!(caps.required_usb_mode, 6);
    assert_eq!(caps.identity.firmware, i.device_version);
    assert_eq!(caps.properties.len(), 22);
    assert!(!caps.properties.contains_key(&Setting::SmoothSkin));
    assert!(
        caps.properties
            .values()
            .all(|p| p.values.is_empty() && p.live_code.is_none())
    );
    assert!(caps.write_order.is_empty());
    assert!(caps.qualification.is_empty());
    assert!(Capabilities::documented(caps.identity.clone()).is_err());
    let mut i = i;
    i.properties = vec![0xd16e, 0xd18c, 0xd199];
    let caps = Capabilities::xs20_bank_snapshot(&i).unwrap();
    assert_eq!(caps.properties.len(), 1);
    assert_eq!(
        caps.properties[&Setting::WhiteBalance].slot_code,
        Some(0xd199)
    );
    for missing in [0xd16e, 0xd18c, 0xd199] {
        let mut i = i.clone();
        i.properties.retain(|code| *code != missing);
        assert!(Capabilities::xs20_bank_snapshot(&i).is_err());
    }
    let mut wrong = info();
    wrong.model = "X-S10".into();
    assert!(Capabilities::xs20_bank_snapshot(&wrong).is_err());
    let mut wrong = info();
    wrong.operations.clear();
    assert!(Capabilities::xs20_bank_snapshot(&wrong).is_err());
}
#[test]
fn raw_unknowns_are_retained_without_a_writable_fallback() {
    let caps = Capabilities::xs20_bank_snapshot(&info()).unwrap();
    let raw = vec![0x34, 0x12, 0, 0];
    let snapshot = Snapshot {
        identity: caps.identity.clone(),
        target: Target::Slot(4),
        values: BTreeMap::from([(Setting::WhiteBalance, raw.clone())]),
    };
    assert_eq!(snapshot.values[&Setting::WhiteBalance], raw);
    assert!(snapshot.recipe(&caps).settings.is_empty());
    let desired = Recipe {
        name: String::new(),
        settings: BTreeMap::from([(Setting::WhiteBalance, Value::Choice("AUTO".into()))]),
    };
    assert!(plan(&caps, &snapshot, &desired).is_err());
}
