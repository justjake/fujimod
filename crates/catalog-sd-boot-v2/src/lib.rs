//! Generated facts for XP5 SD boot v2: run the installed firmware and patch it in RAM.
//!
//! A loader on the SD card copies the installed header and setup from serial NOR,
//! runs them and redirects the reset stage's section 4 load to a stub that patches
//! the loaded section. Nothing writes internal flash and the SD card holds no
//! firmware image: this document records only addresses, sizes, stock words and
//! CRC-32 values, and the card's mod file carries the stock value of each word it
//! changes. Flash controller, lamp, SD board, stack and continuation stay in
//! the XP5 recovery recipe.
use serde::{Deserialize, Serialize};

pub const SD_BOOT_V2_SCHEMA_URI: &str =
    "https://fujimod.com/schemas/sd-boot-v2.generated.schema.json";

/// The staging buffer starts on a multiple of this.
const STAGING_ALIGNMENT: u64 = 0x100_0000;

/// SD boot v2 facts of one firmware.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(missing_as_null)
)]
pub struct FirmwareSdBootV2 {
    /// Schema identifying the generated document.
    #[serde(rename = "$schema")]
    pub schema_uri: String,
    /// Document version.
    pub schema: u32,
    /// Stable document identity.
    pub id: String,
    /// Firmware these facts were read from.
    pub firmware_id: String,
    /// SHA-256 of that firmware update file.
    pub update_sha256: String,
    /// Update file offset of flash offset zero.
    pub update_offset: u64,
    /// The flash header the boot ROM reads.
    pub header: FlashExtent,
    /// The setup stage the header names.
    pub setup: LoadedExtent,
    /// The setup bootstrap's call of its initializer, which the loader redirects.
    pub initializer_call: StockWord,
    /// The reset stage the setup copies to RAM.
    pub reset_stage: LoadedExtent,
    /// The reset stage's load of section 4.
    pub section4_load: Section4Load,
    /// Where section 4 is loaded and stored.
    pub section4: Section4,
    /// Every RAM extent the section table declares, BSS and overlay arena included.
    pub sections: Vec<SectionExtent>,
    /// DRAM the loader may place a resident image in; no section overlaps it.
    pub resident_region: Extent,
}

/// A flash range and the CRC-32 of its bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(missing_as_null)
)]
pub struct FlashExtent {
    /// Flash offset.
    pub flash_offset: u64,
    /// Bytes.
    pub size: u64,
    /// CRC-32 of the bytes.
    pub crc32: u32,
}

/// A flash range that is copied to memory before it runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(missing_as_null)
)]
pub struct LoadedExtent {
    /// Flash offset.
    pub flash_offset: u64,
    /// Bytes.
    pub size: u64,
    /// Address it is copied to.
    pub load_address: u64,
    /// CRC-32 of the bytes.
    pub crc32: u32,
}

/// One stock instruction word.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(missing_as_null)
)]
pub struct StockWord {
    /// Its address.
    pub address: u64,
    /// Its value.
    pub word: u32,
}

/// A memory range.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(missing_as_null)
)]
pub struct Extent {
    /// First byte.
    pub address: u64,
    /// Bytes.
    pub size: u64,
}

/// Offsets from the start of the reset stage.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(missing_as_null)
)]
pub struct Section4Load {
    /// The decode routine that loads section 4.
    pub decode: u64,
    /// The one call of it.
    pub call_site: u64,
    /// The call's stock word.
    pub call_word: u32,
    /// No-operation words the loader may replace with its stub; `address` is an offset too.
    pub padding: Extent,
}

/// Section 4, the one section patched as it is loaded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(missing_as_null)
)]
pub struct Section4 {
    /// Address it is loaded to.
    pub load_address: u64,
    /// Loaded bytes.
    pub size: u64,
    /// Flash offset of its stored form.
    pub flash_offset: u64,
    /// Stored bytes.
    pub flash_size: u64,
}

/// One extent of the section table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(missing_as_null)
)]
pub struct SectionExtent {
    /// Section name.
    pub id: String,
    /// First byte.
    pub address: u64,
    /// Bytes.
    pub size: u64,
}

fn overlaps(a: u64, a_size: u64, b: u64, b_size: u64) -> bool {
    a < b.saturating_add(b_size) && b < a.saturating_add(a_size)
}

impl FirmwareSdBootV2 {
    pub fn validate(&self) -> Result<(), String> {
        fujimod_catalog_identity::validate_id(&self.id)?;
        fujimod_catalog_identity::validate_id(&self.firmware_id)?;
        fujimod_catalog_identity::validate_sha256(&self.update_sha256)?;
        let fail = |message: &str| Err(format!("SD boot v2 facts {}: {message}", self.id));
        if self.schema_uri != SD_BOOT_V2_SCHEMA_URI || self.schema != 1 {
            return fail("unsupported schema");
        }
        // The loader holds the id in 32 NUL-padded bytes.
        if self.firmware_id.len() >= 32 {
            return fail("firmware id too long for the loader");
        }
        if self.header.flash_offset != 0
            || self.header.size == 0
            || self.setup.flash_offset != self.header.size
            || self.setup.size == 0
            || !self.setup.size.is_multiple_of(4)
            || self.reset_stage.size == 0
            || !self.reset_stage.size.is_multiple_of(4)
        {
            return fail("header, setup or reset stage extent differs");
        }
        let load = &self.section4_load;
        let reset = self.reset_stage.size;
        let padding_end = load.padding.address.saturating_add(load.padding.size);
        // A64 `bl` from the call site to the decode.
        let branch = 0x9400_0000
            | (((load.decode as i64 - load.call_site as i64) >> 2) as u32 & 0x03ff_ffff);
        if !load.call_site.is_multiple_of(4)
            || load.call_site.saturating_add(4) > reset
            || load.decode >= reset
            || load.call_word != branch
            || load.padding.size == 0
            || padding_end > reset
            || overlaps(load.call_site, 4, load.padding.address, load.padding.size)
        {
            return fail("section 4 load differs");
        }
        let section = &self.section4;
        if section.size < 4
            || section.load_address.saturating_add(section.size) > u64::from(u32::MAX)
            || !self.sections.iter().any(|row| {
                !row.id.ends_with(" bss")
                    && row.address == section.load_address
                    && row.size == section.size
            })
        {
            return fail("section 4 differs from the section table");
        }
        let region = &self.resident_region;
        if region.size == 0 || !region.address.is_multiple_of(16) || !region.size.is_multiple_of(16)
        {
            return fail("resident region unaligned");
        }
        if overlaps(
            region.address,
            region.size,
            self.reset_stage.load_address,
            reset,
        ) || self
            .sections
            .iter()
            .any(|row| overlaps(region.address, region.size, row.address, row.size))
        {
            return fail("resident region overlaps the firmware");
        }
        Ok(())
    }

    /// DRAM where the loader reads its file to before the reset stage runs: the
    /// first 16 MiB boundary above the reset stage, every section extent and the
    /// resident region. The firmware has loaded nothing at that point and uses
    /// that memory only afterwards. Large enough for a full resident region and
    /// its word list.
    pub fn staging(&self) -> Extent {
        let end = self
            .sections
            .iter()
            .map(|row| row.address.saturating_add(row.size))
            .chain([
                self.reset_stage.load_address + self.reset_stage.size,
                self.resident_region.address + self.resident_region.size,
            ])
            .max()
            .unwrap_or(0);
        Extent {
            address: end.next_multiple_of(STAGING_ALIGNMENT),
            size: (2 * self.resident_region.size + 0x1000).next_multiple_of(0x10_0000),
        }
    }
}
