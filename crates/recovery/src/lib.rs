//! SD card construction from explicit source identities and located recipes.
#![forbid(unsafe_code)]
pub mod early_led;
mod exr;
mod exr_firmware;
mod exr_load_maps;
mod exr_loader;
pub mod green_led;
pub mod image;
pub mod rom_sd;
pub use exr::Exr;
mod exr2;
pub use exr2::defaults::ConfigurationDefaults;
pub use exr2::footer::LoaderFooter;
pub use exr2::lamp::StartupLamp;
pub use exr2::startup_reads::StartupReads;
pub mod ram_patch;
mod xp4;
mod xp5;
pub mod xpp;
use fujimod_catalog_sd_boot_v2::FirmwareSdBootV2;
use image::{File, Packaging, Plan, Result, require};
use serde::{Deserialize, Serialize};
pub use xp4::{ColdStart, FileApi, SdCardRead, Setup, sd_card_fast_read::PackedStage};
pub use xp5::handoff_result as xp5_handoff_result;
pub use xp5::speed::{SpeedOptions, apply as apply_speed_options};
pub use xp5::use_speed_loader;
pub use xp5::{
    Board as SdBoard, CardLoader as Xp5CardLoader, CodeProof as Xp5CodeProof,
    ExtensionAlignment as Xp5ExtensionAlignment, Flash as Xp5Flash,
    HandoffRange as Xp5HandoffRange, HostVariant as SdHostVariant, Lamp as Xp5Lamp,
    Operation as SdOperation, RegisterWrite as Xp5RegisterWrite, Setup as Xp5Setup,
    SourceProof as Xp5SourceProof,
};

/// Where an XP5 card startup's loader stops instead of running the image. Every stop but
/// `Continue` needs the SD image.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(u64)]
pub enum StartupStop {
    #[default]
    Continue = 0,
    AfterSetup = 1,
    AfterCrc = 2,
    AfterCardInit = 3,
    AfterCardInitWithErrorBlink = 4,
    AfterCrcWithErrorPackets = 5,
}

/// Optional startup construction settings.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct StartupOptions {
    pub success_hold_seconds: u32,
    /// Hold length in loop units instead of seconds (2,048 units per second).
    /// Mutually exclusive with a nonzero `success_hold_seconds`.
    pub success_hold_units: Option<u64>,
    /// XP5 only: keep the installed flash attached. The card supplies the RAM
    /// image alone; the prelude initializes and scans the installed flash as
    /// stage one does, and no card-resident tables, namespace or unit storage
    /// image are used (so none is needed).
    pub internal_flash: bool,
    /// With `internal_flash`: when the FFBOOT load fails (no file, a length or CRC
    /// mismatch, a read error), wait this many seconds and continue the stock boot from the
    /// installed flash. `None` keeps the loader's halt on any failure.
    pub fallback_wait_seconds: Option<u32>,
    /// XP5 card startup only: where the loader stops instead of running the image.
    pub stop: StartupStop,
    /// XP5 card startup only: the prelude also sets up and scans the installed flash, as stage
    /// one does. The SD image and its CRC stay the same.
    pub prepare_installed_flash: bool,
    /// X-Processor Pro SD startup only: use the alternate stock DDR header.
    pub alternate_dram_header: bool,
    /// XP5 stock-selector startup only: end the card's RAM image here (see
    /// `xp5::StockSelector::card_end`); `None` keeps the recipe's.
    pub card_end: Option<usize>,
    /// XP5 stock-selector startup only: the SD clock divider the loader reads the card with
    /// (see `xp5::StockSelector::transfer_clock_divider`); `None` keeps the recipe's. 1 is the
    /// loader's own divider.
    pub transfer_clock_divider: Option<u8>,
}

