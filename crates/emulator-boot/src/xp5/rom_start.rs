//! Reset through the captured X100VI boot ROM (emulator only).
//!
//! The default boot starts at the loader hand-off (EL1t `0x9920c`). This start resets the four
//! A53 cores into a captured 64 KiB mask ROM at `0xfff00000`, as the ROM sees them
//! (EL3, MMU off, MPIDR affinities 0..3), with an emulated SD card holding only the files the
//! caller names. Nothing here builds or writes an update file, a real card or a card image on
//! disk: the FAT volume is formatted in memory by FujiMod's SD model.

use super::manifest::RamRegion;
use fujimod_emulator_devices::graph::DeviceWindow;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path};

pub(crate) const ROM_BASE: u64 = 0xfff0_0000;
pub(crate) const ROM_SIZE: usize = 0x1_0000;
pub(crate) const ROM_SHA256: &str =
    "41d68e8cf37b5fb6ba14238fe678eb106cf7c471075ec8e71e8d838afab859eb";

/// The stage file the ROM opens on the card (`rom_load_sd_file`, `0xfff07298`).
pub(crate) const CARD_FILE_NAME: &str = "marble_init.bin";
/// The RAM image the post-DDR loader reads from the card (`loader.c`, exact short name
/// `FFBOOT  BIN`). With `marble_init.bin` it makes the startup card.
pub(crate) const STARTUP_FILE_NAME: &str = "ffboot.bin";
/// The only names the card root may hold: exactly these two, any case.
const CARD_FILE_NAMES: [&str; 2] = [CARD_FILE_NAME, STARTUP_FILE_NAME];
/// The merged initial-image bound of the session (1 GiB); a card file is read whole into memory.
const MAX_CARD_FILE_BYTES: u64 = 1024 << 20;

/// Whether `name` is a data file a startup card may carry next to its two boot files: a file
/// below at least one directory, none of whose path components looks like an update or a boot
/// file. Each component is checked on its own, in any case, so neither a directory nor a file
/// may be named `FPUPDATE*`, `FFBOOT*`, `MARBLE_INIT*` or `*.DAT` at any depth. The card root
/// itself stays closed to everything but the two boot files.
fn card_data_file(name: &str) -> bool {
    let components: Vec<&str> = name.split('/').collect();
    components.len() >= 2
        && components.iter().all(|component| {
            let lower = component.to_ascii_lowercase();
            !component.is_empty()
                && component
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
                && !component.starts_with('.')
                && !component.ends_with('.')
                && !super::card_image::forbidden(component)
                && !lower.starts_with("marble_init")
        })
}

/// AArch64 reset state of a core in the ROM: EL3h, D/A/I/F masked.
pub(crate) const ROM_PSTATE: u64 = 0x3cd;
/// Reset state of a Hypervisor core that waits for a Unicorn session's state:
/// EL1h, D/A/I/F masked. The handover replaces it before the board runs.
pub(crate) const HANDOVER_PLACEHOLDER_PSTATE: u64 = 0x3c5;

/// `0xff90e000` bits 2:1 both zero select the SD file path (`rom_boot_source_select`,
/// `0xfff02bf0`). Otherwise bit 0 picks direct serial NOR (0 -> mode 1) or page-cache serial NAND
/// (1 -> mode 2). How the body's dial chord maps to these straps is not measured; the chord is
/// modeled as the SD selection.
pub(crate) const STRAPS_SD: u32 = 0;
pub(crate) const STRAPS_DIRECT_FLASH: u32 = 2;

/// What boot/rom-start.toml adds to the default boot manifest.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Fragment {
    #[serde(default)]
    pub ram: Vec<RamRegion>,
    #[serde(default)]
    pub device: Vec<DeviceWindow>,
    /// Options this start sets on a window the default manifest already declares.
    #[serde(default)]
    pub window_options: Vec<WindowOptions>,
    /// Register address (hex digits) -> value of the power-controller part at reset.
    #[serde(default)]
    pub power_controller_registers: BTreeMap<String, u16>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WindowOptions {
    pub base: u64,
    pub set: toml::Table,
}

impl Fragment {
    pub fn bundled() -> Result<Self, String> {
        toml::from_str(include_str!("../../../../catalog/soc/xp5/rom-start.toml"))
            .map_err(|error| format!("data/rom-start.toml: {error}"))
    }
}

/// Initial instruction source for an early boot.
pub(crate) enum Entry {
    MaskRom(Vec<u8>),
    CardHandoff(Handoff),
    /// The boot-setup stage, entered from internal flash in place of the boot ROM.
    SetupHandoff(SetupHandoff),
}

