//! Reset through the X-Processor 4 boot ROM (emulator only).
//!
//! The application start enters the stock loader with the images it places already in DRAM. This
//! start resets every core at the boot ROM's reset vector instead, as the cores leave reset, with
//! the ROM and the boot SRAM as plain memory and the NOR the ROM boots stage one from. The ROM
//! reads its boot-source strap and either boots that flash or loads the SD card's first stage.
//!
//! Everything the ROM and the first stage need beyond the application board comes from the
//! firmware's ROM start facts (`rom-start.generated.json`): the ROM's identity, the strap word
//! each boot source presents, the register ranges the first stage writes that no device owns, the
//! fixed words it reads back as DDR training results, and the power-controller registers at reset.
//! Each is a declared input with its basis in the catalog; none is read from the running program.
use fujimod_catalog::{reference::ResolvedSelection, rom_start::FirmwareRomStart};
use fujimod_catalog_resolution::ResolvedConfiguration;
use fujimod_emulator_cpu::{Register, arm};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// The boot ROM window: every core's reset vector is its first word.
pub(crate) const ROM_BASE: u64 = 0xfff0_0000;
pub(crate) const ROM_SIZE: usize = 0x8000;
/// The boot SRAM the ROM loads stage one (or the card's first stage) to and runs it from.
pub(crate) const SRAM_BASE: u64 = 0xfff1_0000;
pub(crate) const SRAM_SIZE: u64 = 0x2_0000;
/// The ROM's delay routine waits on the PMU cycle counter. Cycles per device tick are declared
/// to match the board's instruction rate, not measured.
const PMU_CYCLES_PER_TICK: u64 = 24;
/// Memory permissions of the ROM (read, execute) and the SRAM (read, write, execute).
const ROM_PERMISSIONS: u32 = 5;
const SRAM_PERMISSIONS: u32 = 7;

/// Which source the boot-source strap selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootSource {
    /// The body's SD-boot buttons are held at power-on: the ROM loads the card's first stage.
    SdCard,
    /// No button is held: the ROM boots stage one from the serial flash.
    SerialFlash,
}

/// A checked boot ROM and the firmware's ROM start facts.
pub(crate) struct RomStart {
    rom: Vec<u8>,
    facts: FirmwareRomStart,
    /// The strap block's base and size, from the processor's block list.
    strap: (u64, u64),
    source: BootSource,
}

impl RomStart {
    /// Read the boot ROM (plain or zstd-compressed), check it against the firmware's ROM start
    /// facts and find the strap block they name.
    pub fn load(
        resolved: &ResolvedConfiguration,
        rom: crate::FirmwareFile,
        source: BootSource,
    ) -> Result<Self, String> {
        let firmware = &resolved.reference.firmware.id;
        let facts = resolved
            .reference
            .rom_start
            .clone()
            .ok_or_else(|| format!("firmware {firmware} declares no ROM start facts"))?;
        facts.validate()?;
        let block = resolved
            .reference
            .soc
            .blocks
            .iter()
            .find(|block| block.id == facts.boot_strap.block_id)
            .ok_or_else(|| {
                format!(
                    "the ROM start of {firmware} names strap block {}, which the processor lacks",
                    facts.boot_strap.block_id
                )
            })?;
        let strap = (block.base, block.size);
        let captured = rom.read(crate::firmware_file::MAX_BYTES)?;
        Self::new(captured, facts, strap, source)
    }

    fn new(
        captured: Vec<u8>,
        facts: FirmwareRomStart,
        strap: (u64, u64),
        source: BootSource,
    ) -> Result<Self, String> {
        if captured.len() != ROM_SIZE {
            return Err(format!(
                "boot ROM is {} bytes, the XP4 boot ROM window is {ROM_SIZE}",
                captured.len()
            ));
        }
        let digest = format!("{:x}", Sha256::digest(&captured));
        if digest != facts.boot_rom.sha256 {
            return Err(format!(
                "boot ROM SHA-256 {digest} is not the ROM firmware {} starts in",
                facts.firmware_id
            ));
        }
        Ok(Self {
            rom: captured,
            facts,
            strap,
            source,
        })
    }

