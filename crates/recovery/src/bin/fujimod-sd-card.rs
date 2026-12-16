//! Offline construction and catalog inspection. No device access.
use fujimod_recovery::ram_patch::RamPatches;
use fujimod_recovery::{Recipe, StartupOptions, StartupStop, availability};
use std::{env, fs, path::PathBuf};
fn construction_args(
    args: &[String],
    allow_hold: bool,
) -> Result<(&str, &str, &str, StartupOptions), Box<dyn std::error::Error>> {
    let mut positional = Vec::new();
    let mut hold = None;
    let mut units = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--success-hold-seconds" {
            if !allow_hold {
                return Err(
                    "--success-hold-seconds requires sd-boot-v1-startup or sd-boot-v1-stage-one"
                        .into(),
                );
            }
            if hold.is_some() {
                return Err("--success-hold-seconds was specified twice".into());
            }
            let value = args.next().ok_or("Missing --success-hold-seconds value")?;
            hold =
                Some(value.parse::<u32>().map_err(
                    |_| "--success-hold-seconds requires a non-negative 32-bit integer",
                )?);
        } else if arg == "--success-hold-units" {
            if !allow_hold {
                return Err(
                    "--success-hold-units requires sd-boot-v1-startup or sd-boot-v1-stage-one"
                        .into(),
                );
            }
            if units.is_some() {
                return Err("--success-hold-units was specified twice".into());
            }
            let value = args.next().ok_or("Missing --success-hold-units value")?;
            units = Some(
                value
                    .parse::<u64>()
                    .map_err(|_| "--success-hold-units requires a non-negative 64-bit integer")?,
            );
        } else if arg.starts_with("--") {
            return Err(format!("Unknown construction option: {arg}").into());
        } else {
            positional.push(arg.as_str());
        }
    }
    if positional.len() != 3 {
        return Err("Expected FIRMWARE DAT NEW_DIRECTORY".into());
    }
    if hold.is_some() && units.is_some() {
        return Err(
            "--success-hold-seconds and --success-hold-units are mutually exclusive".into(),
        );
    }
    Ok((
        positional[0],
        positional[1],
        positional[2],
        StartupOptions {
            success_hold_seconds: hold.unwrap_or(0),
            success_hold_units: units,
            ..StartupOptions::default()
        },
    ))
}

/// Remove `--fallback-wait-seconds N` from the arguments (only `sd-boot-v1-ram-startup` takes it).
fn take_fallback_wait(
    args: &mut Vec<String>,
    allowed: bool,
) -> Result<Option<u32>, Box<dyn std::error::Error>> {
    let Some(at) = args.iter().position(|arg| arg == "--fallback-wait-seconds") else {
        return Ok(None);
    };
    if !allowed {
        return Err("--fallback-wait-seconds requires sd-boot-v1-ram-startup".into());
    }
    let value = args
        .get(at + 1)
        .ok_or("Missing --fallback-wait-seconds value")?
        .parse::<u32>()
        .map_err(|_| "--fallback-wait-seconds requires a non-negative 32-bit integer")?;
    args.drain(at..=at + 1);
    if args.iter().any(|arg| arg == "--fallback-wait-seconds") {
        return Err("--fallback-wait-seconds was specified twice".into());
    }
    Ok(Some(value))
}

/// Remove `--ram-overlay FILE` from the arguments (only the startup commands take it).
fn take_ram_overlay(
    args: &mut Vec<String>,
    allowed: bool,
) -> Result<Option<PathBuf>, Box<dyn std::error::Error>> {
    let Some(at) = args.iter().position(|arg| arg == "--ram-overlay") else {
        return Ok(None);
    };
    if !allowed {
        return Err("--ram-overlay requires sd-boot-v1-startup or sd-boot-v1-ram-startup".into());
    }
    let value = args
        .get(at + 1)
        .ok_or("Missing --ram-overlay value")?
        .clone();
    args.drain(at..=at + 1);
    if args.iter().any(|arg| arg == "--ram-overlay") {
        return Err("--ram-overlay was specified twice".into());
    }
    Ok(Some(PathBuf::from(value)))
}

