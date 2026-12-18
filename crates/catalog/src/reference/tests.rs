use super::validate_id;

#[test]
fn bundles_the_xp4_boot_rom_nand_record_for_every_body_that_uses_it() {
    let catalog = super::ReferenceCatalog::bundled().unwrap();
    let record = catalog
        .nand_boot_rom("2a8b69986dd3fad0b73808c44e0834fa95c7b4e4f84e6c8664d4b0a82f7b24a4")
        .expect("the XP4 boot ROM NAND record is bundled");
    assert_eq!(record.controller_block_id, "nand-controller");
    assert_eq!(
        record
            .source_mode(5)
            .map(|mode| (mode.ecc_mode, mode.address_cycles)),
        Some((1, 4))
    );
    assert_eq!(
        record
            .source_mode(6)
            .map(|mode| (mode.ecc_mode, mode.address_cycles)),
        Some((1, 5))
    );
    assert_eq!(
        record
            .source_mode(7)
            .map(|mode| (mode.ecc_mode, mode.address_cycles)),
        Some((2, 4))
    );
    assert_eq!(
        record
            .source_mode(8)
            .map(|mode| (mode.ecc_mode, mode.address_cycles)),
        Some((2, 5))
    );
    assert_eq!((record.header.block, record.header.page), (0, 0));
    assert_eq!(record.program.first_page, 1);
}

#[test]
fn stable_identities_are_bounded_and_not_paths() {
    for identity in ["x70", "x70-110", "exr2.core0", "display_01"] {
        assert!(validate_id(identity).is_ok(), "{identity}");
    }
    for identity in ["", ".", "..", "../x70", "/x70", "x70/1.10", "bad id"] {
        assert!(validate_id(identity).is_err(), "{identity}");
    }
}

#[test]
fn control_links_fill_unset_facts_and_refuse_generated_ones() {
    use serde_json::json;
    use std::collections::BTreeMap;
    let generated = || {
        BTreeMap::from([(
            "firmware".to_owned(),
            json!({"inputs": [
                {"id": "row-1", "target": {"kind": "unclaimed"}, "electrical": null},
                {"id": "row-2", "target": {"kind": "unclaimed"},
                 "electrical": {"kind": "gpio", "connection_id": "pin"}}
            ]}),
        )])
    };
    let apply = |ids: &mut BTreeMap<String, serde_json::Value>, inputs| {
        super::apply_control_links(ids, "firmware", &json!({"id": "links", "inputs": inputs}))
    };
    let shutter = json!({"kind": "control", "control_id": "shutter_button"});
    let contact = json!({"kind": "gpio", "connection_id": "contact"});

    let mut ids = generated();
    apply(
        &mut ids,
        json!([{"id": "row-1", "target": shutter, "electrical": contact, "basis": "b"}]),
    )
    .unwrap();
    assert_eq!(ids["firmware"]["inputs"][0]["target"], shutter);
    assert_eq!(ids["firmware"]["inputs"][0]["electrical"], contact);

    for (inputs, refusal) in [
        (
            json!([{"id": "row-2", "electrical": contact, "basis": "b"}]),
            "already set",
        ),
        (
            json!([{"id": "row-1", "target": {"kind": "unclaimed"}, "basis": "b"}]),
            "already do",
        ),
        (
            json!([{"id": "row-9", "electrical": contact, "basis": "b"}]),
            "do not locate",
        ),
        (json!([{"id": "row-1", "basis": "b"}]), "link nothing"),
        (
            json!([
                {"id": "row-1", "electrical": contact, "basis": "b"},
                {"id": "row-1", "target": shutter, "basis": "b"}
            ]),
            "twice",
        ),
    ] {
        let error = apply(&mut generated(), inputs).unwrap_err();
        assert!(error.contains(refusal), "{error}");
    }
    let error = super::apply_control_links(
        &mut generated(),
        "other",
        &json!({"id": "links", "inputs": []}),
    )
    .unwrap_err();
    assert!(error.contains("no generated control IDs"), "{error}");
}

#[test]
fn bundles_the_card_bridge_program_only_for_the_body_with_a_card_bridge() {
    let catalog = super::ReferenceCatalog::bundled().unwrap();
    let program = catalog
        .nand_boot("xt1-552")
        .and_then(|boot| boot.card_bridge_program.as_ref())
        .expect("the X-T1 NAND bootloader records its card bridge program");
    assert_eq!(
        (program.block, program.block_offset, program.source_bytes),
        (24, 0xc000, 0x8000)
    );
    assert_eq!(
        (program.skip, program.bytes, program.mask),
        (19284, 0x6200, 0)
    );
    assert!(
        catalog
            .nand_boot_profiles()
            .filter(|boot| boot.firmware_id != "xt1-552")
            .all(|boot| boot.card_bridge_program.is_none())
    );
}
