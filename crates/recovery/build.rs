use std::{
    env, fs,
    path::{Path, PathBuf},
};
fn main() {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let path = root.join("../../catalog/recovery/recipes.generated.json");
    println!("cargo:rerun-if-changed={}", path.display());
    let bytes = fs::read(&path).expect("bundled recovery recipes");
    fs::write(out.join("recipes.generated.json"), bytes).unwrap();
    sd_boot_v2_facts(&root, &out);

    // The XP5 SD loaders are prebuilt binary assets; their layouts become constants. The default
    // build is the card-resident loader; the internal-flash build serves a startup that keeps
    // the installed flash attached. The compact builds fit the X-E5 and
    // X-M5 extensions; the X-M5 one also reads a sparse image through its segment table.
    loader(
        &root,
        &out,
        "sd-boot-v1-xp5-loader",
        "xp5_sd_loader.rs",
        &[],
    );
    // X-H2 boot-speed build: the default build plus the speed options (speed.h), selected
    // only by `fujimod-sd-card ... --speed-loader`; off unless a post-processor sets them.
    loader(
        &root,
        &out,
        "sd-boot-v1-xp5-speed-loader",
        "xp5_speed_loader.rs",
        &["setup_sd_speed"],
    );
    loader(
        &root,
        &out,
        "sd-boot-v1-xp5-xe5-loader",
        "xp5_xe5_loader.rs",
        &[],
    );
    loader(
        &root,
        &out,
        "sd-boot-v1-xp5-xm5-loader",
        "xp5_xm5_loader.rs",
        &["setup_sd_segments"],
    );
    loader(
        &root,
        &out,
        "sd-boot-v1-xp5-internal-flash-loader",
        "xp5_internal_flash_loader.rs",
        &["setup_sd_internal_flash"],
    );
}

/// Every catalogued XP5 SD boot v2 document, as one array.
fn sd_boot_v2_facts(root: &Path, out: &Path) {
    let catalog = root.join("../../catalog/firmware");
    println!("cargo:rerun-if-changed={}", catalog.display());
    let directories = |path: &Path| {
        let mut found: Vec<PathBuf> = fs::read_dir(path)
            .expect("catalog firmware directory")
            .map(|entry| entry.expect("catalog entry").path())
            .filter(|path| path.is_dir())
            .collect();
        found.sort();
        found
    };
    let documents: Vec<String> = directories(&catalog)
        .iter()
        .flat_map(|body| directories(body))
        .map(|version| version.join("sd-boot-v2.generated.json"))
        .filter(|path| path.is_file())
        .map(|path| {
            println!("cargo:rerun-if-changed={}", path.display());
            fs::read_to_string(path).expect("SD boot v2 facts")
        })
        .collect();
    let text = format!("[{}]", documents.join(","));
    fs::write(out.join("sd-boot-v2.generated.json"), text).unwrap();
}

fn loader(root: &Path, out: &Path, stem: &str, output: &str, extra_symbols: &[&str]) {
    let image = root.join(format!("assets/{stem}.generated.bin"));
    let layout = root.join(format!("assets/{stem}.generated.json"));
    println!("cargo:rerun-if-changed={}", image.display());
    println!("cargo:rerun-if-changed={}", layout.display());
    let layout: serde_json::Value =
        serde_json::from_slice(&fs::read(&layout).expect("XP5 SD loader layout")).unwrap();
    assert_eq!(layout["schema"], 1, "XP5 SD loader layout schema");
    let image_bytes = fs::metadata(&image).expect("XP5 SD loader image").len();
    assert_eq!(
        layout["image_bytes"].as_u64(),
        Some(image_bytes),
        "XP5 SD loader image size"
    );
    let mut rust = format!(
        "pub const IMAGE: &[u8] = include_bytes!({:?});
pub const PRELUDE_STACK_MAX: usize = {};
",
        image.display().to_string(),
        layout["prelude_stack_max"].as_u64().unwrap()
    );
    let symbols = layout["symbols"].as_object().unwrap();
    let request = symbols["setup_sd_request"].as_u64().unwrap() as usize;
    let bytes = fs::read(&image).expect("XP5 SD loader image");
    let abi = u64::from_le_bytes(bytes[request..request + 8].try_into().unwrap());
    let variant = match abi {
        1 => "Sequential",
        3 => "ZeroRuns",
        _ => panic!("Unsupported XP5 SD request ABI {abi} in {stem}"),
    };
    rust += &format!(
        "pub(super) const REQUEST_ABI: super::RequestAbi = super::RequestAbi::{variant};\n"
    );
    const BOARD_HEADER_BYTES: usize = 16;
    const BOARD_FULL_BYTES: usize = BOARD_HEADER_BYTES + 48 * 24;
    let board = symbols["setup_sd_board"].as_u64().unwrap() as usize;
    let board_end = symbols
        .values()
        .map(|offset| offset.as_u64().unwrap() as usize)
        .filter(|&offset| offset > board)
        .min()
        .unwrap_or(image_bytes as usize);
    let board_span = board_end - board;
    let has_board_init = symbols.contains_key("setup_sd_board_initialize");
    // A loader built with a smaller operation table declares its capacity.
    let declared = layout
        .get("board_operations")
        .map(|value| value.as_u64().expect("XP5 SD board operation count") as usize);
    let board_layout = if let Some(operations) = declared {
        assert!(
            operations == 32 && board_span >= BOARD_HEADER_BYTES + operations * 24,
            "Unsupported XP5 SD board table of {operations} operations in {stem}"
        );
        "With32Operations"
    } else if board_span >= BOARD_FULL_BYTES {
        "WithOperations"
    } else if !has_board_init && board_span == BOARD_HEADER_BYTES {
        "HostOnly"
    } else {
        panic!(
            "Unsupported XP5 SD board table span {board_span} (has_board_init={has_board_init}) in {stem}"
        );
    };
    rust += &format!(
        "pub(super) const BOARD_LAYOUT: super::BoardLayout = super::BoardLayout::{board_layout};\n"
    );
    for symbol in extra_symbols {
        assert!(
            symbols.contains_key(*symbol),
            "XP5 SD loader lacks {symbol}"
        );
    }
    for (name, offset) in symbols {
        rust += &format!(
            "pub const {}: usize = {:#x};
",
            name.to_uppercase(),
            offset.as_u64().unwrap()
        );
    }
    rust += "pub const EXTERNALS: &[(usize, u32, &str)] = &[
";
    for external in layout["externals"].as_array().unwrap() {
        rust += &format!(
            "    ({:#x}, {}, {:?}),
",
            external["offset"].as_u64().unwrap(),
            external["kind"].as_u64().unwrap(),
            external["symbol"].as_str().unwrap()
        );
    }
    rust += "];
";
    fs::write(out.join(output), rust).unwrap();
}