/// Remove `--card-end ADDRESS` (hex with 0x, or decimal) from the arguments (only
/// `sd-boot-v1-startup` takes it): the card's RAM image ends there, for a stock-selector recipe
/// whose firmware loads the sections above from the installed flash.
fn take_card_end(
    args: &mut Vec<String>,
    allowed: bool,
) -> Result<Option<usize>, Box<dyn std::error::Error>> {
    let Some(at) = args.iter().position(|arg| arg == "--card-end") else {
        return Ok(None);
    };
    if !allowed {
        return Err("--card-end requires sd-boot-v1-startup".into());
    }
    let value = args.get(at + 1).ok_or("Missing --card-end value")?.clone();
    args.drain(at..=at + 1);
    if args.iter().any(|arg| arg == "--card-end") {
        return Err("--card-end was specified twice".into());
    }
    let end = match value.strip_prefix("0x") {
        Some(hex) => usize::from_str_radix(hex, 16),
        None => value.parse(),
    }
    .map_err(|_| "--card-end requires an address")?;
    Ok(Some(end))
}

/// Remove `--transfer-clock-divider N` from the arguments (only `sd-boot-v1-startup` takes it):
/// the SD clock divider the loader reads the card with, for a stock-selector recipe, in place of
/// the recipe's. 1 is the loader's own divider.
fn take_transfer_clock_divider(
    args: &mut Vec<String>,
    allowed: bool,
) -> Result<Option<u8>, Box<dyn std::error::Error>> {
    let flag = "--transfer-clock-divider";
    let Some(at) = args.iter().position(|arg| arg == flag) else {
        return Ok(None);
    };
    if !allowed {
        return Err("--transfer-clock-divider requires sd-boot-v1-startup".into());
    }
    let value = args
        .get(at + 1)
        .ok_or("Missing --transfer-clock-divider value")?
        .clone();
    args.drain(at..=at + 1);
    if args.iter().any(|arg| arg == flag) {
        return Err("--transfer-clock-divider was specified twice".into());
    }
    let divider: u8 = value
        .parse()
        .map_err(|_| "--transfer-clock-divider requires a power of two from 1 to 128")?;
    Ok(Some(divider))
}

/// Remove `--ram-patches FILE` from the arguments (only `sd-boot-v1-startup` takes it).
fn take_ram_patches(
    args: &mut Vec<String>,
    allowed: bool,
) -> Result<Option<PathBuf>, Box<dyn std::error::Error>> {
    let Some(at) = args.iter().position(|arg| arg == "--ram-patches") else {
        return Ok(None);
    };
    if !allowed {
        return Err("--ram-patches requires sd-boot-v1-startup".into());
    }
    let value = args
        .get(at + 1)
        .ok_or("Missing --ram-patches file")?
        .clone();
    args.drain(at..=at + 1);
    if args.iter().any(|arg| arg == "--ram-patches") {
        return Err("--ram-patches was specified twice".into());
    }
    Ok(Some(PathBuf::from(value)))
}

fn take_device_selector(
    args: &mut Vec<String>,
    command: &str,
) -> Result<Option<u8>, Box<dyn std::error::Error>> {
    let flag = "--device-selector";
    let Some(at) = args.iter().position(|arg| arg == flag) else {
        return Ok(None);
    };
    if command != "sd-boot-v1-startup" {
        return Err(format!("{flag} requires sd-boot-v1-startup").into());
    }
    let selector = args
        .get(at + 1)
        .ok_or("Missing --device-selector value")?
        .parse::<std::num::NonZeroU8>()
        .map_err(|_| "--device-selector requires a device number from 1 to 255")?;
    args.drain(at..=at + 1);
    if args.iter().any(|arg| arg == flag) {
        return Err(format!("{flag} was specified twice").into());
    }
    Ok(Some(selector.get()))
}

/// Remove `--prepare-installed-flash` from the arguments (only `sd-boot-v1-startup` and the XP5
/// diagnostic checks take it).
fn take_prepare_installed_flash(
    args: &mut Vec<String>,
    allowed: bool,
) -> Result<bool, Box<dyn std::error::Error>> {
    let flag = "--prepare-installed-flash";
    match args.iter().filter(|arg| *arg == flag).count() {
        0 => Ok(false),
        _ if !allowed => Err(format!(
            "{flag} requires sd-boot-v1-startup or {}",
            CHECKS.join(", ")
        )
        .into()),
        1 => {
            args.retain(|arg| arg != flag);
            Ok(true)
        }
        _ => Err(format!("{flag} was specified twice").into()),
    }
}

