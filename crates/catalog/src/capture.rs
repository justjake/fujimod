//! Generated flash-read contracts and safely readable camera-state regions.
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
pub const FLASH_SCHEMA_URI: &str = "https://fujimod.com/schemas/flash.generated.schema.json";
pub const STATE_SCHEMA_URI: &str = "https://fujimod.com/schemas/state.generated.schema.json";

/// Stock flash-read contract for one firmware.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct FirmwareFlash {
    /// Schema identifying this generated document.
    #[serde(rename = "$schema")]
    pub schema_uri: String,
    /// Document version.
    pub schema: u32,
    /// Stable document identity.
    pub id: String,
    /// Firmware whose bytes establish this contract.
    pub firmware_id: String,
    /// Installed device type and any identity established by the stock driver.
    pub device: FlashDevice,
    /// Reader source span: CPU aperture or physical NAND byte offsets.
    pub window: FlashRange,
    /// CPU-mapped portion that the firmware's E1 source may read directly.
    /// Present only when the flash locator establishes a memory aperture;
    /// live E1 reads still qualify it against the update-backed control bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub e1_window: Option<FlashRange>,
    /// Update packaging that supplies comparison bytes.
    pub update_image: FlashUpdateImage,
    /// Stock reader ABI and alignment, absent for a mapped-E1-only contract.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reader: Option<FlashReader>,
    /// Processor-specific payload transport, absent when unresolved.
    pub transport: Option<String>,
    /// Stock instruction spans checked before running the reader.
    pub code_ranges: Vec<FlashCodeRange>,
    /// Live driver preconditions.
    pub state_checks: Vec<FlashStateCheck>,
    /// Initial update-backed control read.
    pub control: FlashControl,
}

/// Installed internal storage.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct FlashDevice {
    /// Serial NAND, serial NOR or raw NAND.
    pub kind: String,
    /// Six lowercase hexadecimal JEDEC digits in wire order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jedec_id: Option<String>,
    /// Manufacturer and part number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
}

/// Half-open reader source span.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct FlashRange {
    /// First source address or physical byte offset.
    pub address: u64,
    /// Length in bytes.
    pub size: u64,
}

/// Mapping from update file bytes to flash offsets.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct FlashUpdateImage {
    /// File offset corresponding to flash offset zero.
    pub dat_offset: u64,
    /// Bytewise XOR applied to update bytes.
    pub xor: u8,
}

/// Stock eight-argument page read: (page, count, destination, controller_mode,
/// event_mode, timeout_ms, NULL observer, zero-initialized progress word).
/// The caller must acquire `lock` before the read and call `unlock` afterward.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct NandPageReader {
    pub page_bytes: u32,
    pub pages_per_block: u32,
    pub destination_alignment: u32,
    pub controller_mode: u32,
    pub event_mode: u32,
    pub timeout_ms: u32,
    /// Qualified burst bound; callers also stop at erase-block boundaries.
    pub max_pages_per_call: u32,
    pub lock: u64,
    pub unlock: u64,
}

/// Stock read request ABI.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct FlashReader {
    /// Symbol used to link the payload.
    pub symbol: String,
    /// Required destination, source and size alignment.
    pub alignment: u32,
    /// Parallel NAND page ABI, absent for memory-window readers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nand: Option<NandPageReader>,
    /// Driver RAM the stock reader uses beside the caller's destination,
    /// absent when the contract does not establish it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scratch: Option<FlashReaderScratch>,
    /// Driver word naming the flash part the driver identified, absent when
    /// the contract does not establish it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<FlashReaderPart>,
    /// Geometry words a driver without part identification sets from fixed
    /// routines, in place of `part`; empty when the contract does not
    /// establish them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub geometry: Vec<FlashReaderGeometry>,
}

/// A driver geometry word and every value its fixed routine can return.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct FlashReaderGeometry {
    /// Role of the word: page, subsector or sector size.
    pub name: String,
    /// CPU address of the word.
    pub address: u64,
    /// The values the routine that sets it can return, ascending.
    pub values: Vec<u64>,
}

/// Driver RAM a stock reader reads, writes and stages data in. The staging
/// buffer is located at run time through two words of the driver state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct FlashReaderScratch {
    /// Driver state the reader path uses.
    pub state: FlashRange,
    /// Word in `state` holding the staging buffer's CPU address.
    pub pointer: u64,
    /// Word in `state` holding the staging buffer's size in bytes.
    pub size: u64,
}

/// The driver word holding the active flash part descriptor. The driver's
/// identification stores one of `descriptors` there, chosen by the part it
/// finds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct FlashReaderPart {
    /// CPU address of the word.
    pub address: u64,
    /// CPU addresses of the part descriptors the identification stores, ascending.
    pub descriptors: Vec<u64>,
}

/// Stock instruction range.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct FlashCodeRange {
    /// Role of these instructions.
    pub name: String,
    /// First CPU address.
    pub address: u64,
    /// Length in bytes.
    pub size: u64,
}

