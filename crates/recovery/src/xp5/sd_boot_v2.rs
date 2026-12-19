//! XP5 SD boot v2: `marble_init.bin` for a startup that runs the installed firmware.
//!
//! The boot ROM loads the file to the SRAM base and enters it there. Offset zero
//! branches to the loader, placed above the stock stack and below the boot
//! workspace. The loader copies the installed header and setup from serial NOR,
//! runs them, reads stage 3 from the SD card's release store and redirects the
//! reset stage's section 4 load to a stub that patches the loaded section.
//! `marble_init.bin` carries no firmware bytes, and nothing writes internal flash.
use super::{
    BoardLayout, ExtensionAlignment, Setup, bind_transfer_clock, branch, check_flash_lamp,
    extension_window,
};
use crate::image::{self, File, Result, put, require};
use fujimod_catalog_sd_boot_v2::FirmwareSdBootV2;
use serde::Deserialize;

const IMAGE: &[u8] = include_bytes!("../../assets/sd-boot-v2-xp5-loader.generated.bin");
const LAYOUT: &str = include_str!("../../assets/sd-boot-v2-xp5-loader.generated.json");

/// The binding layout this packager fills (`abi` is its first field).
const BINDING_ABI: u64 = 1;
const BINDING_WORDS: usize = 54;
const FIRMWARE_ID_BYTES: usize = 32;
/// Where the boot ROM keeps the flash header, from the SRAM base.
const HEADER_COPY: u64 = 0x3a800;
/// First address of the boot ROM's workspace, from the SRAM base.
const WORKSPACE: u64 = 0x38800;
/// Polls before a flash or SD card operation is abandoned.
const POLLS: u64 = 1_000_000;
const SD_STARTUP_MS: u64 = 500;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Layout {
    schema: u32,
    image_bytes: usize,
    symbols: Symbols,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Symbols {
    sdb2_entry: usize,
    sdb2_binding: usize,
    setup_sd_board: usize,
}

/// Build `marble_init.bin` from a body's XP5 setup facts and its SD boot v2 facts.
pub(crate) fn package(setup: &Setup, facts: &FirmwareSdBootV2) -> Result<Vec<File>> {
    facts.validate().map_err(image::Error::Invalid)?;
    let layout: Layout =
        serde_json::from_str(LAYOUT).map_err(|e| image::Error::Invalid(e.to_string()))?;
    require(
        layout.schema == 1 && layout.image_bytes == IMAGE.len() && layout.symbols.sdb2_entry == 0,
        "XP5 SD boot v2 loader layout differs",
    )?;
    check_flash_lamp(&setup.flash, &setup.lamp)?;
    let initializer_call = setup.base + setup.bootstrap_offset as u64 - 0x800 + 36;
    require(
        setup.base == facts.setup.load_address
            && setup.low_length as u64 == facts.setup.size
            && setup.reset_copy_size as u64 == facts.reset_stage.size
            && facts.initializer_call.address == initializer_call
            && branch(initializer_call, setup.initializer.address as u64, true)?
                == facts.initializer_call.word,
        "The SD boot v2 facts differ from the XP5 setup facts",
    )?;
    let window = extension_window(
        setup.base,
        setup.base + facts.setup.size,
        setup.stack,
        ExtensionAlignment::Page16KiB,
    );
    require(
        window.end == setup.base + WORKSPACE && window.start + IMAGE.len() as u64 <= window.end,
        "XP5 SD boot v2 loader exceeds the SRAM workspace",
    )?;

    let mut program = IMAGE.to_vec();
    let staging = facts.staging();
    let flash = &setup.flash;
    let lamp = &setup.lamp;
    let load = &facts.section4_load;
    // The order of the loader's binding, every field 64 bits.
    let mut binding = vec![
        BINDING_ABI,
        flash.controller,
        flash.aperture,
        u64::from(flash.window_mask),
        flash.clock,
        flash.clock_commit,
        POLLS,
    ];
    for pin in &flash.pins {
        binding.extend([pin.address, u64::from(pin.value)]);
    }
    binding.extend([
        lamp.pio_base,
        lamp.clock_address,
        u64::from(lamp.clock_mask),
        lamp.reset_address,
        u64::from(lamp.reset_mask),
        u64::from(lamp.green_port),
        u64::from(lamp.red_port),
        u64::from(lamp.pin),
        setup.base + HEADER_COPY,
        u64::from(facts.header.crc32),
        facts.setup.flash_offset,
        setup.base,
        facts.setup.size,
        u64::from(facts.setup.crc32),
        window.start,
        facts.initializer_call.address,
        u64::from(facts.initializer_call.word),
        setup.initializer.address as u64,
        setup.delay.address as u64,
        facts.reset_stage.load_address,
        facts.reset_stage.size,
        u64::from(facts.reset_stage.crc32),
        load.call_site,
        u64::from(load.call_word),
        load.decode,
        load.padding.address,
        load.padding.size,
        facts.section4.load_address,
        facts.section4.size,
        facts.resident_region.address,
        facts.resident_region.size,
        staging.address,
        staging.size,
        POLLS,
        SD_STARTUP_MS,
    ]);
    require(
        binding.len() == BINDING_WORDS && facts.firmware_id.len() < FIRMWARE_ID_BYTES,
        "XP5 SD boot v2 binding differs",
    )?;
    let mut bytes: Vec<u8> = binding.iter().flat_map(|v| v.to_le_bytes()).collect();
    bytes.extend_from_slice(facts.firmware_id.as_bytes());
    bytes.resize(8 * BINDING_WORDS + FIRMWARE_ID_BYTES, 0);
    let at = layout.symbols.sdb2_binding;
    let template = image::extent(&program, at, bytes.len())?;
    require(
        template[..8] == BINDING_ABI.to_le_bytes() && template[8..].iter().all(|v| *v == 0),
        "XP5 SD boot v2 binding template changed",
    )?;
    program[at..at + bytes.len()].copy_from_slice(&bytes);

    // A stock-selector startup keeps the card routing the boot ROM left and reads the
    // card at the divider the body's stock driver programs; this startup does the same.
    let mut board = setup.board.clone();
    let mut divider = None;
    if let Some(stock) = &setup.stock_selector {
        board.operations = Vec::new();
        divider = stock.transfer_clock_divider;
    }
    BoardLayout::WithOperations.bind(&mut program, layout.symbols.setup_sd_board, &board)?;
    if let Some(divider) = divider {
        bind_transfer_clock(&mut program, divider)?;
    }

    let offset = (window.start - setup.base) as usize;
    let mut file = vec![0; offset + program.len()];
    put(&mut file, 0, branch(setup.base, window.start, false)?)?;
    file[offset..].copy_from_slice(&program);
    Ok(vec![File::new("marble_init.bin", file)?])
}
