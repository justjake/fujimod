//! XP5 bring-up runs on the shared session.
//!
//! Firmware images, the boot manifest, the boot ROM, card files and mods are all named by
//! the caller as paths. CPU execution and device scheduling belong to the shared XP5 session;
//! this crate assembles its inputs, drives the run in slices and records the outcome.

mod card_image;
mod display_output;
pub mod firmware;
pub(crate) mod handover;
mod handover_cache;
mod loader_card;
mod manifest;
mod open;
mod phase;
mod profile;
mod rom_start;
mod run;

pub use handover_cache::HandoverCache;
pub use run::{DUMP_LIMIT, Run, RunHost, UsbClient, UsbReply, UsbRequest, run_boot};

use fujimod_catalog_configuration::{RunEngine, RunStart};
use fujimod_catalog_resolution::ResolvedConfiguration;
use fujimod_emulator::board::bus::Mode;
use std::{collections::BTreeMap, path::PathBuf};

/// Explicit files and settings needed to construct an XP5 session.
#[derive(Clone)]
pub struct Startup {
    pub update: crate::FirmwareFile,
    pub manifest: Option<PathBuf>,
    pub boot_rom: Option<crate::FirmwareFile>,
    /// Cards by SD slot: 1, and 2 on a body with a second slot. A slot without
    /// an entry stays as the boot manifest declares it.
    pub cards: BTreeMap<u8, crate::media::CardInsert>,
    pub scene: Option<PathBuf>,
    pub output: Option<PathBuf>,
    pub mode: Mode,
    pub execution_policy: fujimod_emulator_cpu::ExecutionPolicy,
    pub quantum: Option<usize>,
    /// Named camera settings (`setup=done`, `language=en`) the loader start boots with, from
    /// the user profile the firmware's settings layout locates. Empty: the flash as installed.
    pub camera_settings: BTreeMap<String, String>,
    /// Byte offsets and files to overlay on the installed flash at startup.
    pub flash_seeds: Vec<(u64, PathBuf)>,
    /// This session's part in an engine handover, if any.
    pub handover: Option<Handover>,
}

/// A session's part in a start whose EL3 stages run on Unicorn and whose
/// EL1 operating system continues on an engine that runs guest EL0/EL1 only:
/// the Hypervisor engine, or Dynarmic A64 in fixed scheduler windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handover {
    /// Runs the boot ROM and card stages on Unicorn, with the scheduler windows
    /// and device graph of the Hypervisor board that will receive its state.
    Source(RunEngine),
    /// The Hypervisor board that receives it. Its A53 reset state is an EL1
    /// placeholder; the handed-over state replaces it before anything runs.
    Target,
}

/// The device windows a default boot of `configuration_id` builds from the catalog, as JSON.
pub fn device_windows_json(configuration_id: &str) -> Result<String, String> {
    let resolved = ResolvedConfiguration::bundled(configuration_id)?;
    let state = manifest::BootState::for_firmware(&resolved.configuration.firmware_id, None)?
        .with_catalog_windows(&resolved)?;
    serde_json::to_string(&state.device).map_err(|error| error.to_string())
}

/// Whether an XP5 start of `firmware` reads the boot ROM: a ROM start always, an SD card or
/// setup start unless the firmware declares the catalog hand-off it can start from instead, and
/// a loader start never.
pub(crate) fn boot_rom_use(firmware: &str, start: RunStart) -> crate::BootRomUse {
    match start {
        RunStart::Loader => crate::BootRomUse::Unused,
        RunStart::Rom => crate::BootRomUse::Required,
        RunStart::SdCard if rom_start::Handoff::for_firmware(firmware).is_some() => {
            crate::BootRomUse::Optional
        }
        RunStart::Setup if rom_start::SetupHandoff::for_firmware(firmware).is_some() => {
            crate::BootRomUse::Optional
        }
        RunStart::SdCard | RunStart::Setup => crate::BootRomUse::Required,
    }
}

/// A power-cycling XP5 run: the rail its latch releases, the epoch of a cold
/// board, and the flash the guest wrote, which survives every power cycle.
pub(crate) struct Power {
    pub rail: fujimod_emulator_devices::xp5::power_rail::PowerRail,
    pub epoch: Option<(u64, Vec<u64>)>,
    pub flash: std::rc::Rc<
        std::cell::RefCell<Option<fujimod_emulator_xp5_storage::flash_storage::Medium>>,
    >,
}

pub(crate) struct RunFacts {
    pub firmware: firmware::Firmware,
    pub state: manifest::BootState,
    pub inputs: Option<fujimod_emulator_xp5_board::session::Inputs>,
    /// The inputs of each board a power cycle rebuilds, when the run cycles.
    pub latest_inputs: Option<fujimod_emulator_xp5_board::power_cycle::LatestInputs>,
    pub outputs: crate::output::Outputs,
    /// The loader start's card images, written back at the end of a run.
    pub card_write_back: Vec<loader_card::WriteBack>,
}