/// Driver state that must match before reading.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct FlashStateCheck {
    /// Meaning of the state.
    pub name: String,
    /// CPU address.
    pub address: u64,
    /// Word width in bytes.
    pub size: u32,
    /// Required little-endian value.
    pub value: u64,
}

/// Update-backed initial read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct FlashControl {
    /// Offset in the flash window.
    pub offset: u64,
    /// Length in bytes.
    pub size: u64,
    /// SHA-256 of the same bytes in the decoded update image.
    pub sha256: String,
}

/// Safely readable regions captured as camera state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct FirmwareState {
    /// Schema identifying this generated document.
    #[serde(rename = "$schema")]
    pub schema_uri: String,
    /// Document version.
    pub schema: u32,
    /// Stable document identity.
    pub id: String,
    /// Firmware whose bytes establish this contract.
    pub firmware_id: String,
    /// Capture order. Device registers with read side effects are excluded.
    pub regions: Vec<StateRegion>,
}

/// One safely readable CPU-visible region.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
#[cfg_attr(
    all(target_arch = "wasm32", not(target_os = "emscripten")),
    derive(tsify::Tsify),
    tsify(hashmap_as_object, missing_as_null)
)]
pub struct StateRegion {
    /// Region identity.
    pub name: String,
    /// First CPU address.
    pub address: u64,
    /// Length in bytes.
    pub size: u64,
    /// Read twice and require equal bytes.
    pub constant: bool,
}