    /// The ROM bytes, written at [`ROM_BASE`] before the first instruction.
    pub fn rom(&self) -> &[u8] {
        &self.rom
    }

    /// Each core's reset registers: the program counter at the reset vector. Everything else is
    /// the core's reset state.
    pub fn registers(cores: usize) -> Vec<Vec<(Register, u64)>> {
        vec![vec![(Register::Arm32(arm::Register::R(15)), ROM_BASE)]; cores]
    }

    /// Map the ROM and the whole boot SRAM on every core. The processor declares them as memory
    /// regions; the application start maps only the SRAM above the imaging input buffer.
    pub fn map(selection: &mut ResolvedSelection) -> Result<(), String> {
        use fujimod_catalog::reference::{AddressMapping, MemoryKind, RegionSize};
        let soc = &mut selection.soc;
        let sram_end = SRAM_BASE + SRAM_SIZE;
        let regions: Vec<(String, u64, u64, u8)> = soc
            .memory_regions
            .iter()
            .filter_map(|region| match region.size {
                RegionSize::Bytes { bytes }
                    if region.base >= ROM_BASE && region.base + bytes <= sram_end =>
                {
                    let permissions = if region.kind == MemoryKind::Rom {
                        ROM_PERMISSIONS
                    } else {
                        SRAM_PERMISSIONS
                    } as u8;
                    Some((region.id.clone(), region.base, bytes, permissions))
                }
                _ => None,
            })
            .collect();
        // The regions must cover the ROM and the SRAM without a gap.
        let mut covered: Vec<(u64, u64)> = regions.iter().map(|r| (r.1, r.1 + r.2)).collect();
        covered.sort_unstable();
        let mut end = ROM_BASE;
        for (base, top) in &covered {
            if *base > end && !(end == ROM_BASE + ROM_SIZE as u64 && *base == SRAM_BASE) {
                return Err(format!("the processor declares no memory at {end:#x}"));
            }
            end = end.max(*top);
        }
        if end < sram_end || !covered.iter().any(|r| r.0 == ROM_BASE) {
            return Err("the processor's memory regions do not cover the boot ROM and SRAM".into());
        }
        let cores: Vec<String> = soc.processors.iter().map(|p| p.id.clone()).collect();
        for core in &cores {
            for (id, base, bytes, permissions) in &regions {
                let mapped = soc
                    .mappings
                    .iter()
                    .any(|m| &m.core == core && m.address == *base && m.physical == *base);
                if !mapped {
                    soc.mappings.push(AddressMapping {
                        id: format!("{id}-{core}"),
                        core: core.clone(),
                        address: *base,
                        physical: *base,
                        size: RegionSize::Bytes { bytes: *bytes },
                        permissions: *permissions,
                    });
                }
            }
        }
        Ok(())
    }