/// Remove the explicit alternate DDR header choice from XPP startup arguments.
fn take_dram_header(
    args: &mut Vec<String>,
    command: &str,
) -> Result<bool, Box<dyn std::error::Error>> {
    let flag = "--dram-header";
    let Some(index) = args.iter().position(|arg| arg == flag) else {
        return Ok(false);
    };
    if command != "sd-boot-v1-startup" {
        return Err("--dram-header requires sd-boot-v1-startup".into());
    }
    if args.get(index + 1).is_none_or(|value| value != "alternate") {
        return Err("--dram-header expects alternate".into());
    }
    args.drain(index..index + 2);
    if args.iter().any(|arg| arg == flag) {
        return Err("--dram-header was specified twice".into());
    }
    Ok(true)
}

/// The XP5 diagnostic checks: the card startup, stopped where the command names.
const CHECKS: [&str; 5] = [
    "sd-boot-v1-card-init-check",
    "sd-boot-v1-card-error-check",
    "sd-boot-v1-setup-check",
    "sd-boot-v1-read-check",
    "sd-boot-v1-card-read-check",
];

fn startup_stop(command: &str) -> StartupStop {
    match command {
        "sd-boot-v1-card-init-check" => StartupStop::AfterCardInit,
        "sd-boot-v1-card-error-check" => StartupStop::AfterCardInitWithErrorBlink,
        "sd-boot-v1-setup-check" => StartupStop::AfterSetup,
        "sd-boot-v1-read-check" => StartupStop::AfterCrc,
        "sd-boot-v1-card-read-check" => StartupStop::AfterCrcWithErrorPackets,
        _ => StartupStop::Continue,
    }
}