impl StartupOptions {
    /// The success hold in loop units of 1,000,000 four-NOP iterations.
    pub fn hold_units(&self) -> Result<u64> {
        require(
            self.success_hold_units.is_none() || self.success_hold_seconds == 0,
            "Success hold takes seconds or units, not both",
        )?;
        Ok(self
            .success_hold_units
            .unwrap_or(u64::from(self.success_hold_seconds) * 2_048))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Generation {
    Exr,
    #[serde(rename = "exrpro")]
    ExrPro,
    Exr2,
    #[serde(rename = "xpp")]
    Xpp,
    Xp4,
    Xp5,
}
impl Generation {
    /// Whether a startup card of this generation applies a RAM overlay: the EXR and EXR Pro
    /// image is packaged whole into `ffuser.bin`, and XP5 packages its image after the overlay.
    pub fn takes_ram_overlay(&self) -> bool {
        matches!(self, Generation::Exr | Generation::ExrPro | Generation::Xp5)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proof {
    pub address: usize,
    pub size: usize,
    pub sha256: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "snake_case")]
pub enum VersionConfiguration {
    Reader {
        address: usize,
    },
    Memory {
        pointer: usize,
        selector_offset: usize,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VersionInput {
    pub address: usize,
    pub value: u32,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VersionContract {
    pub public_version: [u8; 2],
    pub version_getter: Proof,
    pub configuration: VersionConfiguration,
    pub getter_arguments: u8,
    pub comparison: Proof,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comparison_inputs: Vec<VersionInput>,
    pub version_producer: Proof,
    pub producer_stop: usize,
    pub version_context_pointer: usize,
    pub version_context: usize,
    pub current_major_setter: Proof,
    pub current_minor_setter: Proof,
    pub target_major: usize,
    pub target_minor: usize,
    pub current_major: usize,
    pub current_minor: usize,
}
impl VersionContract {
    /// `cut`: the image was ended early (a stock-selector card end); a proof wholly past its end
    /// is code the firmware loads from the installed flash, not from this image, and is not
    /// checked here. A proof across the end is refused.
    fn verify(&self, ram: &[u8], cut: bool) -> Result<()> {
        for proof in [
            &self.version_getter,
            &self.comparison,
            &self.version_producer,
            &self.current_major_setter,
            &self.current_minor_setter,
        ] {
            if cut && proof.address >= ram.len() {
                continue;
            }
            image::hash(
                image::extent(ram, proof.address, proof.size)?,
                &proof.sha256,
            )?;
        }
        require(
            self.current_major == self.target_major + 8
                && self.current_minor == self.target_minor + 8
                && self.target_minor == self.target_major + 4,
            "Updater version pair layout differs",
        )?;
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub firmware_id: String,
    pub source_size: usize,
    pub updater: Option<VersionContract>,
    pub source_sha256: String,
    pub update_filename: String,
    pub generation: Generation,
    pub plan: Option<Plan>,
    pub packaging: Option<Packaging>,
    pub exr: Option<Exr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup_lamp: Option<StartupLamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loader_footer: Option<LoaderFooter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration_defaults: Option<ConfigurationDefaults>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup_reads: Option<StartupReads>,
    pub setup: Option<Setup>,
    pub xp5: Option<Xp5Setup>,
    pub cold_start: Option<ColdStart>,
    pub file_api: Option<FileApi>,
    pub sd_boot_combination: Option<serde_json::Value>,
    pub firmware_update: Option<serde_json::Value>,
    pub missing: Vec<String>,
}
/// The bundled XP5 SD boot v2 facts of a firmware.
fn sd_boot_v2_facts(firmware_id: &str) -> Result<FirmwareSdBootV2> {
    let documents: Vec<FirmwareSdBootV2> = serde_json::from_str(include_str!(concat!(
        env!("OUT_DIR"),
        "/sd-boot-v2.generated.json"
    )))
    .map_err(|e| image::Error::Invalid(e.to_string()))?;
    documents
        .into_iter()
        .find(|facts| facts.firmware_id == firmware_id)
        .ok_or_else(|| image::Error::Invalid(format!("No SD boot v2 facts for {firmware_id}")))
}
impl Recipe {
    pub fn missing_facts(&self) -> Vec<String> {
        let mut missing = self.missing.clone();
        if self.updater.is_none()
            && !missing
                .iter()
                .any(|s| s == "version-independent stock updater acceptance")
        {
            missing.push("version-independent stock updater acceptance".into());
        }
        missing
    }
    pub fn bundled(firmware_id: &str) -> Result<Option<Self>> {
        let recipes: Vec<Self> = serde_json::from_str(include_str!(concat!(
            env!("OUT_DIR"),
            "/recipes.generated.json"
        )))
        .map_err(|e| image::Error::Invalid(e.to_string()))?;
        Ok(recipes.into_iter().find(|r| r.firmware_id == firmware_id))
    }
    pub fn cold_worker(&self, source: &[u8]) -> Result<serde_json::Value> {
        require(
            source.len() == self.source_size,
            "Update size differs from recipe",
        )?;
        image::hash(source, &self.source_sha256)?;
        let plan = self
            .plan
            .as_ref()
            .ok_or_else(|| image::Error::Invalid("Missing RAM plan".into()))?;
        let cold = self
            .cold_start
            .as_ref()
            .ok_or_else(|| image::Error::Invalid("Missing cold startup".into()))?;
        let loader = plan
            .regions
            .first()
            .ok_or_else(|| image::Error::Invalid("Missing loader".into()))?
            .source
            .read(&fujimod_firmware::invert(source))?;
        serde_json::to_value(xp4::worker(&loader, cold.mode_flag)?)
            .map_err(|e| image::Error::Invalid(e.to_string()))
    }
    pub fn cold_plan(&self, source: &[u8]) -> Result<Plan> {
        require(
            source.len() == self.source_size,
            "Update size differs from recipe",
        )?;
        image::hash(source, &self.source_sha256)?;
        let plan = self
            .plan
            .as_ref()
            .ok_or_else(|| image::Error::Invalid("Missing RAM plan".into()))?;
        let cold = self
            .cold_start
            .as_ref()
            .ok_or_else(|| image::Error::Invalid("Missing cold startup".into()))?;
        xp4::cold_plan(&fujimod_firmware::invert(source), plan, cold)
    }
    /// Explicit SRAM placement and file ABI for isolated loader execution.
    pub fn compile_ffinit(
        &self,
        source: &[u8],
        payload: &[u8],
        base: u32,
        api: &FileApi,
        workspace: u32,
        read: SdCardRead,
    ) -> Result<(Vec<u8>, serde_json::Value)> {
        require(
            source.len() == self.source_size,
            "Update size differs from recipe",
        )?;
        image::hash(source, &self.source_sha256)?;
        let setup = self
            .setup
            .as_ref()
            .ok_or_else(|| image::Error::Invalid("Missing DDR setup".into()))?;
        let mut bytes = xp4::ffinit(
            &fujimod_firmware::invert(source),
            setup,
            api,
            payload,
            base,
            Some(workspace),
            read,
        )?;
        early_led::stage(
            self,
            source,
            &mut bytes,
            base,
            xp4::indicator_entry()?,
            ((api.workspace - setup.linked_sram_base) & !0xfff) as usize - 0x1000,
        )?;
        let mut layout = xp4::layout(setup, api, base, read)?;
        layout["workspace"] = workspace.into();
        layout["file_api"] = serde_json::json!(api);
        layout["payload_size"] = payload.len().into();
        layout["payload_crc32"] = xp4::crc32(payload).into();
        layout["bytes"] = bytes.len().into();
        layout["sha256"] = fujimod_firmware::sha256(&bytes).into();
        Ok((bytes, layout))
    }
    /// Prepare XP5 flash and resume the update's original internal startup.
    pub fn build_stage_one(&self, source: &[u8]) -> Result<Vec<File>> {
        self.build_stage_one_with_options(source, StartupOptions::default())
    }
    pub fn build_stage_one_with_options(
        &self,
        source: &[u8],
        options: StartupOptions,
    ) -> Result<Vec<File>> {
        require(
            matches!(self.generation, Generation::Xp5),
            "Stage one requires XP5",
        )?;
        require(
            !options.alternate_dram_header,
            "Alternate DDR header requires X-Processor Pro SD startup",
        )?;
        require(
            options.stop == StartupStop::Continue,
            "Diagnostic stop requires an SD image",
        )?;
        require(
            !options.prepare_installed_flash,
            "Stage one already prepares installed flash",
        )?;
        require(
            source.len() == self.source_size,
            "Update size differs from recipe",
        )?;
        image::hash(source, &self.source_sha256)?;
        let setup = self.xp5.as_ref().ok_or_else(|| {
            image::Error::Invalid(format!(
                "Missing XP5 flash/setup bindings: {}",
                self.missing.join(", ")
            ))
        })?;
        xp5::package(
            &fujimod_firmware::invert(source),
            setup,
            None,
            options.hold_units()?,
            StartupStop::Continue,
            false,
        )
    }
    /// `marble_init.bin` of XP5 SD boot v2 from the bundled facts of this firmware. The
    /// startup runs the installed firmware, so no update file is read.
    pub fn build_sd_boot_v2(&self) -> Result<Vec<image::File>> {
        let facts = sd_boot_v2_facts(&self.firmware_id)?;
        require(
            facts.update_sha256 == self.source_sha256,
            "The SD boot v2 facts describe another update",
        )?;
        let setup = self.xp5.as_ref().ok_or_else(|| {
            image::Error::Invalid(format!(
                "Missing XP5 flash/setup bindings: {}",
                self.missing.join(", ")
            ))
        })?;
        xp5::sd_boot_v2::package(setup, &facts)
    }
    /// Boot files retain the stock updater and storage drivers. DAT is copied
    /// verbatim to its required root filename, including signed containers.
    /// XP4 recovery cards use the full-image layout that booted X-S10, X100V
    /// and X-Pro3 cameras, with the loader holding the green lamp on; the
    /// preloaded layout from `build_startup` has not booted.
    pub fn build(&self, source: &[u8]) -> Result<Vec<File>> {
        self.build_with_sd_card_read(source, SdCardRead::Rom)
    }
    /// Record FFBOOT's packed stage in an `SdCardRead::Fast` FFINIT from
    /// this recipe, so FFINIT performs the stage before entering RAM.
    pub fn bind_sd_card_packed_stage(&self, ffinit: &mut [u8], stage: &PackedStage) -> Result<()> {
        require(
            matches!(self.generation, Generation::Xp4),
            "The fast SD card read requires XP4",
        )?;
        let api = self
            .file_api
            .as_ref()
            .ok_or_else(|| image::Error::Invalid("Missing XP4 file API".into()))?;
        xp4::sd_card_fast_read::bind_packed_stage(ffinit, api.load_address, stage)
    }
    /// `build`, with an XP4 SD card's FFBOOT read selected. Other generations
    /// accept only `SdCardRead::Rom`.
    pub fn build_with_sd_card_read(&self, source: &[u8], read: SdCardRead) -> Result<Vec<File>> {
        require(
            read == SdCardRead::Rom || matches!(self.generation, Generation::Xp4),
            "The fast SD card read requires XP4",
        )?;
        let missing = self.missing_facts();
        require(
            missing.is_empty(),
            &format!("Missing recovery facts: {}", missing.join(", ")),
        )?;
        require(
            self.updater.is_some(),
            "Missing version-independent stock updater acceptance",
        )?;
        if matches!(self.generation, Generation::Xp4) {
            let missing = || image::Error::Invalid("Missing XP4 recovery facts".into());
            let mut files = xp4::sd_card_recovery(
                self,
                source,
                &fujimod_firmware::invert(source),
                self.plan.as_ref().ok_or_else(missing)?,
                self.cold_start.as_ref().ok_or_else(missing)?,
                self.setup.as_ref().ok_or_else(missing)?,
                self.file_api.as_ref().ok_or_else(missing)?,
                read,
            )?;
            files.push(File::new(&self.update_filename, source.to_vec())?);
            return Ok(files);
        }
        self.build_startup(source)
    }
    /// The XP4 full-image cold card: one RAM image read by FFINIT, no
    /// preloaded data file or startup indicator.
    pub fn build_rescue_baseline(&self, source: &[u8]) -> Result<Vec<File>> {
        require(
            matches!(self.generation, Generation::Xp4),
            "Rescue baseline requires XP4",
        )?;
        require(
            source.len() == self.source_size,
            "Update size differs from recipe",
        )?;
        image::hash(source, &self.source_sha256)?;
        let missing = || image::Error::Invalid("Missing XP4 rescue baseline facts".into());
        let mut files = xp4::rescue_baseline(
            &fujimod_firmware::invert(source),
            self.plan.as_ref().ok_or_else(missing)?,
            self.cold_start.as_ref().ok_or_else(missing)?,
            self.setup.as_ref().ok_or_else(missing)?,
            self.file_api.as_ref().ok_or_else(missing)?,
        )?;
        files.push(File::new(&self.update_filename, source.to_vec())?);
        Ok(files)
    }
    /// Construct established startup files independently of updater readiness.
    pub fn build_startup(&self, source: &[u8]) -> Result<Vec<File>> {
        self.build_startup_with_options(source, StartupOptions::default())
    }
    pub fn build_startup_with_options(
        &self,
        source: &[u8],
        options: StartupOptions,
    ) -> Result<Vec<File>> {
        self.startup_inputs(source, options, None, None, None)
    }

    /// Build XPP SD startup files for an explicitly selected type-5 device.
    /// Validate the complete update first and restrict all startup reads to the
    /// selected payload. The returned files do not include a camera update.
    pub fn build_xpp_device_startup(&self, source: &[u8], selector: u8) -> Result<Vec<File>> {
        require(
            matches!(self.generation, Generation::Xpp),
            "A device-selected startup requires X-Processor Pro",
        )?;
        require(
            source.len() == self.source_size,
            "Update size differs from recipe",
        )?;
        image::hash(source, &self.source_sha256)?;
        let span = rom_sd::select_xpp_device(source, selector)?;
        let inverted = fujimod_firmware::invert(&source[span]);
        let located = rom_sd::locate(rom_sd::Processor::Xpp, &inverted)?;
        let ram = xpp::startup_image(&inverted, &located.plan)?;
        located
            .packaging
            .package_bytes(&inverted, located.plan.entry, ram)
    }
    /// `build_startup_with_options` with `overlay` applied to the EXR, EXR Pro or XP5 RAM image
    /// before it is packaged, so the loader's length and CRC checks cover it. With
    /// `internal_flash` the result is the boot files alone, as from `build_boot_files`.
    pub fn build_startup_with_overlay(
        &self,
        source: &[u8],
        options: StartupOptions,
        overlay: &image::Overlay,
    ) -> Result<Vec<File>> {
        require(
            self.generation.takes_ram_overlay(),
            "RAM overlays require EXR, EXR Pro or XP5",
        )?;
        let files = self.startup_inputs(source, options, None, Some(overlay), None)?;
        if options.internal_flash {
            boot_files_only(files, &self.update_filename)
        } else {
            Ok(files)
        }
    }
    /// `build_startup_with_options` with checked `patches` applied to the XP5 RAM image before
    /// it is packaged, so the loader's length and CRC checks cover them. A payload past the
    /// image's end grows it. With `internal_flash` the result is the boot files alone, as from
    /// `build_boot_files`.
    pub fn build_startup_with_ram_patches(
        &self,
        source: &[u8],
        options: StartupOptions,
        patches: &ram_patch::RamPatches,
    ) -> Result<Vec<File>> {
        require(
            matches!(self.generation, Generation::Xp5),
            "RAM patches require XP5",
        )?;
        let files = self.startup_inputs(source, options, None, None, Some(patches))?;
        if options.internal_flash {
            boot_files_only(files, &self.update_filename)
        } else {
            Ok(files)
        }
    }
    /// `build_startup_with_options` without the update: exactly the two files the
    /// boot ROM and the loader read, `marble_init.bin` and `ffboot.bin` (an XP5
    /// startup). The update is an independent updater input; this never returns it,
    /// and any other output name is an error rather than silently passed on.
    pub fn build_boot_files(&self, source: &[u8], options: StartupOptions) -> Result<Vec<File>> {
        require(
            !options.alternate_dram_header,
            "Alternate DDR header requires X-Processor Pro SD startup",
        )?;
        let files = self.build_startup_with_options(source, options)?;
        boot_files_only(files, &self.update_filename)
    }
    /// Include the unit's retained storage data in a checked card startup.
    pub fn build_startup_with_storage(
        &self,
        source: &[u8],
        storage: &[u8],
        options: StartupOptions,
    ) -> Result<Vec<File>> {
        require(
            matches!(self.generation, Generation::Xp5),
            "Card storage requires XP5",
        )?;
        self.startup_inputs(source, options, Some(storage), None, None)
    }
    /// Identifies the `FFSYS.BIN` that `build_ota_startup` writes, without the
    /// update: firmwares with the same value share one card's boot files.
    pub fn ota_startup_header(&self) -> Option<String> {
        let packaging = self.packaging.as_ref()?;
        matches!(self.generation, Generation::Exr2).then(|| {
            let identity = serde_json::json!([packaging.header_sha256, packaging.edits]);
            fujimod_firmware::sha256(identity.to_string().as_bytes())
        })
    }
    /// Build the EXR II SD card header and stage 1, without a release loader.
    /// The board's memory setup header is verified against the supplied update;
    /// the stage 1 loader is the same for every EXR II body.
    pub fn build_ota_stage1(&self, source: &[u8]) -> Result<Vec<File>> {
        require(
            matches!(self.generation, Generation::Exr2),
            "OTA startup requires EXR II",
        )?;
        require(
            source.len() == self.source_size,
            "Update size differs from recipe",
        )?;
        image::hash(source, &self.source_sha256)?;
        let packaging = self
            .packaging
            .as_ref()
            .ok_or_else(|| image::Error::Invalid("Missing SD header packaging".into()))?;
        let inverted = fujimod_firmware::invert(source);
        // One universal stage-1 loader for every EXR II body: no early LED
        // table is staged in, so the same FFBOOT.BIN boots any of them.
        let stage1 = include_bytes!("../assets/sd-boot-v2-stage1-sd-card.generated.bin").to_vec();
        packaging.package_bytes(&inverted, packaging.entry, stage1)
    }

    /// Pair the SD card header and stage 1 with the selected release's FM_EXR2.BIN.
    pub fn build_ota_startup(&self, source: &[u8], stage2: &[u8]) -> Result<Vec<File>> {
        let mut files = self.build_ota_stage1(source)?;
        // Leave the final 4 KiB of the staging area for the chain handoff.
        require(
            (1..=0x1f000).contains(&stage2.len()),
            "Invalid FM_EXR2.BIN length",
        )?;
        files.push(File::new("FM_EXR2.BIN", stage2.to_vec())?);
        Ok(files)
    }

    fn startup_inputs(
        &self,
        source: &[u8],
        options: StartupOptions,
        storage: Option<&[u8]>,
        overlay: Option<&image::Overlay>,
        ram_patches: Option<&ram_patch::RamPatches>,
    ) -> Result<Vec<File>> {
        require(
            !options.alternate_dram_header || matches!(self.generation, Generation::Xpp),
            "Alternate DDR header requires X-Processor Pro SD startup",
        )?;
        require(
            overlay.is_none() || self.generation.takes_ram_overlay(),
            "RAM overlays require EXR, EXR Pro or XP5",
        )?;
        require(
            ram_patches.is_none_or(|patches| patches.is_empty())
                || matches!(self.generation, Generation::Xp5),
            "RAM patches require XP5",
        )?;
        require(
            options.hold_units()? == 0 || matches!(self.generation, Generation::Xp5),
            "Success hold requires XP5",
        )?;
        require(
            options.stop == StartupStop::Continue || matches!(self.generation, Generation::Xp5),
            "Diagnostic stop requires XP5",
        )?;
        require(
            !options.prepare_installed_flash || matches!(self.generation, Generation::Xp5),
            "Installed-flash preparation requires XP5",
        )?;
        require(
            (options.stop == StartupStop::Continue && !options.prepare_installed_flash)
                || !options.internal_flash,
            "Diagnostic stops and installed-flash preparation require the XP5 card startup",
        )?;
        require(
            !options.internal_flash
                || (matches!(self.generation, Generation::Xp5) && storage.is_none()),
            "Internal-flash startup requires XP5 and takes no storage image",
        )?;
        require(
            options.fallback_wait_seconds.is_none() || options.internal_flash,
            "The load-failure fallback requires an internal-flash startup",
        )?;
        require(
            source.len() == self.source_size,
            "Update size differs from recipe",
        )?;
        image::hash(source, &self.source_sha256)?;
        let inverted = fujimod_firmware::invert(source);
        let plan = self.plan.as_ref().ok_or_else(|| {
            image::Error::Invalid(format!(
                "Missing RAM image plan: {}",
                self.missing.join(", ")
            ))
        })?;
        let mut files =
            match self.generation {
                Generation::Exr | Generation::ExrPro => {
                    let header = self
                        .packaging
                        .as_ref()
                        .ok_or_else(|| image::Error::Invalid("Missing EXR header".into()))?;
                    let api = self.exr.as_ref().ok_or_else(|| {
                        image::Error::Invalid("Missing EXR filesystem ABI".into())
                    })?;
                    let mut ram = image::transform(&inverted, plan)?;
                    green_led::preserve_loader_green(self, source, &mut ram)?;
                    if let Some(overlay) = overlay {
                        image::overlay(&mut ram, plan, overlay)?;
                    }
                    let mut files = exr::package(api, header, &inverted, plan, ram)?;
                    early_led::stage(self, source, &mut files[1].bytes, 0, 0, 0xffff)?;
                    files
                }
                Generation::Exr2 | Generation::Xpp => {
                    let packaging = self.packaging.as_ref().ok_or_else(|| {
                        image::Error::Invalid("Missing SD header packaging".into())
                    })?;
                    let alternate;
                    let packaging = if options.alternate_dram_header {
                        alternate = rom_sd::alternate_xpp_packaging(&inverted, packaging)?;
                        &alternate
                    } else {
                        packaging
                    };
                    let mut ram = if matches!(self.generation, Generation::Exr2) {
                        let mut ram = image::transform(&inverted, plan)?;
                        exr2::install(plan, &mut ram)?;
                        if let Some(footer) = &self.loader_footer {
                            footer.install(&inverted, plan, &mut ram)?;
                        }
                        if let Some(lamp) = &self.startup_lamp {
                            lamp.install(plan, &mut ram)?;
                        }
                        if let Some(reads) = &self.startup_reads {
                            reads.install(&inverted, plan, &mut ram)?;
                        }
                        if let Some(defaults) = &self.configuration_defaults {
                            defaults.install(&inverted, plan, &mut ram)?;
                        }
                        ram
                    } else {
                        xpp::startup_image(&inverted, plan)?
                    };
                    if self.startup_lamp.is_none() {
                        early_led::image(self, source, &mut ram)?;
                    }
                    packaging.package_bytes(&inverted, plan.entry, ram)?
                }
                Generation::Xp4 => {
                    let cold = self
                        .cold_start
                        .as_ref()
                        .ok_or_else(|| image::Error::Invalid("Missing XP4 cold startup".into()))?;
                    let setup = self
                        .setup
                        .as_ref()
                        .ok_or_else(|| image::Error::Invalid("Missing XP4 DDR setup".into()))?;
                    let api = self.file_api.as_ref().ok_or_else(|| {
                        image::Error::Invalid("Missing Topaz filesystem ABI".into())
                    })?;
                    let mut files = xp4::package(self, source, &inverted, plan, cold, setup, api)?;
                    early_led::stage(
                        self,
                        source,
                        &mut files[0].bytes,
                        api.load_address,
                        xp4::indicator_entry()?,
                        ((api.workspace - setup.linked_sram_base) & !0xfff) as usize - 0x1000,
                    )?;
                    files
                }
                Generation::Xp5 => {
                    let setup = self.xp5.as_ref().ok_or_else(|| {
                        image::Error::Invalid(
                            "Missing XP5 post-setup SD loader and handoff facts".into(),
                        )
                    })?;
                    let mut ram = image::transform(&inverted, plan)?;
                    let cleared = setup
                        .stock_selector
                        .as_ref()
                        .filter(|_| storage.is_none() && !options.internal_flash)
                        .map(|stock| stock.cleared.as_slice());
                    if let Some(overlay) = overlay {
                        if let Some(cleared) = cleared {
                            xp5::refuse_cleared_overlay(overlay, cleared)?;
                        }
                        image::overlay(&mut ram, plan, overlay)?;
                    }
                    if let Some(patches) = ram_patches {
                        if let Some(cleared) = cleared {
                            xp5::refuse_cleared_patches(patches, cleared)?;
                        }
                        patches.apply(&mut ram)?;
                    }
                    require(
                        options.card_end.is_none()
                            || (!options.internal_flash
                                && setup.stock_selector.is_some()
                                && storage.is_none()),
                        "A card end requires a stock-selector startup",
                    )?;
                    require(
                        options.transfer_clock_divider.is_none()
                            || (!options.internal_flash
                                && setup.stock_selector.is_some()
                                && storage.is_none()),
                        "A transfer clock divider requires a stock-selector startup",
                    )?;
                    let mut bound = setup.clone();
                    if let (Some(divider), Some(stock)) = (
                        options.transfer_clock_divider,
                        bound.stock_selector.as_mut(),
                    ) {
                        stock.transfer_clock_divider = Some(divider);
                    }
                    let setup = &bound;
                    if options.internal_flash {
                        xp5::package_internal_flash(
                            &inverted,
                            setup,
                            ram,
                            options.hold_units()?,
                            options.fallback_wait_seconds,
                        )?
                    } else if options.prepare_installed_flash
                        && storage.is_none()
                        && setup.card_boot.is_some()
                    {
                        // A recipe with card-resident setup, started with the installed flash
                        // attached and no unit storage image: the full RAM image alone. A recipe
                        // that also names a stock-selector startup (X100VI 1.31) keeps this
                        // build for the option and takes the stock selector without it.
                        xp5::package_flash_attached(
                            &inverted,
                            setup,
                            ram,
                            options.hold_units()?,
                            options.stop,
                        )?
                    } else if setup.stock_selector.is_some() && storage.is_none() {
                        // The recipe's own startup: the preloaded selector does not boot this body.
                        xp5::package_stock_selector(
                            &inverted,
                            setup,
                            ram,
                            options.hold_units()?,
                            options.stop,
                            options.card_end,
                        )?
                    } else {
                        xp5::package_with_storage(
                            &inverted,
                            setup,
                            Some(ram),
                            options.hold_units()?,
                            options.stop,
                            options.prepare_installed_flash,
                            storage,
                        )?
                    }
                }
            };
        require(
            !files
                .iter()
                .any(|f| f.name.eq_ignore_ascii_case(&self.update_filename)),
            "DAT filename collides with boot files",
        )?;
        if let Some(contract) = &self.updater {
            let ram_filename = if matches!(self.generation, Generation::Exr | Generation::ExrPro) {
                "ffuser.bin"
            } else {
                "ffboot.bin"
            };
            let ram = files
                .iter()
                .find(|f| f.name.eq_ignore_ascii_case(ram_filename))
                .ok_or_else(|| {
                    image::Error::Invalid("Missing RAM image for updater proof".into())
                })?;
            contract.verify(&ram.bytes, options.card_end.is_some())?;
        }
        files.push(File::new(&self.update_filename, source.to_vec())?);
        Ok(files)
    }
}
/// The only files `build_boot_files` returns.
const BOOT_FILES: [&str; 2] = ["marble_init.bin", "ffboot.bin"];

/// Drop the update from `files` and require exactly the boot files, once each, in that order.
fn boot_files_only(files: Vec<File>, update_filename: &str) -> Result<Vec<File>> {
    let mut boot = Vec::new();
    for file in files {
        if file.name.eq_ignore_ascii_case(update_filename) {
            continue;
        }
        require(
            BOOT_FILES.contains(&file.name.as_str()),
            "A startup output is neither a boot file nor the update",
        )?;
        boot.push(file);
    }
    require(
        boot.iter().map(|f| f.name.as_str()).eq(BOOT_FILES),
        "A startup lacks one of its boot files",
    )?;
    Ok(boot)
}

#[derive(Debug, Serialize)]
pub struct Availability {
    pub firmware_id: String,
    pub generation: Option<Generation>,
    pub can_build: bool,
    pub missing: Vec<String>,
    pub output_filenames: Vec<String>,
    pub sd_boot_combination: Option<serde_json::Value>,
    pub firmware_update: Option<serde_json::Value>,
    /// The system card turns the green lamp on during SD startup.
    pub system_startup_lamp: bool,
    /// See `Recipe::ota_startup_header`.
    pub ota_startup_header: Option<String>,
}
pub fn availability(firmware_id: &str) -> Result<Availability> {
    let id = firmware_id;
    let recipe = Recipe::bundled(id)?;
    let sd_boot_combination = recipe.as_ref().and_then(|r| r.sd_boot_combination.clone());
    let firmware_update = recipe.as_ref().and_then(|r| r.firmware_update.clone());
    let missing = recipe
        .as_ref()
        .map(|r| r.missing_facts())
        .unwrap_or_else(|| vec!["recovery recipe".into()]);
    let mut output_filenames = Vec::new();
    if let Some(recipe) = &recipe {
        match recipe.generation {
            Generation::Exr | Generation::ExrPro | Generation::Exr2 | Generation::Xpp => {
                if let Some(packaging) = &recipe.packaging {
                    output_filenames.extend([
                        packaging.header_filename.clone(),
                        packaging.image_filename.clone(),
                    ]);
                }
                if matches!(recipe.generation, Generation::Exr | Generation::ExrPro) {
                    output_filenames.push("ffuser.bin".into());
                }
            }
            Generation::Xp4 => output_filenames.extend(["ffinit.bin".into(), "ffboot.bin".into()]),
            Generation::Xp5 => {
                output_filenames.extend(["marble_init.bin".into(), "ffboot.bin".into()])
            }
        }
        output_filenames.push(recipe.update_filename.clone());
    }
    let system_startup_lamp = recipe
        .as_ref()
        .is_some_and(|r| !matches!(r.generation, Generation::Xp5));
    let ota_startup_header = recipe.as_ref().and_then(Recipe::ota_startup_header);
    Ok(Availability {
        firmware_id: id.into(),
        generation: recipe.map(|r| r.generation),
        system_startup_lamp,
        can_build: missing.is_empty(),
        missing,
        output_filenames,
        sd_boot_combination,
        firmware_update,
        ota_startup_header,
    })
}

#[cfg(test)]
mod tests;