/// The boot-setup stage as the boot ROM would leave it: the image copied from internal flash to
/// boot SRAM, the entry the ROM branches to, and the boot-source straps it samples.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetupHandoff {
    pub pc: u64,
    pub sp: u64,
    /// Offset of the stage in the update image's XOR-DAT payload.
    pub dat_offset: u64,
    pub length: u64,
    pub sha256: String,
    pub source_straps: u32,
    /// Optional GIC security configuration at this boot entry.
    pub gic_security_states: Option<fujimod_catalog::firmware::GicSecurityStates>,
    /// Device windows the stock setup needs beyond the shared ROM-start fragment.
    #[serde(default)]
    pub device: Vec<DeviceWindow>,
    /// Inherited state on existing devices at the internal-flash setup entry.
    #[serde(default)]
    pub window_options: Vec<WindowOptions>,
}

impl SetupHandoff {
    pub fn for_firmware(firmware: &str) -> Option<Result<Self, String>> {
        match firmware {
            "xm5-130" => Some(
                toml::from_str(include_str!(
                    "../../../../catalog/firmware/xm5/1.30/xp5-boot/setup-handoff.toml"
                ))
                .map_err(|error| format!("setup-handoff.toml: {error}")),
            ),
            "xe5-112" => Some(
                toml::from_str(include_str!(
                    "../../../../catalog/firmware/xe5/1.12/xp5-boot/setup-handoff.toml"
                ))
                .map_err(|error| format!("setup-handoff.toml: {error}")),
            ),
            "xh2s-730" => Some(
                toml::from_str(include_str!(
                    "../../../../catalog/firmware/xh2s/7.30/xp5-boot/setup-handoff.toml"
                ))
                .map_err(|error| format!("setup-handoff.toml: {error}")),
            ),
            _ => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Handoff {
    pub pc: u64,
    pub sp: u64,
    pub slot: u64,
    pub stage_max_bytes: usize,
    pub power_controller_registers: BTreeMap<String, u16>,
    /// Device windows this firmware's SD card stage needs beyond the shared ROM-start fragment.
    /// A bring-up stub listed here answers before the fragment's stub of the same page.
    #[serde(default)]
    pub device: Vec<DeviceWindow>,
    /// Options this firmware's ROM and SD card starts set on windows the boot manifest declares.
    #[serde(default)]
    pub window_options: Vec<WindowOptions>,
    /// Where the boot ROM sends the cores it parks once they take an SGI. Declared, the hand-off
    /// stands in for that park: cores other than 0 start in a park routine at the ROM base
    /// ([`secondary_park`]) instead of staying held, and branch here on the SGI that wakes them.
    /// Omitted, they stay held (the X-T5 and X-H2 hand-offs, whose reset stage wakes no parked
    /// core).
    #[serde(default)]
    pub secondary_wake_entry: Option<u64>,
}

/// The park routine a card hand-off with `secondary_wake_entry` runs on cores 1 to 3 in place of
/// the uncaptured boot ROM's: `wfi`, then branch to `entry`. Written at [`ROM_BASE`]; the literal
/// is 8-byte aligned because the MMU is off. Not the ROM's code: only its documented effect (the
/// cores it parks branch to physical 0 on the loader's SGI 0, crates/recovery/src/xp5.rs). The
/// SGI is left pending, not acknowledged: the X100VI reset stage's secondary entry waits for a
/// wake of its own after the boot core clears its hold flag, and the boot core can send that SGI
/// before a secondary reaches its wait. An acknowledge here lost that wake in an X100VI 1.31 run
/// (cores 1 to 3 asleep in the reset stage's `wfi`, SGI 0 enabled, nothing pending).
pub(crate) fn secondary_park(entry: u64) -> Vec<u8> {
    let words: [u32; 4] = [
        0xd503_207f, // wfi
        0x5800_0060, // ldr x0, <entry>
        0xd61f_0000, // br x0
        0xd503_201f, // nop
    ];
    let mut bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    bytes.extend_from_slice(&entry.to_le_bytes());
    bytes
}

impl Handoff {
    pub fn for_firmware(firmware: &str) -> Option<Result<Self, String>> {
        match firmware {
            "xe5-112" => Some(
                toml::from_str(include_str!(
                    "../../../../catalog/firmware/xe5/1.12/xp5-boot/card-handoff.toml"
                ))
                .map_err(|error| format!("card-handoff.toml: {error}")),
            ),
            "xt5-431" => Some(
                toml::from_str(include_str!(
                    "../../../../catalog/firmware/xt5/4.31/xp5-boot/card-handoff.toml"
                ))
                .map_err(|error| format!("card-handoff.toml: {error}")),
            ),
            "xt5-432" => Some(
                toml::from_str(include_str!(
                    "../../../../catalog/firmware/xt5/4.32/xp5-boot/card-handoff.toml"
                ))
                .map_err(|error| format!("card-handoff.toml: {error}")),
            ),
            "xh2-530" => Some(
                toml::from_str(include_str!(
                    "../../../../catalog/firmware/xh2/5.30/xp5-boot/card-handoff.toml"
                ))
                .map_err(|error| format!("card-handoff.toml: {error}")),
            ),
            "x100vi-131" => Some(
                toml::from_str(include_str!(
                    "../../../../catalog/firmware/x100vi/1.31/xp5-boot/card-handoff.toml"
                ))
                .map_err(|error| format!("card-handoff.toml: {error}")),
            ),
            "xh2-533" => Some(
                toml::from_str(include_str!(
                    "../../../../catalog/firmware/xh2/5.33/xp5-boot/card-handoff.toml"
                ))
                .map_err(|error| format!("card-handoff.toml: {error}")),
            ),
            _ => None,
        }
    }
}

/// What a firmware without a card hand-off adds to its mask ROM starts: the same settings as a
/// [`Handoff`], without the stage entry. Its SD card start runs the boot ROM.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RomSetup {
    pub power_controller_registers: BTreeMap<String, u16>,
    /// The body's flash-type strap, `0xff90e000` bit 0: 1 on a page-cache serial-NAND body.
    /// The boot-source selection (bits 2:1) leaves it as the board wires it, so every ROM and SD
    /// card start carries it; the stock setup takes its flash-controller path from it.
    #[serde(default)]
    pub flash_type_strap: u32,
    #[serde(default)]
    pub device: Vec<DeviceWindow>,
    #[serde(default)]
    pub window_options: Vec<WindowOptions>,
}

impl RomSetup {
    pub fn for_firmware(firmware: &str) -> Option<Result<Self, String>> {
        match firmware {
            "xm5-130" => Some(
                toml::from_str(include_str!(
                    "../../../../catalog/firmware/xm5/1.30/xp5-boot/rom-setup.toml"
                ))
                .map_err(|error| format!("rom-setup.toml: {error}")),
            ),
            _ => None,
        }
    }
}

pub(crate) struct RomStart {
    pub entry: Entry,
    pub source_straps: u32,
    /// `(file name on the card, bytes)`; the card is formatted in memory.
    pub card_files: Vec<(String, Vec<u8>)>,
    pub card_present: bool,
    /// A raw SD card image in place of the in-memory FAT32 volume.
    pub card_image: Option<super::card_image::CardImage>,
    /// Device windows the firmware's stock setup needs beyond the shared ROM-start fragment
    /// (`card-handoff.toml` `[[device]]`). They apply to every start that runs that setup: the
    /// mask ROM start as well as the SD card hand-off.
    pub setup_windows: Vec<DeviceWindow>,
    /// The firmware's own power-controller reset registers for a mask ROM start, when it declares
    /// a hand-off (`card-handoff.toml`); they replace the shared fragment's, whose register 0x10
    /// value follows another body's stage-one wake-cause mapping.
    pub reset_registers: Option<BTreeMap<String, u16>>,
    /// The firmware's own `[[window_options]]` for this entry, applied
    /// after any applicable options from the shared fragment.
    pub setup_window_options: Vec<WindowOptions>,
    /// True when slot 1 is populated through `loader_card` (internal-flash ROM setup start),
    /// so `rom_boot_state` must not overwrite slot 1's files or presence.
    pub use_loader_card: bool,
}

impl RomStart {
    /// Read and verify a boot ROM input (plain or zstd-compressed), then build the start.
    pub fn load(
        rom: crate::FirmwareFile,
        dials_held: bool,
        card_files: Vec<(String, Vec<u8>)>,
        card_present: bool,
    ) -> Result<Self, String> {
        let captured = rom.read(crate::firmware_file::MAX_BYTES)?;
        if captured.len() < ROM_SIZE {
            return Err(format!(
                "boot ROM is {} bytes, expected at least {ROM_SIZE}",
                captured.len()
            ));
        }
        let rom = &captured[..ROM_SIZE];
        let digest: String = Sha256::digest(rom)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if digest != ROM_SHA256 {
            return Err(format!("boot ROM SHA-256 {digest} is not the captured ROM"));
        }
        Self::with_media(
            Entry::MaskRom(rom.to_vec()),
            dials_held,
            card_files,
            card_present,
        )
    }

    pub fn from_setup_handoff(mut handoff: SetupHandoff) -> Result<Self, String> {
        let straps = handoff.source_straps;
        let setup_windows = std::mem::take(&mut handoff.device);
        let window_options = std::mem::take(&mut handoff.window_options);
        let mut start = Self::with_media(Entry::SetupHandoff(handoff), false, Vec::new(), false)?;
        start.source_straps = straps;
        start.setup_windows = setup_windows;
        start.setup_window_options = window_options;
        Ok(start)
    }

    pub fn from_card_handoff(
        handoff: Handoff,
        files: Vec<(String, Vec<u8>)>,
    ) -> Result<Self, String> {
        let (setup_windows, window_options) =
            (handoff.device.clone(), handoff.window_options.clone());
        let mut start = Self::with_media(Entry::CardHandoff(handoff), true, files, true)?;
        start.setup_windows = setup_windows;
        start.setup_window_options = window_options;
        Ok(start)
    }

    /// Add the stock-setup windows and the power-controller reset registers `firmware` declares
    /// for its ROM and SD card starts, in its card hand-off or its ROM setup.
    pub fn with_setup_windows_of(mut self, firmware: &str) -> Result<Self, String> {
        if let Some(handoff) = Handoff::for_firmware(firmware) {
            let handoff = handoff?;
            self.setup_windows = handoff.device;
            self.setup_window_options = handoff.window_options;
            self.reset_registers = Some(handoff.power_controller_registers);
        } else if let Some(setup) = RomSetup::for_firmware(firmware) {
            let setup = setup?;
            if setup.flash_type_strap > 1 {
                return Err("rom-setup.toml: flash_type_strap is one bit".into());
            }
            self.source_straps |= setup.flash_type_strap;
            self.setup_windows = setup.device;
            self.setup_window_options = setup.window_options;
            self.reset_registers = Some(setup.power_controller_registers);
        }
        Ok(self)
    }

    fn with_media(
        entry: Entry,
        dials_held: bool,
        card_files: Vec<(String, Vec<u8>)>,
        card_present: bool,
    ) -> Result<Self, String> {
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        for (name, bytes) in card_files {
            // The card root carries the boot files only: exactly `marble_init.bin` (the ROM's
            // stage file) and `ffboot.bin` (the loader's RAM image), any case. Every other root
            // name is refused, and so is any name that looks like an update or a boot file at
            // any depth, so this start cannot carry the update (`FPUPDATE.DAT`, `*.DAT`) and
            // cannot be used to prepare an installable card. A plain data file below a directory
            // (`card_data_file`) rides along: the started firmware finds it on the card it
            // started from, as it would on a camera.
            if !CARD_FILE_NAMES
                .iter()
                .any(|allowed| name.eq_ignore_ascii_case(allowed))
                && !card_data_file(&name)
            {
                return Err(format!(
                    "card file {name:?} refused: this emulator start carries startup-card files only \
                     (marble_init.bin, ffboot.bin in the root; data files below a directory, \
                     never FPUPDATE*, FFBOOT*, MARBLE_INIT* or *.DAT)"
                ));
            }
            if files
                .iter()
                .any(|(existing, _)| existing.eq_ignore_ascii_case(&name))
            {
                return Err(format!("card file {name:?} given twice"));
            }
            let size = bytes.len() as u64;
            if size > MAX_CARD_FILE_BYTES {
                return Err(format!(
                    "card file {name} is {size} bytes, over the {MAX_CARD_FILE_BYTES}-byte bound"
                ));
            }
            files.push((name, bytes));
        }
        Ok(Self {
            entry,
            source_straps: if dials_held {
                STRAPS_SD
            } else {
                STRAPS_DIRECT_FLASH
            },
            card_files: files,
            card_present,
            card_image: None,
            setup_windows: Vec::new(),
            reset_registers: None,
            setup_window_options: Vec::new(),
            use_loader_card: false,
        })
    }

    /// Use a raw SD card image instead of the formatted volume.
    pub fn with_card_image(mut self, path: &Path) -> Result<Self, String> {
        if !self.card_files.is_empty() {
            return Err(
                "--sd-image and --sd-file are alternatives: the image is the whole card".into(),
            );
        }
        self.card_image = Some(super::card_image::CardImage::load(path)?);
        Ok(self)
    }

    pub fn assets(&self) -> BTreeMap<String, Vec<u8>> {
        self.card_files.iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(dials_held: bool, files: Vec<(String, Vec<u8>)>) -> Result<RomStart, String> {
        RomStart::with_media(Entry::MaskRom(vec![0; ROM_SIZE]), dials_held, files, true)
    }

    #[test]
    fn x_m5_setup_handoff_declares_the_boot_setup_extent() {
        let handoff = SetupHandoff::for_firmware("xm5-130").unwrap().unwrap();
        assert_eq!(
            (handoff.pc, handoff.dat_offset, handoff.length),
            (0xff80_0000, 0xabc, 0x2c000)
        );
        assert_eq!(handoff.sha256.len(), 64);
        assert_eq!(handoff.source_straps, 1);
        assert!(SetupHandoff::for_firmware("xt5-431").is_none());
        let start = RomStart::from_setup_handoff(handoff).unwrap();
        assert_eq!(start.source_straps, 1);
        assert!(!start.card_present && start.card_files.is_empty());
    }

    #[test]
    fn x_h2s_setup_starts_the_stock_flash_stage() {
        let config =
            fujimod_catalog_resolution::ResolvedConfiguration::with_overlays("xh2s-730", &[])
                .unwrap();
        assert_eq!(config.start, fujimod_catalog_configuration::RunStart::Setup);
        let handoff = SetupHandoff::for_firmware("xh2s-730").unwrap().unwrap();
        assert_eq!(
            (handoff.pc, handoff.dat_offset, handoff.length),
            (0xff80_0000, 0xa74, 0x12000)
        );
        assert_eq!(handoff.sha256.len(), 64);
        assert!(handoff.device.is_empty());
        let start = RomStart::from_setup_handoff(handoff).unwrap();
        assert_eq!(start.source_straps, 0);
        assert!(!start.card_present && start.card_files.is_empty());
    }

    #[test]
    fn the_xt5_card_handoff_lists_its_own_setup_windows() {
        let handoff = Handoff::for_firmware("xt5-431").unwrap().unwrap();
        assert_eq!(
            (handoff.pc, handoff.sp, handoff.slot),
            (0xff80_0000, 0xff83_c000, 0xff9b_0000)
        );
        // The memory-controller status the X-T5 setup polls without writing it first.
        let status = handoff
            .device
            .iter()
            .find(|window| window.base == 0xfaf0_7000)
            .unwrap();
        assert_eq!(status.kind, "bringup-stub");
        let registers = status.options["registers"].as_array().unwrap();
        assert!(registers.iter().any(|register| {
            register["offset"].as_integer() == Some(0x780)
                && register["mode"].as_str() == Some("constant")
                && register["value"].as_integer() == Some(1)
        }));
        // No window is declared twice, and none overlaps another.
        let mut extents: Vec<(u64, u64)> = handoff
            .device
            .iter()
            .map(|window| (window.base, window.base + window.size))
            .collect();
        extents.sort_unstable();
        assert!(extents.windows(2).all(|pair| pair[0].1 <= pair[1].0));
        assert!(Handoff::for_firmware("nonexistent-firmware").is_none());
    }

    #[test]
    fn the_x_m5_rom_starts_take_its_wake_cause_and_its_sd_card_start_runs_the_rom() {
        let setup = RomSetup::for_firmware("xm5-130").unwrap().unwrap();
        assert_eq!(setup.power_controller_registers["0"], 0x8202);
        assert_eq!(setup.power_controller_registers["10"], 2);
        let rom = start(true, vec![])
            .unwrap()
            .with_setup_windows_of("xm5-130")
            .unwrap();
        assert_eq!(rom.reset_registers.as_ref().unwrap()["10"], 2);
        assert!(rom.setup_windows.is_empty());
        assert_eq!(
            super::super::boot_rom_use("xm5-130", fujimod_catalog_configuration::RunStart::SdCard),
            crate::BootRomUse::Required
        );
        assert!(RomSetup::for_firmware("xt5-431").is_none());
    }

    #[test]
    fn the_x_m5_rom_starts_keep_its_serial_nand_strap() {
        // Both starts keep the bit the X-M5's setup hand-off declares; the X-E5 (serial NOR) has
        // it clear.
        let sd = start(true, vec![])
            .unwrap()
            .with_setup_windows_of("xm5-130")
            .unwrap();
        assert_eq!(sd.source_straps, STRAPS_SD | 1);
        assert_eq!(sd.reset_registers.as_ref().unwrap()["10"], 2);
        let flash = start(false, vec![])
            .unwrap()
            .with_setup_windows_of("xm5-130")
            .unwrap();
        assert_eq!(flash.source_straps, STRAPS_DIRECT_FLASH | 1);
        assert_eq!(
            SetupHandoff::for_firmware("xm5-130")
                .unwrap()
                .unwrap()
                .source_straps,
            1
        );
        let x_e5 = start(true, vec![])
            .unwrap()
            .with_setup_windows_of("xe5-112")
            .unwrap();
        assert_eq!(x_e5.source_straps, STRAPS_SD);
    }

    #[test]
    fn the_x100vi_card_handoff_parks_the_secondary_cores_for_the_loader_wake() {
        let handoff = Handoff::for_firmware("x100vi-131").unwrap().unwrap();
        assert_eq!(
            (
                handoff.pc,
                handoff.sp,
                handoff.slot,
                handoff.stage_max_bytes
            ),
            (0xff80_0000, 0xff83_c000, 0xff9b_0000, 0x3c000)
        );
        assert_eq!(handoff.secondary_wake_entry, Some(0));
        // The X-T5 and X-H2 hand-offs keep their parked cores held.
        for firmware in ["xt5-431", "xh2-530"] {
            let other = Handoff::for_firmware(firmware).unwrap().unwrap();
            assert_eq!(other.secondary_wake_entry, None);
        }
        let park = secondary_park(0x1234_5678_9abc_def0);
        assert_eq!(park.len(), 24);
        assert_eq!(&park[..4], &0xd503_207fu32.to_le_bytes()); // wfi
        assert_eq!(&park[16..], &0x1234_5678_9abc_def0u64.to_le_bytes());
    }

    #[test]
    fn x_t5_rom_overlays_start_in_the_declared_mask_rom() {
        for firmware in ["xt5-431", "xt5-432"] {
            let config = fujimod_catalog_resolution::ResolvedConfiguration::with_overlays(
                firmware,
                &[format!("{firmware}-rom-start")],
            )
            .unwrap();
            assert_eq!(config.start, fujimod_catalog_configuration::RunStart::Rom);
            assert_eq!(
                super::super::boot_rom_use(firmware, config.start),
                crate::BootRomUse::Required
            );
            let identity = config.reference.firmware.boot_rom.as_ref().unwrap();
            assert_eq!(identity.address, ROM_BASE);
            assert_eq!(identity.content.size, ROM_SIZE as u64);
            assert_eq!(identity.content.sha256, ROM_SHA256);
            assert!(Handoff::for_firmware(firmware).unwrap().is_ok());
        }
    }

    #[test]
    fn the_xh2_533_card_handoff_is_5_30_s_with_the_controller_status_byte() {
        let h530 = Handoff::for_firmware("xh2-530").unwrap().unwrap();
        let h533 = Handoff::for_firmware("xh2-533").unwrap().unwrap();
        // Same stage entry, stack, slot and power-controller setup as 5.30.
        assert_eq!((h533.pc, h533.sp, h533.slot), (h530.pc, h530.sp, h530.slot));
        assert_eq!(
            h533.power_controller_registers,
            h530.power_controller_registers
        );
        assert_eq!(h533.device.len(), h530.device.len());
    }

    #[test]
    fn x_h2_533_setup_overlay_selects_internal_flash() {
        let config = fujimod_catalog_resolution::ResolvedConfiguration::with_overlays(
            "xh2-533",
            &["xh2-533-setup-start".into()],
        )
        .unwrap();
        assert_eq!(config.start, fujimod_catalog_configuration::RunStart::Setup);
        let identity = config.reference.firmware.boot_rom.as_ref().unwrap();
        assert_eq!(identity.address, ROM_BASE);
        assert_eq!(identity.content.size, ROM_SIZE as u64);
        assert_eq!(identity.content.sha256, ROM_SHA256);
        let rom = start(false, vec![]).unwrap();
        assert_eq!(rom.source_straps, 2);
    }

    #[test]
    fn the_xh2_card_handoff_declares_the_stock_setup_it_runs() {
        let handoff = Handoff::for_firmware("xh2-530").unwrap().unwrap();
        assert_eq!(
            (handoff.pc, handoff.sp, handoff.slot),
            (0xff80_0000, 0xff83_c000, 0xff9b_0000)
        );
        assert_eq!(handoff.power_controller_registers["0"], 0x8202);
        assert_eq!(handoff.power_controller_registers["10"], 2);
        // The memory-controller status pages answer the setup's polls.
        for base in [0xfaf0_7000, 0xfaf1_7000, 0xfaf2_7000, 0xfaf3_7000] {
            let status = handoff
                .device
                .iter()
                .find(|window| window.base == base)
                .unwrap();
            assert_eq!(status.kind, "bringup-stub");
        }
        // No window is declared twice, and none overlaps another.
        let mut extents: Vec<(u64, u64)> = handoff
            .device
            .iter()
            .map(|window| (window.base, window.base + window.size))
            .collect();
        extents.sort_unstable();
        assert!(extents.windows(2).all(|pair| pair[0].1 <= pair[1].0));
        let card = RomStart::from_card_handoff(handoff, vec![]).unwrap();
        let gpio = card
            .setup_window_options
            .iter()
            .find(|options| options.base == 0xff90_7000)
            .unwrap();
        assert_eq!(gpio.set["pad_model"].as_str(), Some("data-latch"));
    }

    #[test]
    fn a_mask_rom_start_takes_the_setup_windows_of_its_firmware() {
        let xt5 = start(true, vec![])
            .unwrap()
            .with_setup_windows_of("xt5-431")
            .unwrap();
        assert!(
            xt5.setup_windows
                .iter()
                .any(|window| window.base == 0xfaf0_7000)
        );
        assert_eq!(xt5.reset_registers.as_ref().unwrap()["10"], 2);
        assert!(start(true, vec![]).unwrap().reset_registers.is_none());
        let handoff = Handoff::for_firmware("xt5-431").unwrap().unwrap();
        let card = RomStart::from_card_handoff(handoff, vec![]).unwrap();
        assert_eq!(card.setup_windows.len(), xt5.setup_windows.len());
        // The stock setup programs the GPIO output enables, so these starts use the pad model
        // that reads them.
        let gpio = xt5
            .setup_window_options
            .iter()
            .find(|options| options.base == 0xff90_7000)
            .unwrap();
        assert_eq!(gpio.set["pad_model"].as_str(), Some("data-latch"));
        assert_eq!(
            card.setup_window_options.len(),
            xt5.setup_window_options.len()
        );
        // A firmware that declares none keeps the shared fragment alone.
        assert!(
            start(true, vec![])
                .unwrap()
                .with_setup_windows_of("x100vi-131")
                .unwrap()
                .setup_windows
                .is_empty()
        );
    }

    #[test]
    fn x_e5_setup_handoff_declares_the_same_boot_setup_stage_as_the_x_m5() {
        let x_e5 = SetupHandoff::for_firmware("xe5-112").unwrap().unwrap();
        let x_m5 = SetupHandoff::for_firmware("xm5-130").unwrap().unwrap();
        assert_eq!(
            (x_e5.pc, x_e5.sp, x_e5.dat_offset, x_e5.length, &x_e5.sha256),
            (x_m5.pc, x_m5.sp, x_m5.dat_offset, x_m5.length, &x_m5.sha256),
        );
    }

    #[test]
    fn held_dials_pick_the_sd_straps() {
        let start = start(true, vec![]).unwrap();
        assert!(matches!(start.entry, Entry::MaskRom(ref bytes) if bytes.len() == ROM_SIZE));
        assert_eq!(start.source_straps, STRAPS_SD);
    }

    #[test]
    fn released_dials_pick_flash_straps() {
        assert_eq!(
            start(false, vec![]).unwrap().source_straps,
            STRAPS_DIRECT_FLASH
        );
    }

    #[test]
    fn install_shaped_card_files_are_refused() {
        for name in [
            "FPUPDATE.DAT",
            "fpupdate.dat",
            "FPUPDATE.BIN",
            "x.DAT",
            "ffboot.dat",
            "/FFBOOT.BIN",
            "/marble_init.bin",
            "a\\FPUPDATE.BIN",
            "dir/marble_init.bin",
            "dir/ffboot.bin",
            "dir\\FFBOOT.BIN",
            "marble_init.bin.bak",
            "marble_init.binx",
            "ffboot.bin ",
            "ffboot.binx",
            "ffboot",
            "FFBOOT.BIN/",
            "..",
            "",
        ] {
            let error = start(true, vec![(name.to_string(), Vec::new())])
                .err()
                .expect(name);
            assert!(error.contains("startup-card files only"), "{name}: {error}");
        }
    }

    #[test]
    fn data_files_below_a_directory_ride_along_with_the_boot_files() {
        let file = b"abcd".to_vec();
        let card = |extra: &str| {
            start(
                true,
                vec![
                    ("marble_init.bin".to_string(), file.clone()),
                    ("ffboot.bin".to_string(), file.clone()),
                    (extra.to_string(), file.clone()),
                ],
            )
        };
        for name in ["DATA/SET.BIN", "data/a/b.txt", "DCIM/100_FUJI/DSCF0001.JPG"] {
            let start = card(name).unwrap();
            assert_eq!(start.card_files.len(), 3, "{name}");
            assert!(start.assets().contains_key(name), "{name}");
        }
        // The root stays closed, and an update or boot file name is refused at any depth, as a
        // file or as a directory, in any case.
        for name in [
            "SET.BIN",
            "data.bin",
            "DATA/FPUPDATE.DAT",
            "DATA/fpupdate.bin",
            "DATA/FWUP0001.DAT",
            "DATA/x.dat",
            "DATA/FFBOOT.BIN",
            "DATA/ffboot2.bin",
            "DATA/MARBLE_INIT.BIN",
            "DATA/marble_init.bak",
            "FPUPDATE/SET.BIN",
            "ffboot.bin/SET.BIN",
            "UPDATE.DAT/SET.BIN",
            "DATA/A/B/FPUPDATE.DAT",
            "DATA//SET.BIN",
            "/DATA/SET.BIN",
            "DATA/SET.BIN/",
            "DATA/../SET.BIN",
            "DATA/./SET.BIN",
            "DATA/.SET",
            "DATA/SET.",
            "DATA\\SET.BIN",
            "DATA/SET.BIN\\FPUPDATE.DAT",
            "DATA/SET BIN",
            "A:/DATA/SET.BIN",
        ] {
            let error = card(name).err().expect(name);
            assert!(error.contains("startup-card files only"), "{name}: {error}");
        }
        let error = start(
            true,
            vec![
                ("DATA/SET.BIN".to_string(), file.clone()),
                ("data/set.bin".to_string(), file.clone()),
            ],
        )
        .err()
        .unwrap();
        assert!(error.contains("given twice"), "{error}");
    }

    #[test]
    fn exactly_the_two_boot_files_are_accepted_in_any_case_once_each() {
        let file = b"abcd".to_vec();
        let both = |first: &str, second: &str| {
            start(
                true,
                vec![
                    (first.to_string(), file.clone()),
                    (second.to_string(), file.clone()),
                ],
            )
        };
        let start = both("marble_init.bin", "ffboot.bin").unwrap();
        assert_eq!(start.card_files.len(), 2);
        assert!(
            start.assets().contains_key("ffboot.bin")
                && start.assets().contains_key("marble_init.bin")
        );
        both("MARBLE_INIT.BIN", "FFBOOT.BIN").unwrap();
        for (first, second) in [
            ("marble_init.bin", "MARBLE_INIT.BIN"),
            ("ffboot.bin", "FFBoot.Bin"),
        ] {
            let error = both(first, second).err().unwrap();
            assert!(error.contains("given twice"), "{error}");
        }
        // The update never rides along, even next to valid boot files.
        let error = both("marble_init.bin", "FPUPDATE.DAT").err().unwrap();
        assert!(error.contains("startup-card files only"), "{error}");
    }

    #[test]
    fn a_wrong_rom_is_refused() {
        let directory = std::env::temp_dir().join(format!("rom-start-test-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("rom.bin");
        std::fs::write(&path, vec![0u8; ROM_SIZE]).unwrap();
        let error = RomStart::load(path.into(), true, vec![], true)
            .err()
            .unwrap();
        assert!(error.contains("not the captured ROM"), "{error}");
        std::fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn the_xe5_card_handoff_declares_the_stock_setup_it_runs() {
        let handoff = Handoff::for_firmware("xe5-112").unwrap().unwrap();
        assert_eq!(
            (handoff.pc, handoff.sp, handoff.slot),
            (0xff80_0000, 0xff83_0d00, 0xff9b_0000)
        );
        assert_eq!(handoff.secondary_wake_entry, Some(0));
        assert_eq!(handoff.power_controller_registers["0"], 0x8202);
        assert_eq!(handoff.power_controller_registers["10"], 2);
        assert!(handoff.device.is_empty());
        let card = RomStart::from_card_handoff(handoff, vec![]).unwrap();
        let gpio = card
            .setup_window_options
            .iter()
            .find(|options| options.base == 0xff90_7000)
            .unwrap();
        assert_eq!(gpio.set["pad_model"].as_str(), Some("data-latch"));
    }
}
