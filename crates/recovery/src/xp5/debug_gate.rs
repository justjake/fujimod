//! XP5 debug gate SD card: the card startup with stock's configuration byte reader replaced,
//! in RAM only, by one that answers 1 for key `0xF7`. Every other key reads the configuration
//! as stock does, and no flash is written.
use super::{CodeProof, branch};
use crate::image::{self, Edit, File, Overlay, OverlayRegion, Result, extent, require, word};
use crate::{Generation, Recipe, StartupOptions};
use serde::Deserialize;

const KEY: u32 = 0xf7;
/// Offset in the gate region of the branch that stock's reader is redirected to.
const ENTRY: u64 = 0x3c;

/// What one firmware declares for the gate. The reader must be in code that the card startup
/// loads from the SD card, or the gate never runs.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Gate {
    firmware_id: String,
    /// Stock's `reader(key) -> u8`: the byte at `map_key(key)` of the configuration.
    reader: CodeProof,
    map_key: CodeProof,
    /// Address of the 64-bit pointer to the configuration in RAM.
    configuration_pointer: u32,
    /// Where the gate goes: unused zero bytes of the RAM image.
    region: u64,
}

fn bundled(firmware_id: &str) -> Result<Option<Gate>> {
    let gates: Vec<Gate> = serde_json::from_str(include_str!(
        "../../../../catalog/recovery/debug-gates.json"
    ))
    .map_err(|e| image::Error::Invalid(e.to_string()))?;
    Ok(gates.into_iter().find(|g| g.firmware_id == firmware_id))
}

/// The gate's code, followed by its record: the branch's address, the reader's replacement and
/// the replaced instruction.
fn region(gate: &Gate, replaced: u32) -> Result<Vec<u8>> {
    let base = gate.region;
    let pointer = gate.configuration_pointer;
    let code: [u32; 16] = [
        0x7100001f | KEY << 10,                                  // cmp w0, #KEY
        0x54000061,                                              // b.ne 1f
        0x52800020,                                              // mov w0, #1
        0xd65f03c0,                                              // ret
        0xa9be7bfd,                                              // 1: stp x29, x30, [sp, #-32]!
        0x52800008 | (pointer & 0xffff) << 5,                    // mov w8, #pointer[15:0]
        0xf9000bf3,                                              // str x19, [sp, #16]
        0x910003fd,                                              // mov x29, sp
        0x72a00008 | (pointer >> 16) << 5, // movk w8, #pointer[31:16], lsl #16
        0xf9400113,                        // ldr x19, [x8]
        branch(base + 0x28, gate.map_key.address as u64, true)?, // bl map_key
        0x38604a60,                        // ldrb w0, [x19, w0, uxtw]
        0xf9400bf3,                        // ldr x19, [sp, #16]
        0xa8c27bfd,                        // ldp x29, x30, [sp], #32
        0xd65f03c0,                        // ret
        branch(base + ENTRY, base, false)?, // the reader's replacement: b to the start
    ];
    let mut bytes: Vec<u8> = code.iter().flat_map(|w| w.to_le_bytes()).collect();
    for value in [base + ENTRY, base, u64::from(replaced)] {
        bytes.extend(value.to_le_bytes());
    }
    Ok(bytes)
}

fn overlay(gate: &Gate, ram: &[u8]) -> Result<Overlay> {
    for proof in [&gate.reader, &gate.map_key] {
        image::hash(extent(ram, proof.address, proof.size)?, &proof.sha256)?;
    }
    let old = word(ram, gate.reader.address)?;
    Ok(Overlay {
        regions: vec![OverlayRegion {
            name: "debug gate".into(),
            address: gate.region as usize,
            bytes: region(gate, old)?,
        }],
        edits: vec![Edit {
            address: gate.reader.address,
            old,
            new: branch(gate.reader.address as u64, gate.region + ENTRY, false)?,
            what: "debug gate reader".into(),
        }],
    })
}

impl Recipe {
    /// The SD card startup files with the debug gate, for a firmware that declares one. A
    /// startup that keeps the installed flash attached yields the boot files alone.
    pub fn build_debug_gate(&self, source: &[u8]) -> Result<Vec<File>> {
        require(
            matches!(self.generation, Generation::Xp5),
            "The debug gate requires XP5",
        )?;
        let gate = bundled(&self.firmware_id)?.ok_or_else(|| {
            image::Error::Invalid(format!("{} declares no debug gate", self.firmware_id))
        })?;
        require(
            source.len() == self.source_size,
            "Update size differs from recipe",
        )?;
        image::hash(source, &self.source_sha256)?;
        let plan = self
            .plan
            .as_ref()
            .ok_or_else(|| image::Error::Invalid("Missing RAM plan".into()))?;
        let ram = image::transform(&fujimod_firmware::invert(source), plan)?;
        let options = StartupOptions {
            internal_flash: self
                .xp5
                .as_ref()
                .is_some_and(|s| s.card_boot.is_some() && s.stock_selector.is_none()),
            ..StartupOptions::default()
        };
        self.build_startup_with_overlay(source, options, &overlay(&gate, &ram)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_xs20_gate_is_the_one_started_on_the_camera() {
        let gate = bundled("xs20-330").unwrap().unwrap();
        let replaced = 0xa9be7bfd;
        let bytes = region(&gate, replaced).unwrap();
        assert_eq!(
            fujimod_firmware::sha256(&bytes),
            "66f7330091eb426a5cb6fff58d0d1421957a58fe832c06a9cff1afbf54039afa"
        );
        assert_eq!(
            branch(gate.reader.address as u64, gate.region + ENTRY, false).unwrap(),
            0x17dfeed7
        );
    }

    #[test]
    fn a_reader_that_differs_from_the_declared_code_is_refused() {
        let gate = bundled("xs20-330").unwrap().unwrap();
        let ram = vec![0; gate.reader.address + gate.reader.size];
        assert!(overlay(&gate, &ram).is_err());
    }

    #[test]
    fn a_firmware_without_a_declared_gate_is_refused() {
        let recipe = Recipe::bundled("xt5-431").unwrap().unwrap();
        let error = recipe.build_debug_gate(&[]).unwrap_err().to_string();
        assert!(error.contains("declares no debug gate"), "{error}");
    }

    #[test]
    fn the_x100vi_gate_is_declared_and_builds_a_valid_veneer() {
        let gate = bundled("x100vi-131").unwrap().unwrap();
        assert_eq!(gate.reader.address, 0x0156_9778);
        assert_eq!(gate.map_key.address, 0x0156_9674);
        assert_eq!(gate.configuration_pointer, 0x0211_c1c8);
        assert_eq!(gate.region, 0x00e2_0000);
        let bytes = region(&gate, 0xa9be_7bfd).unwrap();
        assert_eq!(bytes.len(), 88);
        assert!(branch(gate.reader.address as u64, gate.region + ENTRY, false).is_ok());
    }
}