    /// Change an XP4 application board definition into the board the ROM starts on.
    pub fn apply(&self, definition: &mut Value) -> Result<(), String> {
        let object = definition
            .as_object_mut()
            .ok_or("XP4 board definition is not an object")?;
        // The ROM and the whole SRAM are memory. The application board declares only the SRAM
        // above the imaging input buffer's statistics banks; the banks stay plain memory that
        // frame completion writes by DMA.
        let sram_end = SRAM_BASE + SRAM_SIZE;
        let mut regions: Vec<Value> = object
            .remove("memory_regions")
            .and_then(|regions| regions.as_array().cloned())
            .unwrap_or_default()
            .into_iter()
            .filter(|region| {
                let base = region["base"].as_u64().unwrap_or(0);
                !(SRAM_BASE..sram_end).contains(&base)
            })
            .collect();
        regions.push(json!({"base": ROM_BASE, "size": ROM_SIZE, "permissions": ROM_PERMISSIONS}));
        regions
            .push(json!({"base": SRAM_BASE, "size": SRAM_SIZE, "permissions": SRAM_PERMISSIONS}));
        object.insert("memory_regions".into(), json!(regions));

        let banks = object
            .entry("register_banks")
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or("XP4 register banks are not a list")?;
        // A last-write range the board already keeps as register storage stays as it is; only
        // the uncovered parts are added (the X-T4 ranges span catalog storage windows).
        let existing: Vec<(u64, u64)> = banks
            .iter()
            .filter_map(|bank| Some((bank.get(0)?.as_u64()?, bank.get(1)?.as_u64()?)))
            .collect();
        for bank in &self.facts.last_write_banks {
            for (low, high) in uncovered((bank.base, bank.end), &existing) {
                banks.push(json!([low, high]));
            }
        }

        let (strap_base, strap_size) = self.strap;
        let blocks = object
            .entry("xpp_register_blocks")
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or("XP4 register blocks are not a list")?;
        if blocks
            .iter()
            .any(|block| block["base"].as_u64() == Some(strap_base))
        {
            return Err("the boot strap window is declared by the ROM start only".into());
        }
        for words in &self.facts.fixed_words {
            let block = blocks
                .iter_mut()
                .find(|block| block["base"].as_u64() == Some(words.base))
                .ok_or_else(|| format!("fixed words name no register block {:#x}", words.base))?;
            let fixed = block
                .as_object_mut()
                .ok_or("XP4 register block is not an object")?
                .entry("fixed")
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .ok_or("XP4 register block fixed words are not a list")?;
            for word in &words.words {
                fixed.push(json!([word.offset, word.value]));
            }
        }
        let word = match self.source {
            BootSource::SdCard => self.facts.boot_strap.sd_card_word,
            BootSource::SerialFlash => self.facts.boot_strap.serial_flash_word,
        };
        blocks.push(json!({
            "base": strap_base,
            "size": strap_size,
            "idle": [],
            "fixed": [[0, word]],
        }));

        if !self.facts.power_inputs.is_empty() {
            // Either power controller model takes its reset registers as its sixth field.
            let key = ["power_spi", "checksum_power_spi"]
                .into_iter()
                .find(|key| object.get(*key).is_some_and(|power| !power.is_null()))
                .ok_or("power inputs need the board's power controller")?;
            let inputs = object
                .get_mut(key)
                .and_then(|power| power.get_mut(5))
                .and_then(Value::as_object_mut)
                .ok_or("the power controller declares no input registers")?;
            for input in &self.facts.power_inputs {
                inputs.insert(input.register.to_string(), json!(input.value));
            }
        }
        object.insert("pmu_cycles_per_tick".into(), json!(PMU_CYCLES_PER_TICK));
        Ok(())
    }
}