/// Whether the board declares what a power cycle needs: a GPIO power latch and
/// a power controller wake alarm.
fn declares_power_cycle(configuration: &ResolvedConfiguration) -> bool {
    use fujimod_catalog::assembly::PeripheralPart;
    use fujimod_catalog::reference::PartModel;
    configuration.reference.parts.iter().any(|part| {
        matches!(
            &part.model,
            PartModel::Peripheral {
                interface: PeripheralPart::PowerController {
                    wake_alarm: Some(_),
                    ..
                }
            }
        )
    })
}

pub(super) fn open_startup(
    configuration: &ResolvedConfiguration,
    startup: Startup,
) -> Result<crate::Camera, String> {
    if startup.handover.is_some() || !declares_power_cycle(configuration) {
        return open_epoch(configuration, startup, None);
    }
    let ticks_per_second = match configuration.inputs.as_ref() {
        Some(fujimod_catalog_configuration::RunInputs::Xp5(inputs)) => inputs.ticks_per_second,
        _ => return Err("XP5 run configuration has no XP5 inputs".into()),
    };
    if ticks_per_second != 1_000_000_000 {
        return Err("the power controller wake alarm counts nanoseconds".into());
    }
    let rail = fujimod_emulator_devices::xp5::power_rail::PowerRail::new();
    let flash = std::rc::Rc::new(std::cell::RefCell::new(None));
    let mut camera = open_epoch(
        configuration,
        startup.clone(),
        Some(&Power {
            rail: rail.clone(),
            epoch: None,
            flash: flash.clone(),
        }),
    )?;
    let media = fujimod_emulator_session::durable::Spec {
        cards: camera.session.contacts.keys().cloned().collect(),
        nands: Vec::new(),
    };
    let configuration = configuration.clone();
    let latest = fujimod_emulator_xp5_board::power_cycle::install(
        &mut camera.session,
        &rail,
        media,
        Box::new(move |rail, epoch| {
            let mut cold = open_epoch(
                &configuration,
                startup.clone(),
                Some(&Power {
                    rail,
                    epoch,
                    flash: flash.clone(),
                }),
            )?;
            let inputs = cold.take_xp5_inputs()?;
            Ok((cold.session, inputs))
        }),
    )?;
    camera
        .xp5
        .as_mut()
        .ok_or("XP5 camera has no run facts")?
        .latest_inputs = Some(latest);
    Ok(camera)
}