/// Write `files` into a directory this creates and list them.
fn write_files(
    files: Vec<fujimod_recovery::image::File>,
    output: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    fs::create_dir(output)?;
    let mut rows = Vec::new();
    for file in files {
        fs::write(output.join(&file.name), &file.bytes)?;
        rows.push(serde_json::json!({"name":file.name,"size":file.bytes.len(),"sha256":fujimod_firmware::sha256(&file.bytes)}));
    }
    println!("{}", serde_json::to_string_pretty(&rows)?);
    Ok(())
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args().skip(1);
    let command = args.next();
    let mut inputs = args.collect();
    let alternate_dram_header =
        take_dram_header(&mut inputs, command.as_deref().unwrap_or_default())?;
    match command.as_deref() {
        Some("list") => {
            let recipes: Vec<Recipe> = serde_json::from_str(include_str!(concat!(
                env!("OUT_DIR"),
                "/recipes.generated.json"
            )))?;
            let rows = recipes
                .iter()
                .map(|r| availability(&r.firmware_id))
                .collect::<Result<Vec<_>, _>>()?;
            println!("{}", serde_json::to_string_pretty(&rows)?);
        }
        Some("sd-boot-v2-sd-card") => {
            let [firmware, dat, loader, output] = &inputs[..] else {
                return Err("Expected FIRMWARE DAT FM_EXR2.BIN NEW_DIRECTORY".into());
            };
            let recipe = Recipe::bundled(firmware)?.ok_or("Unknown firmware")?;
            let files = recipe.build_ota_startup(&fs::read(dat)?, &fs::read(loader)?)?;
            write_files(files, &PathBuf::from(output))?;
        }
        Some("sd-boot-v2") => {
            let [firmware, output] = &inputs[..] else {
                return Err("Usage: fujimod-sd-card sd-boot-v2 FIRMWARE NEW_DIRECTORY".into());
            };
            let firmware: &String = firmware;
            let recipe = Recipe::bundled(firmware)?.ok_or("Unknown firmware")?;
            write_files(recipe.build_sd_boot_v2()?, &PathBuf::from(output))?;
        }
        Some(
            command @ ("sd-card-recovery-build"
            | "green-led"
            | "sd-boot-v1-startup"
            | "sd-boot-v1-sd-card-startup"
            | "sd-boot-v1-stage-one"
            | "sd-boot-v1-card-init-check"
            | "sd-boot-v1-card-error-check"
            | "sd-boot-v1-setup-check"
            | "sd-boot-v1-read-check"
            | "sd-boot-v1-card-read-check"
            | "sd-boot-v1-ram-startup"
            | "sd-card-recovery-baseline"
            | "sd-boot-v2-stage1"
            | "sd-boot-v1-debug-gate"),
        ) => {
            // Local X-H2 boot-speed build: the speed loader in place of the default card loader.
            let speed_loader = inputs.iter().any(|arg| arg == "--speed-loader");
            if let Some(at) = inputs.iter().position(|arg| arg == "--speed-loader") {
                if command != "sd-boot-v1-startup" {
                    return Err("--speed-loader requires sd-boot-v1-startup".into());
                }
                inputs.remove(at);
                fujimod_recovery::use_speed_loader(true);
            }
            // The speed build's options (lz4, hs, sdma), set on the files it writes.
            let speed_options = match inputs.iter().position(|arg| arg == "--speed-options") {
                Some(at) => {
                    if !speed_loader {
                        return Err("--speed-options requires --speed-loader".into());
                    }
                    let value = inputs
                        .get(at + 1)
                        .ok_or("Missing --speed-options value")?
                        .clone();
                    inputs.drain(at..=at + 1);
                    Some(fujimod_recovery::SpeedOptions::parse(&value)?)
                }
                None => None,
            };
            let device_selector = take_device_selector(&mut inputs, command)?;
            let storage = if command == "sd-boot-v1-sd-card-startup" {
                if inputs.len() != 4 || inputs.iter().any(|v| v.starts_with("--")) {
                    return Err("Expected FIRMWARE DAT STORAGE_IMAGE NEW_DIRECTORY".into());
                }
                Some(fs::read(inputs.remove(2))?)
            } else {
                None
            };
            let fallback_wait_seconds =
                take_fallback_wait(&mut inputs, command == "sd-boot-v1-ram-startup")?;
            let overlay = take_ram_overlay(
                &mut inputs,
                matches!(command, "sd-boot-v1-startup" | "sd-boot-v1-ram-startup"),
            )?
            .map(|path| fujimod_recovery::image::Overlay::read(&path))
            .transpose()?;
            let card_end = take_card_end(&mut inputs, command == "sd-boot-v1-startup")?;
            let transfer_clock_divider =
                take_transfer_clock_divider(&mut inputs, command == "sd-boot-v1-startup")?;
            let ram_patches = take_ram_patches(&mut inputs, command == "sd-boot-v1-startup")?
                .map(|path| RamPatches::read(&path))
                .transpose()?;
            if overlay.is_some() && ram_patches.is_some() {
                return Err("--ram-overlay and --ram-patches are mutually exclusive".into());
            }
            // Nothing the overlay adds may sit past the end: it would be cut off unread.
            if let (Some(end), Some(overlay)) = (card_end, &overlay) {
                let past = overlay
                    .regions
                    .iter()
                    .any(|r| r.address + r.bytes.len() > end)
                    || overlay.edits.iter().any(|e| e.address + 4 > end);
                if past {
                    return Err("--ram-overlay reaches past --card-end".into());
                }
            }
            let prepare_installed_flash = take_prepare_installed_flash(
                &mut inputs,
                command == "sd-boot-v1-startup" || CHECKS.contains(&command),
            )?;
            let (firmware, dat, output, hold) = construction_args(
                &inputs,
                matches!(
                    command,
                    "sd-boot-v1-startup" | "sd-boot-v1-stage-one" | "sd-boot-v1-ram-startup"
                ),
            )?;
            let options = StartupOptions {
                internal_flash: command == "sd-boot-v1-ram-startup",
                fallback_wait_seconds,
                stop: startup_stop(command),
                prepare_installed_flash,
                alternate_dram_header,
                card_end,
                transfer_clock_divider,
                ..hold
            };
            let recipe = Recipe::bundled(firmware)?.ok_or("Missing SD card recipe")?;
            let source = fs::read(dat)?;
            let files = if let Some(selector) = device_selector {
                if options != StartupOptions::default()
                    || overlay.is_some()
                    || ram_patches.is_some()
                {
                    return Err("--device-selector does not accept other startup options".into());
                }
                recipe.build_xpp_device_startup(&source, selector)?
            } else if let Some(overlay) = &overlay {
                recipe.build_startup_with_overlay(&source, options, overlay)?
            } else if let Some(patches) = &ram_patches {
                recipe.build_startup_with_ram_patches(&source, options, patches)?
            } else if let Some(storage) = storage {
                recipe.build_startup_with_storage(&source, &storage, options)?
            } else if command == "sd-card-recovery-build" {
                recipe.build(&source)?
            } else if command == "sd-boot-v1-debug-gate" {
                recipe.build_debug_gate(&source)?
            } else if command == "green-led" {
                fujimod_recovery::green_led::build(&recipe, &source)?
            } else if command == "sd-card-recovery-baseline" {
                recipe.build_rescue_baseline(&source)?
            } else if command == "sd-boot-v2-stage1" {
                recipe.build_ota_stage1(&source)?
            } else if command == "sd-boot-v1-stage-one" {
                recipe.build_stage_one_with_options(&source, options)?
            } else if command == "sd-boot-v1-ram-startup" {
                // The update stays an independent input and is not written.
                recipe.build_boot_files(&source, options)?
            } else {
                recipe.build_startup_with_options(&source, options)?
            };
            let mut files = files;
            if let Some(options) = speed_options {
                fujimod_recovery::apply_speed_options(&mut files, options)?;
            }
            write_files(files, &PathBuf::from(output))?;
        }
        _ => {
            return Err(
                "Usage: fujimod-sd-card list | sd-boot-v2-sd-card FIRMWARE DAT FM_EXR2.BIN NEW_DIRECTORY | sd-card-recovery-build|green-led|sd-boot-v1-startup|sd-boot-v1-stage-one|sd-boot-v1-ram-startup|sd-card-recovery-baseline|sd-boot-v2-stage1|sd-boot-v1-debug-gate|sd-boot-v1-card-init-check|sd-boot-v1-card-error-check|sd-boot-v1-setup-check|sd-boot-v1-read-check|sd-boot-v1-card-read-check FIRMWARE DAT NEW_DIRECTORY [--device-selector N (type-5 XPP sd-boot-v1-startup)] [--success-hold-seconds N | --success-hold-units N] [--fallback-wait-seconds N (sd-boot-v1-ram-startup)] [--ram-overlay FILE (sd-boot-v1-startup, sd-boot-v1-ram-startup)] [--ram-patches FILE (sd-boot-v1-startup)] [--speed-loader [--speed-options lz4,hs,sdma] (sd-boot-v1-startup)] [--prepare-installed-flash (sd-boot-v1-startup and the checks)] [--dram-header alternate (X-Processor Pro sd-boot-v1-startup)] | sd-boot-v2 FIRMWARE NEW_DIRECTORY | sd-boot-v1-sd-card-startup FIRMWARE DAT STORAGE_IMAGE NEW_DIRECTORY"
                    .into(),
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        construction_args, startup_stop, take_device_selector, take_dram_header,
        take_fallback_wait, take_prepare_installed_flash, take_ram_overlay, take_ram_patches,
    };
    use fujimod_recovery::{StartupOptions, StartupStop};
    fn seconds(n: u32) -> StartupOptions {
        StartupOptions {
            success_hold_seconds: n,
            ..StartupOptions::default()
        }
    }
    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|s| s.to_string()).collect()
    }
    #[test]
    fn alternate_dram_header_is_an_explicit_startup_choice() {
        let positional = args(&["camera", "update", "output"]);
        let mut default = positional.clone();
        assert!(!take_dram_header(&mut default, "sd-boot-v1-startup").unwrap());
        assert_eq!(default, positional);

        let mut alternate = args(&["camera", "--dram-header", "alternate", "update", "output"]);
        assert!(take_dram_header(&mut alternate, "sd-boot-v1-startup").unwrap());
        assert_eq!(alternate, positional);

        for extra in [
            &["--dram-header"][..],
            &["--dram-header", "primary"],
            &["--dram-header", "0x1234"],
            &["--dram-header", "alternate", "--dram-header", "alternate"],
        ] {
            assert!(take_dram_header(&mut args(extra), "sd-boot-v1-startup").is_err());
        }
        for command in [
            "list",
            "green-led",
            "sd-boot-v1-stage-one",
            "sd-card-recovery-build",
        ] {
            assert!(take_dram_header(&mut args(&["--dram-header", "alternate"]), command).is_err());
        }
    }

    #[test]
    fn device_selector_is_explicit_and_startup_only() {
        let mut values = args(&["camera", "update", "--device-selector", "2", "output"]);
        assert!(take_device_selector(&mut values.clone(), "sd-card-recovery-build").is_err());
        assert_eq!(
            take_device_selector(&mut values, "sd-boot-v1-startup").unwrap(),
            Some(2)
        );
        assert_eq!(values, args(&["camera", "update", "output"]));
        for malformed in [
            args(&["--device-selector"]),
            args(&["--device-selector", "0"]),
            args(&["--device-selector", "1", "--device-selector", "2"]),
        ] {
            assert!(take_device_selector(&mut malformed.clone(), "sd-boot-v1-startup").is_err());
        }
    }
    #[test]
    fn fallback_wait_is_taken_out_before_the_positional_arguments() {
        let mut values = args(&[
            "--fallback-wait-seconds",
            "30",
            "camera",
            "update",
            "output",
        ]);
        assert_eq!(take_fallback_wait(&mut values, true).unwrap(), Some(30));
        assert_eq!(values, args(&["camera", "update", "output"]));
        let mut values = args(&["camera", "update", "output"]);
        assert_eq!(take_fallback_wait(&mut values, true).unwrap(), None);
        assert_eq!(take_fallback_wait(&mut values, false).unwrap(), None);
        for bad in [
            args(&["camera", "--fallback-wait-seconds"]),
            args(&["camera", "--fallback-wait-seconds", "-1"]),
            args(&["camera", "--fallback-wait-seconds", "x"]),
            args(&[
                "--fallback-wait-seconds",
                "1",
                "--fallback-wait-seconds",
                "2",
            ]),
        ] {
            assert!(
                take_fallback_wait(&mut bad.clone(), true).is_err(),
                "{bad:?}"
            );
        }
        assert!(take_fallback_wait(&mut args(&["--fallback-wait-seconds", "1"]), false).is_err());
    }
    #[test]
    fn success_hold_defaults_to_zero_and_accepts_either_position() {
        assert_eq!(
            construction_args(&args(&["camera", "update", "output"]), true).unwrap(),
            ("camera", "update", "output", seconds(0))
        );
        for values in [
            args(&["camera", "update", "output", "--success-hold-seconds", "3"]),
            args(&["--success-hold-seconds", "3", "camera", "update", "output"]),
        ] {
            assert_eq!(
                construction_args(&values, true).unwrap(),
                ("camera", "update", "output", seconds(3))
            );
        }
    }
    #[test]
    fn invalid_or_unsupported_holds_refuse_before_reading_files() {
        for value in ["-1", "1.5", "text", "4294967296"] {
            assert!(
                construction_args(
                    &args(&[
                        "camera",
                        "update",
                        "output",
                        "--success-hold-seconds",
                        value
                    ]),
                    true
                )
                .is_err()
            );
        }
        assert!(
            construction_args(
                &args(&["camera", "update", "output", "--success-hold-seconds"]),
                true
            )
            .is_err()
        );
        assert!(
            construction_args(
                &args(&[
                    "camera",
                    "update",
                    "output",
                    "--success-hold-seconds",
                    "3",
                    "--success-hold-seconds",
                    "0"
                ]),
                true
            )
            .is_err()
        );
        assert!(
            construction_args(
                &args(&["camera", "update", "output", "--success-hold-seconds", "3"]),
                false
            )
            .is_err()
        );
    }
    #[test]
    fn success_hold_units_are_explicit_and_exclusive_with_seconds() {
        let units = |n: u64| StartupOptions {
            success_hold_units: Some(n),
            ..StartupOptions::default()
        };
        for values in [
            args(&["camera", "update", "output", "--success-hold-units", "32"]),
            args(&["--success-hold-units", "32", "camera", "update", "output"]),
        ] {
            assert_eq!(
                construction_args(&values, true).unwrap(),
                ("camera", "update", "output", units(32))
            );
        }
        assert_eq!(units(32).hold_units().unwrap(), 32);
        assert_eq!(seconds(3).hold_units().unwrap(), 6_144);
        assert_eq!(StartupOptions::default().hold_units().unwrap(), 0);
        let refused = [
            // both options, either order
            vec!["--success-hold-seconds", "3", "--success-hold-units", "32"],
            vec!["--success-hold-units", "32", "--success-hold-seconds", "3"],
            // repeated, malformed, missing
            vec!["--success-hold-units", "1", "--success-hold-units", "2"],
            vec!["--success-hold-units", "-1"],
            vec!["--success-hold-units", "1.5"],
            vec!["--success-hold-units", "18446744073709551616"],
            vec!["--success-hold-units"],
        ];
        for extra in refused {
            let mut values = args(&["camera", "update", "output"]);
            values.extend(extra.iter().map(|s| s.to_string()));
            assert!(construction_args(&values, true).is_err(), "{extra:?}");
        }
        // Refused for the commands that take no hold (the recovery build).
        assert!(
            construction_args(
                &args(&["camera", "update", "output", "--success-hold-units", "32"]),
                false
            )
            .is_err()
        );
        // The library refuses both settings at once.
        let both = StartupOptions {
            success_hold_seconds: 3,
            success_hold_units: Some(32),
            ..StartupOptions::default()
        };
        assert!(both.hold_units().is_err());
    }

    #[test]
    fn ram_overlay_is_taken_out_only_for_startup_commands() {
        let mut values = args(&[
            "camera",
            "--ram-overlay",
            "overlay.json",
            "update",
            "output",
        ]);
        assert_eq!(
            take_ram_overlay(&mut values, true).unwrap(),
            Some(std::path::PathBuf::from("overlay.json"))
        );
        assert_eq!(values, args(&["camera", "update", "output"]));
        assert_eq!(take_ram_overlay(&mut values, false).unwrap(), None);
        for (bad, allowed) in [
            (args(&["camera", "--ram-overlay", "x"]), false),
            (args(&["camera", "--ram-overlay"]), true),
            (args(&["--ram-overlay", "a", "--ram-overlay", "b"]), true),
        ] {
            assert!(
                take_ram_overlay(&mut bad.clone(), allowed).is_err(),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn card_read_check_selects_stop_five_while_read_check_stays_stop_two() {
        assert_eq!(
            startup_stop("sd-boot-v1-card-read-check"),
            StartupStop::AfterCrcWithErrorPackets
        );
        assert_eq!(startup_stop("sd-boot-v1-card-read-check") as u64, 5);
        assert_eq!(startup_stop("sd-boot-v1-read-check"), StartupStop::AfterCrc);
        assert_eq!(startup_stop("sd-boot-v1-read-check") as u64, 2);
        assert_eq!(startup_stop("sd-boot-v1-startup"), StartupStop::Continue);
    }

    #[test]
    fn installed_flash_option_is_explicit_and_only_allowed_for_full_xp5_builds() {
        let mut values = args(&["camera", "update", "output", "--prepare-installed-flash"]);
        assert!(take_prepare_installed_flash(&mut values, true).unwrap());
        assert_eq!(values, args(&["camera", "update", "output"]));
        assert!(!take_prepare_installed_flash(&mut values, true).unwrap());
        assert!(!take_prepare_installed_flash(&mut values, false).unwrap());
        assert!(
            take_prepare_installed_flash(
                &mut args(&["camera", "--prepare-installed-flash"]),
                false
            )
            .is_err()
        );
        let mut duplicate = args(&[
            "camera",
            "--prepare-installed-flash",
            "--prepare-installed-flash",
        ]);
        assert!(take_prepare_installed_flash(&mut duplicate, true).is_err());
    }

    #[test]
    fn ram_patches_are_only_accepted_for_startup_and_once() {
        let mut values = args(&[
            "camera",
            "update",
            "output",
            "--ram-patches",
            "patches.json",
        ]);
        assert_eq!(
            take_ram_patches(&mut values, true).unwrap(),
            Some(std::path::PathBuf::from("patches.json"))
        );
        assert_eq!(values, args(&["camera", "update", "output"]));
        assert_eq!(take_ram_patches(&mut values, false).unwrap(), None);
        for (bad, allowed) in [
            (args(&["camera", "--ram-patches", "patches.json"]), false),
            (args(&["camera", "--ram-patches"]), true),
            (
                args(&["--ram-patches", "a.json", "--ram-patches", "b.json"]),
                true,
            ),
        ] {
            assert!(
                take_ram_patches(&mut bad.clone(), allowed).is_err(),
                "{bad:?}"
            );
        }
    }
}
