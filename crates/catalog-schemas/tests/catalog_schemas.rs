use jsonschema::validator_for;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

fn json_files(directory: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(directory).expect("catalog directory") {
        let path = entry.expect("catalog entry").path();
        if path.is_dir() {
            files.extend(json_files(&path));
        } else if path
            .extension()
            .is_some_and(|extension| extension == "json")
            // Block location reports are evidence summaries, not catalog documents.
            && path.file_name().is_none_or(|name| name != "blocks.generated.json")
        {
            files.push(path);
        }
    }
    files.sort();
    files
}

#[test]
fn reference_and_run_configuration_documents_validate_generated_schemas() {
    let package = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let catalog = package.join("../../catalog");
    let schema_root = catalog.join("schemas");

    for (name, generated) in fujimod_catalog_schemas::generated_documents() {
        let path = schema_root.join(name);
        let mut expected = serde_json::to_vec_pretty(&generated).expect("generated schema");
        expected.push(b'\n');
        let actual = fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        assert!(
            actual == expected,
            "{} differs from the Rust source types",
            path.display()
        );
    }

    let mut files = vec![
        catalog.join("firmware-versions.generated.json"),
        catalog.join("generation.generated.json"),
    ];
    for layer in ["soc", "parts", "bodies", "firmware", "progress"] {
        files.extend(json_files(&catalog.join(layer)));
    }
    files.extend(json_files(&package.join("../../configurations/emulator")));

    for path in files {
        if path.file_name().and_then(|name| name.to_str()) == Some("osd-anchors.json") {
            continue;
        }
        let document: Value = serde_json::from_slice(&fs::read(&path).expect("catalog document"))
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let schema_reference = document
            .get("$schema")
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("{}: missing $schema", path.display()));
        let schema_name = schema_reference
            .strip_prefix("https://fujimod.com/schemas/")
            .unwrap_or_else(|| {
                panic!(
                    "{}: schema must use a stable schema identity",
                    path.display()
                )
            });
        assert!(
            schema_name.ends_with(".schema.json") && !schema_name.contains('/'),
            "{}: schema identity is not a named generated schema",
            path.display()
        );
        let schema_path = schema_root.join(schema_name);
        let schema: Value = serde_json::from_slice(
            &fs::read(&schema_path)
                .unwrap_or_else(|error| panic!("{}: {error}", schema_path.display())),
        )
        .unwrap_or_else(|error| panic!("{}: {error}", schema_path.display()));
        let validator = validator_for(&schema)
            .unwrap_or_else(|error| panic!("{}: {error}", schema_path.display()));
        let errors: Vec<_> = validator.iter_errors(&document).collect();
        assert!(
            errors.is_empty(),
            "{}: {}",
            path.display(),
            errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
}

#[test]
fn x_processor_4_restart_document_validates_its_generated_schema() {
    let package = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fixture = package.join("../catalog-restart/tests/fixtures/xp4-wake-deadline.json");
    let document: Value = serde_json::from_slice(
        &fs::read(&fixture).unwrap_or_else(|error| panic!("{}: {error}", fixture.display())),
    )
    .expect("restart fixture");
    assert_eq!(document["schema"], 3);

    let path = package.join("../../catalog/schemas/restart.generated.schema.json");
    let schema: Value = serde_json::from_slice(
        &fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display())),
    )
    .expect("restart schema");
    let validator =
        validator_for(&schema).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let errors: Vec<_> = validator.iter_errors(&document).collect();
    assert!(
        errors.is_empty(),
        "{}: {}",
        fixture.display(),
        errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ")
    );
    assert!(
        serde_json::to_string(&schema)
            .unwrap()
            .contains("xp4-wake-deadline"),
        "the schema names the schema 3 mechanism"
    );
}