fn open_epoch(
    configuration: &ResolvedConfiguration,
    startup: Startup,
    power: Option<&Power>,
) -> Result<crate::Camera, String> {
    let Startup {
        update,
        manifest,
        boot_rom: rom_path,
        cards,
        scene,
        output: run_directory,
        mode,
        execution_policy,
        quantum: quantum_override,
        camera_settings,
        flash_seeds,
        handover,
    } = startup;
    if let Some(slot) = cards.keys().find(|slot| !matches!(slot, 1 | 2)) {
        return Err(format!("XP5 bodies have SD card slots 1 and 2, not {slot}"));
    }
    let first_card = cards.get(&1).cloned().unwrap_or_default();
    let second_card = cards.get(&2);
    let sd_image = first_card.image.clone();
    let card_files = crate::media::read_files(&first_card.files, first_card.max_file_bytes)?;
    let start = configuration.start;
    if start == RunStart::SdCard
        && sd_image.is_none()
        && !card_files
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case(rom_start::CARD_FILE_NAME))
    {
        return Err("XP5 SD card startup requires marble_init.bin or an SD card image".into());
    }
    let firmware_id = configuration.configuration.firmware_id.clone();
    let mut state = manifest::BootState::for_firmware(&firmware_id, manifest.as_deref())?
        .with_catalog_windows(configuration)?;
    let preloads = configuration
        .configuration
        .preset
        .as_ref()
        .and_then(|preset| preset.firmware_profile_id.as_ref())
        .and_then(|id| {
            configuration
                .reference
                .firmware
                .layouts
                .as_ref()?
                .profiles
                .get(id)
        })
        .and_then(|profile| profile.preload.as_deref())
        .unwrap_or_default();
    state.preload.splice(..0, preloads.iter().cloned());
    let update_bytes = update.read_measured(crate::firmware_file::MAX_BYTES)?;
    let firmware = firmware::Firmware::from_update_with_parallel_decode(
        &firmware_id,
        update_bytes,
        true,
        execution_policy == fujimod_emulator_cpu::ExecutionPolicy::Interactive,
    )?;
    if let Some(directory) = &run_directory {
        std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    }
    let mut loader = Vec::new();
    let rom = if matches!(start, RunStart::Rom | RunStart::SdCard | RunStart::Setup) {
        if second_card.is_some() {
            return Err("a card in SD slot 2 needs the loader start".into());
        }
        if first_card.write_protected || (start != RunStart::Setup && !first_card.present) {
            return Err("a ROM or SD card start always has a writable card in slot 1".into());
        }
        let mut setup_handoff = false;
        let start = match (rom_path, start) {
            (None, RunStart::Setup) => {
                setup_handoff = true;
                if first_card.present {
                    loader.extend(loader_card::LoaderCard::load(
                        loader_card::SLOT,
                        first_card.image.as_deref(),
                        &first_card.files,
                        first_card.max_file_bytes,
                    )?);
                    for card in &loader {
                        card.apply(&mut state)?;
                    }
                }
                let handoff = rom_start::SetupHandoff::for_firmware(&firmware_id)
                    .ok_or("this firmware declares no setup-stage start")??;
                rom_start::RomStart::from_setup_handoff(handoff)?
            }
            (Some(rom), RunStart::Setup) => {
                setup_handoff = true;
                let has_slot1_card = cards.get(&1).is_some_and(|card| card.present);
                if has_slot1_card {
                    loader.extend(loader_card::LoaderCard::insert(
                        loader_card::SLOT,
                        &first_card,
                    )?);
                    for card in &loader {
                        card.apply(&mut state)?;
                    }
                }
                let mut rom_start =
                    rom_start::RomStart::load(rom, false, Vec::new(), has_slot1_card)?
                        .with_setup_windows_of(&firmware_id)?;
                rom_start.use_loader_card = true;
                rom_start
            }
            (Some(rom), _) => rom_start::RomStart::load(rom, true, card_files, true)?
                .with_setup_windows_of(&firmware_id)?,
            (None, RunStart::SdCard) => {
                let handoff = rom_start::Handoff::for_firmware(&firmware_id)
                    .ok_or("this SD card start requires --boot-rom")??;
                rom_start::RomStart::from_card_handoff(handoff, card_files)?
            }
            (None, _) => return Err("ROM startup requires --boot-rom".into()),
        };
        Some(match &sd_image {
            Some(image) if !setup_handoff => {
                let start = start.with_card_image(image)?;
                if let Some(card) = &start.card_image {
                    for line in &card.layout {
                        eprintln!("FUJIMOD card image {}: {line}", image.display());
                    }
                    eprintln!("FUJIMOD card image root names: {:?}", card.names);
                }
                start
            }
            _ => start,
        })
    } else {
        if rom_path.is_some() {
            return Err("a boot ROM requires a ROM or SD card startup".into());
        }
        // The loader start's cards, inserted before the board is built (loader_card.rs).
        if let Some(card) = cards.get(&1) {
            loader.extend(loader_card::LoaderCard::insert(loader_card::SLOT, card)?);
        }
        if let Some(card) = second_card {
            loader.extend(loader_card::LoaderCard::insert(loader_card::SLOT_2, card)?);
        }
        for card in &loader {
            card.apply(&mut state)?;
        }
        None
    };
    // A ROM or SD card start drops the hand-off preload: stage one builds that block itself,
    // from the power-controller registers the profile header also goes into.
    let profile = if camera_settings.is_empty() {
        None
    } else {
        Some(profile::place(
            &mut state,
            &firmware,
            configuration,
            &camera_settings,
        )?)
    };
    let opened = open::open_from(
        &firmware,
        &state,
        configuration,
        scene.as_deref(),
        run_directory.as_deref(),
        mode,
        execution_policy,
        quantum_override,
        rom.as_ref(),
        &loader,
        profile.as_ref(),
        &flash_seeds,
        handover,
        power,
    )?;
    let card_write_back = loader
        .into_iter()
        .filter_map(|card| card.write_back)
        .collect();
    let open::Opened {
        session,
        inputs,
        outputs,
        ticks_per_second,
        quantum,
        read_limit,
    } = opened;
    Ok(crate::Camera {
        session,
        read_limit,
        ticks_per_second,
        quantum,
        xp5: Some(RunFacts {
            firmware,
            state,
            inputs: Some(inputs),
            latest_inputs: None,
            outputs,
            card_write_back,
        }),
    })
}

#[cfg(test)]
mod power_cycle_tests {
    use super::declares_power_cycle;
    use fujimod_catalog_resolution::ResolvedConfiguration;

    #[test]
    fn only_a_body_that_declares_a_wake_alarm_power_cycles() {
        assert!(declares_power_cycle(
            &ResolvedConfiguration::bundled("xs20-330").unwrap()
        ));
        assert!(!declares_power_cycle(
            &ResolvedConfiguration::bundled("xt5-431").unwrap()
        ));
    }
}
