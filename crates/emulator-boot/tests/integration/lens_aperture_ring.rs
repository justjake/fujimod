use fujimod_emulator_exr2_plan::{Plan, RefuseAdapters};
use serde_json::json;

#[test]
fn xe2s_boot_panel_turns_the_mounted_lens_aperture_ring() {
    let mut definition = fujimod_emulator_boot::prepare("xe2s-111", &[])
        .unwrap()
        .to_json();
    let directory = std::env::temp_dir().join(format!(
        "fujimod-xe2s-lens-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join("identification.bin"),
        (0..128).map(|byte| byte as u8).collect::<Vec<_>>(),
    )
    .unwrap();
    let lens = directory.join("xf23.json");
    std::fs::write(
        &lens,
        serde_json::to_vec(&json!({
            "identification": "identification.bin",
            "link": {
                "peer_parameters": 0xb801,
                "parameters": 0xb801,
                "status": 0,
                "aperture_ring": 0,
                "focus_ring": 0xffff,
                "detail_status": 0
            },
            "startup_ticks": 100
        }))
        .unwrap(),
    )
    .unwrap();
    let nodes = definition["devices"]["nodes"].as_array_mut().unwrap();
    let mount = nodes
        .iter_mut()
        .find(|node| node["model"]["kind"] == "x-mount-lens")
        .expect("X-E2S X-mount lens node");
    mount["model"]["lens"] = json!(lens.to_str().unwrap());

    let selection = fujimod_catalog::reference::ReferenceCatalog::bundled()
        .unwrap()
        .resolve_firmware("xe2s-111")
        .unwrap();
    let located = fujimod_catalog_wiring::locate(&selection).unwrap();
    let controls =
        fujimod_emulator_controls::compile(&located, &definition, None, 12_000_000).unwrap();
    let panel =
        fujimod_emulator_devices::parts::switch_panel::SwitchPanel::new(controls.wiring).unwrap();

    // Only the nodes the lens needs are built; the real X-E2S plan consolidates
    // the lens node into its DMA controller.
    let mut lens_document = definition["devices"].clone();
    lens_document["nodes"]
        .as_array_mut()
        .unwrap()
        .retain(|node| {
            ["irq0", "irq1", "serial_gpio", "pulse", "lens"]
                .contains(&node["name"].as_str().unwrap_or_default())
        });
    fujimod_emulator_exr2_board::register_board_builder();
    fujimod_emulator_models::register();
    let mut built = Plan::parse(&serde_json::to_vec(&lens_document).unwrap())
        .unwrap()
        .build(
            fujimod_emulator_exr2_resources::Resources::default(),
            0,
            &mut RefuseAdapters,
        )
        .unwrap();
    let lens = built.node_ids["lens"];
    let next = panel.transition("aperture_ring", "2.8").unwrap();
    let mut moved = false;
    for signal in next.signals().unwrap() {
        match signal {
            fujimod_emulator_devices::parts::switch_panel::Signal::LensApertureRing {
                node,
                value,
            } => {
                assert_eq!(node, "lens");
                moved = true;
                built.graph.nodes[lens]
                    .device
                    .lens_aperture_ring_mut()
                    .expect("the DMA controller delegates to its mounted lens")
                    .set_aperture_ring(value)
                    .unwrap();
            }
            _ => {}
        }
    }
    assert!(moved);
    assert_eq!(
        built.graph.nodes[lens]
            .device
            .lens_aperture_ring()
            .unwrap()
            .aperture_ring()
            .unwrap(),
        7
    );
    std::fs::remove_dir_all(directory).unwrap();
}