/// The parts of `range` no window in `windows` covers.
fn uncovered(range: (u64, u64), windows: &[(u64, u64)]) -> Vec<(u64, u64)> {
    let mut parts = vec![range];
    for &(low, high) in windows {
        parts = parts
            .into_iter()
            .flat_map(|(a, b)| {
                if high <= a || b <= low {
                    vec![(a, b)]
                } else {
                    [(a, low.max(a)), (high.min(b), b)]
                        .into_iter()
                        .filter(|(x, y)| x < y)
                        .collect()
                }
            })
            .collect();
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolved(id: &str) -> ResolvedConfiguration {
        let mut resolved = ResolvedConfiguration::bundled(id).unwrap();
        resolved.start = fujimod_catalog_configuration::RunStart::Rom;
        resolved
    }

    fn start(id: &str, source: BootSource) -> RomStart {
        let resolved = resolved(id);
        let facts = resolved.reference.rom_start.clone().unwrap();
        let block = resolved
            .reference
            .soc
            .blocks
            .iter()
            .find(|block| block.id == facts.boot_strap.block_id)
            .unwrap();
        RomStart {
            rom: vec![0; ROM_SIZE],
            facts,
            strap: (block.base, block.size),
            source,
        }
    }

    fn board(id: &str) -> Value {
        let resolved = resolved(id);
        let cores = resolved.reference.soc.processors.len();
        fujimod_emulator_xp4_board::catalog::definition(&resolved, RomStart::registers(cores), &[])
            .unwrap()
    }

    #[test]
    fn every_core_maps_the_rom_and_the_whole_sram() {
        let mut selection = resolved("xt3-511").reference;
        RomStart::map(&mut selection).unwrap();
        for processor in &selection.soc.processors {
            let mapped = |address: u64, permissions: u8| {
                selection.soc.mappings.iter().any(|m| {
                    m.core == processor.id && m.address == address && m.permissions == permissions
                })
            };
            assert!(mapped(ROM_BASE, 5) && mapped(SRAM_BASE, 7) && mapped(0xfff1_e000, 7));
        }
    }

    #[test]
    fn a_last_write_range_skips_the_storage_already_declared() {
        assert_eq!(
            uncovered(
                (0x100, 0x400),
                &[(0x80, 0x180), (0x200, 0x280), (0x380, 0x500)]
            ),
            [(0x180, 0x200), (0x280, 0x380)]
        );
        for id in ["xt3-511", "xt4-212"] {
            let mut definition = board(id);
            start(id, BootSource::SdCard)
                .apply(&mut definition)
                .unwrap();
            let mut banks: Vec<(u64, u64)> =
                serde_json::from_value(definition["register_banks"].clone()).unwrap();
            banks.sort_unstable();
            assert!(banks.windows(2).all(|pair| pair[0].1 <= pair[1].0), "{id}");
        }
    }

    #[test]
    fn a_wrong_rom_is_refused() {
        let facts = resolved("xt3-511").reference.rom_start.unwrap();
        let error = RomStart::new(vec![0; ROM_SIZE], facts.clone(), (0, 0), BootSource::SdCard)
            .err()
            .unwrap();
        assert!(error.contains("is not the ROM"), "{error}");
        let error = RomStart::new(vec![0; 16], facts, (0, 0), BootSource::SdCard)
            .err()
            .unwrap();
        assert!(error.contains("32768"), "{error}");
    }

    #[test]
    fn the_x_t3_and_x_t4_starts_declare_their_rom_start_inputs() {
        for id in ["xt3-511", "xt4-212"] {
            let mut definition = board(id);
            start(id, BootSource::SdCard)
                .apply(&mut definition)
                .unwrap();
            let regions = definition["memory_regions"].as_array().unwrap();
            let bases: Vec<u64> = regions
                .iter()
                .map(|r| r["base"].as_u64().unwrap())
                .collect();
            assert_eq!(bases, [ROM_BASE, SRAM_BASE], "{id}");
            let strap = definition["xpp_register_blocks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|block| block["base"] == 0xfff4_a000u64)
                .unwrap();
            assert_eq!(strap["fixed"], json!([[0, 0]]), "{id}");
            let facts = resolved(id).reference.rom_start.unwrap();
            for words in &facts.fixed_words {
                let block = definition["xpp_register_blocks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|block| block["base"] == words.base)
                    .unwrap();
                for word in &words.words {
                    assert!(
                        block["fixed"]
                            .as_array()
                            .unwrap()
                            .contains(&json!([word.offset, word.value])),
                        "{id}"
                    );
                }
            }
            assert!(
                definition["register_banks"]
                    .as_array()
                    .unwrap()
                    .contains(&json!([0xfb00_0000u64, 0xfb00_1000u64])),
                "{id}"
            );
            assert_eq!(definition["pmu_cycles_per_tick"], PMU_CYCLES_PER_TICK);
            // The definition still parses as an XP4 board.
            serde_json::from_value::<fujimod_emulator_xp4_board::Definition>(definition).unwrap();
        }
    }

    #[test]
    fn a_flash_boot_presents_the_serial_flash_strap_word() {
        let mut definition = board("xt3-511");
        start("xt3-511", BootSource::SerialFlash)
            .apply(&mut definition)
            .unwrap();
        let strap = definition["xpp_register_blocks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|block| block["base"] == 0xfff4_a000u64)
            .unwrap()
            .clone();
        assert_eq!(strap["fixed"], json!([[0, 0x18]]));
    }

    #[test]
    fn the_x_t4_power_inputs_reach_the_power_controller() {
        let mut definition = board("xt4-212");
        start("xt4-212", BootSource::SdCard)
            .apply(&mut definition)
            .unwrap();
        let power = if definition["power_spi"].is_null() {
            &definition["checksum_power_spi"]
        } else {
            &definition["power_spi"]
        };
        assert_eq!(power[5]["16"], 16);
        assert_eq!(power[5]["0"], 0xb007);
    }
}