#[test]
fn the_restart_schema_rejects_non_numeric_parameter_keys() {
    let package = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fixture = package.join("../catalog-restart/tests/fixtures/xp4-wake-deadline.json");
    let mut document: Value = serde_json::from_slice(
        &fs::read(&fixture).unwrap_or_else(|error| panic!("{}: {error}", fixture.display())),
    )
    .expect("restart fixture");
    document["mechanism"]["queue"]["parameters"] = serde_json::json!({"offset": 0});

    let path = package.join("../../catalog/schemas/restart.generated.schema.json");
    let schema: Value = serde_json::from_slice(
        &fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display())),
    )
    .expect("restart schema");
    let validator =
        validator_for(&schema).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    assert!(
        validator.iter_errors(&document).next().is_some(),
        "{}: a non-numeric payload offset key is rejected",
        fixture.display()
    );
}

#[test]
fn bundled_reference_records_resolve_by_identity() {
    let catalog = fujimod_catalog::ReferenceCatalog::bundled().expect("bundled references");
    for (body, firmware) in [
        ("x100s", "x100s-121"),
        ("x100t", "x100t-111"),
        ("x20", "x20-103"),
        ("x30", "x30-103"),
        ("xe2", "xe2-411"),
        ("xe2s", "xe2s-111"),
        ("xm1", "xm1-150"),
        ("xq", "xq1-121"),
        ("xq", "xq2-101"),
        ("xt1", "xt1-552"),
        ("xt10", "xt10-131"),
    ] {
        catalog
            .resolve(body, firmware)
            .unwrap_or_else(|error| panic!("{body} / {firmware}: {error}"));
    }
}

