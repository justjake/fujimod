//! The XP4 RECC engine's opt-in development (X-T3 5.11: page 0xfff82000,
//! interrupt 129): the `raw` wiring is admitted on RECC alone and checked,
//! and so is `firmware_color`, on a RECC with `raw`, and
//! `firmware_white_balance`, `firmware_luma_bands`,
//! `firmware_chroma_matrix`, `firmware_brightness_gain` and `firmware_lut3d`, on a RECC with
//! `firmware_color`.
use crate::support;
use fujimod_emulator_xp4_board::Definition;
use serde_json::{Value, json};

const RECC: u32 = 0xfff8_2000;

fn input(engine: &str, extra: Value) -> Value {
    let mut wiring = json!({"engine": engine, "base": RECC, "irq": 129, "run_ticks": 8});
    for (k, v) in extra.as_object().unwrap() {
        wiring[k] = v.clone();
    }
    json!({"ram_size": 65536, "cores": 1, "discovery": false, "cbar": 0x2000_0000_u32,
        "initial_registers": [[["Pc", 0x1000]]], "still_engines": [wiring]})
}

fn session(value: Value) -> Result<support::Board, String> {
    let definition: Definition = serde_json::from_value(value).map_err(|e| e.to_string())?;
    support::open(definition)
}

#[test]
fn only_recc_develops_and_only_from_a_valid_raw() {
    let raw = json!({"address": 0x473d_8fd0_u32, "pitch": 0x31e0, "site": [5, 1]});
    session(input("recc", json!({}))).unwrap();
    session(input("recc", json!({ "raw": raw }))).unwrap();
    let error = session(input("recc", json!({"compute": true})))
        .err()
        .unwrap();
    assert!(error.contains("develops from a declared RAW"), "{error}");
    for engine in ["iifp", "resz", "reszl", "mix", "retch"] {
        let error = session(input(engine, json!({ "raw": raw }))).err().unwrap();
        assert!(error.contains("does not develop"), "{engine}: {error}");
    }
    for invalid in [
        json!({"address": 0, "pitch": 0x31e0, "site": [6, 1]}),
        json!({"address": 0, "pitch": 7, "site": [5, 1]}),
    ] {
        let error = session(input("recc", json!({ "raw": invalid })))
            .err()
            .unwrap();
        assert!(error.contains("Invalid xp4-still-recc RAW"), "{error}");
    }
    let mut extra = raw.clone();
    extra["phase"] = json!([0, 0]);
    assert!(session(input("recc", json!({ "raw": extra }))).is_err());
}

#[test]
fn the_firmware_color_is_admitted_on_a_developing_recc_alone() {
    let raw = json!({"address": 0x473d_8fd0_u32, "pitch": 0x31e0, "site": [5, 1]});
    session(input("recc", json!({"raw": raw, "firmware_color": true}))).unwrap();
    let error = session(input("recc", json!({"firmware_color": true})))
        .err()
        .unwrap();
    assert!(error.contains("needs a declared RAW"), "{error}");
    let error = session(input("resz", json!({"firmware_color": true})))
        .err()
        .unwrap();
    assert!(error.contains("needs a declared RAW"), "{error}");
}

#[test]
fn the_firmware_white_balance_needs_the_firmware_color_and_a_nonzero_reference() {
    let raw = json!({"address": 0x473d_8fd0_u32, "pitch": 0x31e0, "site": [5, 1]});
    let reference = json!([9149, 4822, 9309]);
    session(input(
        "recc",
        json!({"raw": raw, "firmware_color": true, "firmware_white_balance": reference}),
    ))
    .unwrap();
    let error = session(input(
        "recc",
        json!({"raw": raw, "firmware_white_balance": reference}),
    ))
    .err()
    .unwrap();
    assert!(error.contains("needs the firmware color"), "{error}");
    let error = session(input(
        "recc",
        json!({"raw": raw, "firmware_color": true, "firmware_white_balance": [9149, 0, 9309]}),
    ))
    .err()
    .unwrap();
    assert!(error.contains("is zero"), "{error}");
}

#[test]
fn the_firmware_luma_bands_need_the_firmware_color() {
    let raw = json!({"address": 0x473d_8fd0_u32, "pitch": 0x31e0, "site": [5, 1]});
    session(input(
        "recc",
        json!({"raw": raw, "firmware_color": true, "firmware_luma_bands": true}),
    ))
    .unwrap();
    let error = session(input(
        "recc",
        json!({"raw": raw, "firmware_luma_bands": true}),
    ))
    .err()
    .unwrap();
    assert!(error.contains("need the firmware color"), "{error}");
}

#[test]
fn the_firmware_chroma_matrix_needs_the_firmware_color() {
    let raw = json!({"address": 0x473d_8fd0_u32, "pitch": 0x31e0, "site": [5, 1]});
    session(input(
        "recc",
        json!({"raw": raw, "firmware_color": true, "firmware_chroma_matrix": true}),
    ))
    .unwrap();
    let error = session(input(
        "recc",
        json!({"raw": raw, "firmware_chroma_matrix": true}),
    ))
    .err()
    .unwrap();
    assert!(error.contains("needs the firmware color"), "{error}");
}

#[test]
fn the_firmware_brightness_gain_needs_the_firmware_color() {
    let raw = json!({"address": 0x473d_8fd0_u32, "pitch": 0x31e0, "site": [5, 1]});
    session(input(
        "recc",
        json!({"raw": raw, "firmware_color": true, "firmware_brightness_gain": true}),
    ))
    .unwrap();
    let error = session(input(
        "recc",
        json!({"raw": raw, "firmware_brightness_gain": true}),
    ))
    .err()
    .unwrap();
    assert!(error.contains("needs the firmware color"), "{error}");
}

#[test]
fn the_firmware_lut3d_needs_the_firmware_color_and_owns_the_lut_unit_pages() {
    let raw = json!({"address": 0x473d_8fd0_u32, "pitch": 0x31e0, "site": [5, 1]});
    let lut = json!({"raw": raw, "firmware_color": true, "firmware_lut3d": true});
    session(input("recc", lut.clone())).unwrap();
    let error = session(input("recc", json!({"raw": raw, "firmware_lut3d": true})))
        .err()
        .unwrap();
    assert!(error.contains("needs the firmware color"), "{error}");
    // The LUT unit's control page (0xfff98000) and table (0xfff90000) are
    // RECC's: a register block there overlaps it, and only with the option.
    for base in [0xfff9_8000_u32, 0xfff9_0000, 0xfff9_7000] {
        let mut value = input("recc", lut.clone());
        value["xpp_register_blocks"] =
            json!([{"base": base, "size": 0x1000, "idle": [], "fixed": [], "commands": []}]);
        let error = session(value).err().unwrap();
        assert!(error.contains("overlaps"), "{base:#x}: {error}");
        let mut value = input("recc", json!({"raw": raw, "firmware_color": true}));
        value["xpp_register_blocks"] =
            json!([{"base": base, "size": 0x1000, "idle": [], "fixed": [], "commands": []}]);
        session(value).unwrap();
    }
}