fn extent(address: u64, size: u64) -> Result<(), String> {
    if size == 0 || address.checked_add(size).is_none() {
        return Err("invalid capture extent".into());
    }
    Ok(())
}
fn identity(
    uri: &str,
    expected: &str,
    schema: u32,
    id: &str,
    firmware: &str,
) -> Result<(), String> {
    fujimod_catalog_identity::validate_id(id)?;
    fujimod_catalog_identity::validate_id(firmware)?;
    if uri != expected || schema != 1 {
        return Err("invalid capture document schema".into());
    }
    Ok(())
}
impl FirmwareFlash {
    /// Validate bounded ranges, reader alignment and update comparison geometry.
    pub fn validate(&self) -> Result<(), String> {
        identity(
            &self.schema_uri,
            FLASH_SCHEMA_URI,
            self.schema,
            &self.id,
            &self.firmware_id,
        )?;
        extent(self.window.address, self.window.size)?;
        if let Some(e1) = &self.e1_window {
            extent(e1.address, e1.size)?;
            let end = e1.address.checked_add(e1.size);
            if e1.size == 0
                || e1.address < self.window.address
                || end.is_none_or(|end| {
                    end > self.window.address + self.window.size || end > (1u64 << 32)
                })
            {
                return Err("invalid direct E1 flash window".into());
            }
        }
        let raw_nand = self.device.kind == "raw-nand";
        let mapped_only =
            self.e1_window.is_some() && self.reader.is_none() && self.transport.is_none();
        // Stock-reader transports read through the firmware driver, which
        // needs no part identity from the contract.
        let identity_unresolved = self.device.kind == "serial-nor"
            && self.device.jedec_id.is_none()
            && self.device.part.is_none()
            && matches!(
                self.transport.as_deref(),
                Some("xpp-cmd-callback" | "xp4-stock-query")
            );
        if !matches!(
            self.device.kind.as_str(),
            "serial-nand" | "serial-nor" | "raw-nand"
        ) || self.device.jedec_id.as_ref().is_some_and(|id| {
            id.len() != 6
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        }) || self
            .device
            .part
            .as_ref()
            .is_some_and(|part| part.is_empty())
            || (!raw_nand
                && !mapped_only
                && !identity_unresolved
                && (self.device.jedec_id.is_none() || self.device.part.is_none()))
            || self.reader.as_ref().is_some_and(|reader| {
                reader.symbol.is_empty() || !reader.alignment.is_power_of_two()
            })
            || (!mapped_only && self.reader.is_none())
            || (!mapped_only && self.code_ranges.is_empty())
            || (!mapped_only && self.state_checks.is_empty())
            || self
                .transport
                .as_ref()
                .is_some_and(|transport| transport.is_empty())
            || mapped_only && self.device.kind != "serial-nor"
        {
            return Err("invalid flash device or reader contract".into());
        }
        let nand_reader = self.reader.as_ref().and_then(|reader| reader.nand.as_ref());
        match (nand_reader, raw_nand) {
            (Some(nand), true) => {
                if self.window.address != 0
                    || !matches!(
                        (nand.page_bytes, nand.pages_per_block),
                        (512, 32) | (2048, 64)
                    )
                    || nand.destination_alignment != 32
                    || nand.controller_mode != 0
                    || nand.event_mode != 0
                    || nand.timeout_ms == 0
                    || nand.max_pages_per_call == 0
                    || nand.max_pages_per_call > nand.pages_per_block
                    || self.reader.as_ref().map(|reader| reader.alignment) != Some(nand.page_bytes)
                    || ![nand.lock, nand.unlock]
                        .iter()
                        .all(|address| self.code_ranges.iter().any(|r| r.address == *address))
                {
                    return Err("invalid corrected NAND page ABI".into());
                }
            }
            (None, false) => {}
            _ => return Err("NAND reader ABI and device kind differ".into()),
        }
        let alignment = u64::from(self.reader.as_ref().map_or(1, |reader| reader.alignment));
        if self.e1_window.as_ref().is_some_and(|e1| {
            !e1.address.is_multiple_of(alignment) || !e1.size.is_multiple_of(alignment)
        }) || !self.window.address.is_multiple_of(alignment)
            || !self.window.size.is_multiple_of(alignment)
            || !self.control.offset.is_multiple_of(alignment)
            || !self.control.size.is_multiple_of(alignment)
            || self.control.size == 0
            || !valid_sha256(&self.control.sha256)
            || self
                .control
                .offset
                .checked_add(self.control.size)
                .is_none_or(|end| end > self.window.size)
        {
            return Err("invalid flash control geometry".into());
        }
        if let Some(e1) = &self.e1_window {
            let control_start = self.window.address + self.control.offset;
            let control_end = control_start + self.control.size;
            if control_start < e1.address || control_end > e1.address + e1.size {
                return Err("flash control extent is outside the direct E1 window".into());
            }
        }
        let mut names = BTreeSet::new();
        for range in &self.code_ranges {
            extent(range.address, range.size)?;
            if range.name.is_empty() || !names.insert(&range.name) {
                return Err("repeated or empty flash code role".into());
            }
        }
        if self
            .reader
            .as_ref()
            .is_some_and(|reader| !names.contains(&reader.symbol))
        {
            return Err("stock reader is not checked".into());
        }
        if let Some(scratch) = self
            .reader
            .as_ref()
            .and_then(|reader| reader.scratch.as_ref())
        {
            extent(scratch.state.address, scratch.state.size)?;
            let state_end = scratch.state.address + scratch.state.size;
            if [scratch.pointer, scratch.size].iter().any(|word| {
                !word.is_multiple_of(4) || *word < scratch.state.address || word + 4 > state_end
            }) || scratch.pointer == scratch.size
                || state_end > 1 << 32
            {
                return Err("invalid stock reader scratch".into());
            }
        }
        if let Some(part) = self.reader.as_ref().and_then(|reader| reader.part.as_ref()) {
            extent(part.address, 4)?;
            if !part.address.is_multiple_of(4)
                || part.address + 4 > 1 << 32
                || part.descriptors.is_empty()
                || !part.descriptors.is_sorted_by(|a, b| a < b)
                || part.descriptors.iter().any(|&d| d == 0 || d >= 1 << 32)
            {
                return Err("invalid stock reader part descriptor".into());
            }
        }
        for check in &self.state_checks {
            extent(check.address, u64::from(check.size))?;
            if check.name.is_empty()
                || !matches!(check.size, 1 | 2 | 4 | 8)
                || (check.size < 8 && check.value >= (1u64 << (check.size * 8)))
            {
                return Err("invalid flash state check".into());
            }
        }
        Ok(())
    }
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}
impl FirmwareState {
    /// Validate unique, nonoverlapping ranges and address arithmetic.
    pub fn validate(&self) -> Result<(), String> {
        identity(
            &self.schema_uri,
            STATE_SCHEMA_URI,
            self.schema,
            &self.id,
            &self.firmware_id,
        )?;
        if self.regions.is_empty() {
            return Err("empty state capture".into());
        }
        let mut names = BTreeSet::new();
        let mut spans = vec![];
        for region in &self.regions {
            extent(region.address, region.size)?;
            if region.name.is_empty() || !names.insert(&region.name) {
                return Err("repeated or empty state region".into());
            }
            spans.push((region.address, region.address + region.size));
        }
        spans.sort_unstable();
        if spans.windows(2).any(|p| p[0].1 > p[1].0) {
            return Err("overlapping state regions".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn state(regions: Vec<StateRegion>) -> FirmwareState {
        FirmwareState {
            schema_uri: STATE_SCHEMA_URI.into(),
            schema: 1,
            id: "test-state".into(),
            firmware_id: "test".into(),
            regions,
        }
    }
    fn region(address: u64, size: u64) -> StateRegion {
        StateRegion {
            name: format!("region-{address}"),
            address,
            size,
            constant: false,
        }
    }
    #[test]
    fn rejects_empty_overlapping_wrapping_and_duplicate_regions() {
        assert!(state(vec![]).validate().is_err());
        assert!(state(vec![region(0, 0)]).validate().is_err());
        assert!(state(vec![region(u64::MAX, 2)]).validate().is_err());
        assert!(
            state(vec![region(0, 16), region(8, 16)])
                .validate()
                .is_err()
        );
        assert!(
            state(vec![region(0, 16), region(0, 16)])
                .validate()
                .is_err()
        );
        assert!(
            state(vec![region(0, 16), region(16, 16)])
                .validate()
                .is_ok()
        );
    }
}