#[test]
fn xt30_control_records_validate_physical_ownership_and_local_shutter_levels() {
    use fujimod_catalog_controls::{ElectricalInput, FirmwareControlIds, PhysicalControls};
    use std::collections::BTreeSet;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../catalog");
    let read = |path: &str| -> Value {
        serde_json::from_slice(&fs::read(root.join(path)).unwrap()).unwrap()
    };
    let body = read("bodies/xt30/body.json");
    let physical = PhysicalControls::decode_document(
        &read("bodies/xt30/controls.json"),
        "xt30 physical controls",
    )
    .unwrap();
    let ids = FirmwareControlIds::decode_document(
        &read("firmware/xt30/2.01/control-ids.generated.json"),
        "xt30 control IDs",
    )
    .unwrap();
    let connections: BTreeSet<&str> = body["connections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    ids.validate(&physical, &connections).unwrap();
    assert!(body["dram_bytes"].is_null());
    for key in ["S1", "S2", "K_PLAY", "VIEW", "DELETE"] {
        assert!(
            ids.inputs
                .iter()
                .any(|input| input.debug_key.as_deref() == Some(key)
                    && matches!(
                        &input.electrical,
                        Some(ElectricalInput::Gpio {
                            expected_level: false,
                            ..
                        })
                    ))
        );
    }
    let terms = ids
        .inputs
        .iter()
        .find_map(|input| match &input.electrical {
            Some(ElectricalInput::AdcConjunction { terms, .. }) => Some(terms),
            _ => None,
        })
        .expect("focus-stick press conjunction");
    assert_eq!(terms.len(), 2);
    let mut missing = physical.clone();
    missing
        .controls
        .get_mut("focus_stick")
        .unwrap()
        .connection_ids
        .retain(|id| id != &terms[1].connection_id);
    assert!(ids.validate(&missing, &connections).is_err());
}

#[test]
fn xt20_control_links_complete_the_generated_inputs_and_validate() {
    use fujimod_catalog_controls::{
        ElectricalInput, FirmwareControlIds, FirmwareControlLinks, PhysicalControls,
    };
    use std::collections::BTreeSet;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../catalog");
    let read = |path: &str| -> Value {
        serde_json::from_slice(&fs::read(root.join(path)).unwrap()).unwrap()
    };
    let body = read("bodies/xt20/body.json");
    let physical =
        PhysicalControls::decode_document(&read("bodies/xt20/controls.json"), "xt20 controls")
            .unwrap();
    let generated = FirmwareControlIds::decode_document(
        &read("firmware/xt20/2.11/control-ids.generated.json"),
        "xt20 generated control IDs",
    )
    .unwrap();
    let links: FirmwareControlLinks =
        serde_json::from_value(read("firmware/xt20/2.11/control-links.json")).unwrap();
    let selection = fujimod_catalog::ReferenceCatalog::load(&root)
        .unwrap()
        .resolve_firmware("xt20-211")
        .unwrap();
    let loaded =
        FirmwareControlIds::decode_document(selection.control_ids.as_ref().unwrap(), "xt20")
            .unwrap();
    let connections: BTreeSet<&str> = body["connections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    loaded.validate(&physical, &connections).unwrap();

    // Every link lands on its input; the generated file alone leaves it unset.
    let input = |ids: &FirmwareControlIds, id: &str| {
        ids.inputs
            .iter()
            .find(|input| input.id == id)
            .cloned()
            .unwrap()
    };
    for link in &links.inputs {
        let (before, after) = (input(&generated, &link.id), input(&loaded, &link.id));
        if let Some(electrical) = &link.electrical {
            assert_eq!(before.electrical, None, "{}", link.id);
            assert_eq!(after.electrical.as_ref(), Some(electrical), "{}", link.id);
        }
        if let Some(target) = &link.target {
            assert_ne!(&before.target, target, "{}", link.id);
            assert_eq!(&after.target, target, "{}", link.id);
        }
    }

    // The ladder keys, GPIO contacts and dial positions the links supply.
    let connection = |key: &str| {
        let input = loaded
            .inputs
            .iter()
            .find(|input| input.debug_key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key}"));
        match input.electrical.as_ref() {
            Some(
                ElectricalInput::Adc { connection_id, .. }
                | ElectricalInput::Gpio { connection_id, .. }
                | ElectricalInput::GpioContacts { connection_id, .. },
            ) => connection_id.clone(),
            other => panic!("{key}: {other:?}"),
        }
    };
    for (keys, expected) in [
        (
            &["UP", "DOWN", "LEFT", "RIGHT", "EXE_M", "K_Q", "DISP_B"][..],
            "controls-adc-3",
        ),
        (&["DRV-PANO", "DRV-BKT", "DRV-MOV"], "controls-adc-1"),
        (&["S-B", "S-1/125", "S-A"], "controls-adc-6"),
        (&["E-D-3.0", "E-D=0", "E-D=C"], "controls-adc-7"),
        (&["K_PLAY"], "controls-gpio-11-5"),
        (&["DELETE"], "controls-gpio-0-14"),
        (&["VIEW"], "controls-gpio-0-15"),
        (&["S1"], "controls-gpio-0-0"),
        (&["S2"], "controls-gpio-0-1"),
        (
            &["MF_AF_A", "MF_AF_C", "MF_AF_M"],
            "controls-contacts-10-9-10-10",
        ),
    ] {
        for key in keys {
            assert_eq!(connection(key), expected, "{key}");
        }
    }
}

#[test]
fn xs10_control_links_wire_the_menu_controls_and_validate() {
    use fujimod_catalog_controls::{ElectricalInput, FirmwareControlIds, PhysicalControls};
    use std::collections::BTreeSet;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../catalog");
    let read = |path: &str| -> Value {
        serde_json::from_slice(&fs::read(root.join(path)).unwrap()).unwrap()
    };
    let body = read("bodies/xs10/body.json");
    let physical =
        PhysicalControls::decode_document(&read("bodies/xs10/controls.json"), "xs10 controls")
            .unwrap();
    let selection = fujimod_catalog::ReferenceCatalog::load(&root)
        .unwrap()
        .resolve_firmware("xs10-311")
        .unwrap();
    let loaded =
        FirmwareControlIds::decode_document(selection.control_ids.as_ref().unwrap(), "xs10")
            .unwrap();
    let connections: BTreeSet<&str> = body["connections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    loaded.validate(&physical, &connections).unwrap();

    // The keys a menu walk needs each reach the connection their scanner row reads.
    let connection = |key: &str| -> String {
        let inputs: Vec<_> = loaded
            .inputs
            .iter()
            .filter(|input| input.debug_key.as_deref() == Some(key))
            .filter_map(|input| match &input.electrical {
                Some(ElectricalInput::Gpio { connection_id, .. })
                | Some(ElectricalInput::Adc { connection_id, .. }) => Some(connection_id.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(inputs.len(), 1, "{key}");
        inputs[0].clone()
    };
    for (keys, expected) in [
        (&["S1"][..], "controls-gpio-0-0"),
        (&["S2"], "controls-gpio-0-1"),
        (&["EXE_M", "DISP_B"], "controls-adc-5"),
        (&["8DIR_U", "8DIR_D", "8DIR_L", "8DIR_R"], "controls-adc-9"),
        (&["K_PLAY"], "controls-gpio-8-6"),
        (&["DRIVE"], "controls-gpio-8-5"),
        (&["K_Q"], "controls-gpio-0-13"),
    ] {
        for key in keys {
            assert_eq!(connection(key), expected, "{key}");
        }
    }
}

#[test]
fn firmware_versions_load_without_execution_profiles_and_agree_with_located_bulk_identities() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../catalog");
    let disk = fujimod_catalog::ReferenceCatalog::load(&root).unwrap();
    let bundled = fujimod_catalog::ReferenceCatalog::bundled().unwrap();
    assert_eq!(disk.firmware_versions(), bundled.firmware_versions());
    assert!(
        bundled
            .firmware_versions()
            .iter()
            .any(|v| v.firmware_id == "xh1-215")
    );
    for version in bundled.firmware_versions() {
        if let Some(firmware) = bundled.firmware(&version.firmware_id) {
            assert_eq!(version.version, firmware.version);
            assert_eq!(
                version.update_sha256,
                firmware.update.as_ref().unwrap().sha256
            );
            if let Some(bulk) = bundled.resolve_firmware(&version.firmware_id).unwrap().bulk {
                assert_eq!(version.product, bulk.product);
                assert_eq!(version.internal_version, bulk.internal_version);
            }
        }
    }
}

#[test]
fn controls_only_directories_validate_without_hardware_records() {
    let package = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source = package.join("../../catalog/bodies/xa10/controls.json");
    let document: Value = serde_json::from_slice(&fs::read(source).unwrap()).unwrap();
    let root = std::env::temp_dir().join(format!(
        "catalog-manual-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let directory = root.join("bodies/xa10");
    fs::create_dir_all(&directory).unwrap();
    let path = directory.join("controls.json");
    fs::write(&path, serde_json::to_vec(&document).unwrap()).unwrap();
    let catalog = fujimod_catalog::ReferenceCatalog::load(&root).unwrap();
    assert!(catalog.body("xa10").is_none());
    let controls = fujimod_catalog_controls::PhysicalControls::decode_document(
        &serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap(),
        "xa10",
    )
    .unwrap();
    assert_eq!(controls.analog_levels, None);
    assert!(
        controls
            .controls
            .values()
            .all(|control| !control.mechanical)
    );
    assert!(controls.controls["shutter_button"].pushable);
    for kind in ["connection", "binding", "manual"] {
        let mut invalid = document.clone();
        match kind {
            "connection" => {
                invalid["controls"]["shutter_button"]["connection_ids"] =
                    serde_json::json!(["absent"])
            }
            "binding" => {
                invalid["controls"]["shutter_button"]["behavior"]["stages"]["half_press"] =
                    serde_json::json!([{"kind":"debug_key","name":"UNLOCATED"}])
            }
            _ => invalid["manual"]["pages"] = serde_json::json!([]),
        }
        fs::write(&path, serde_json::to_vec(&invalid).unwrap()).unwrap();
        if kind == "manual" {
            let controls = fujimod_catalog_controls::PhysicalControls::decode_document(
                &invalid,
                &path.display().to_string(),
            )
            .unwrap();
            assert!(controls.validate().is_err(), "{kind}");
        } else {
            assert!(
                fujimod_catalog::ReferenceCatalog::load(&root).is_err(),
                "{kind}"
            );
        }
    }
    fs::remove_dir_all(root).unwrap();
}
