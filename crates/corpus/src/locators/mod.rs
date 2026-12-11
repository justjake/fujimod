//! Located storage and readable processor-state facts from mapped firmware.
//! Names nominate candidates; decoded instructions and mapped tables verify them.
mod exr2;
mod exr2_execution;
pub use exr2_execution::exr2_execution;
mod flash;
mod update;
pub use update::{flash_update, flash_update_mapped_e1};
mod reset;
pub use exr2::{exr2_control, exr2_flash};
pub use flash::{FlashTechnology, InstalledFlash, flash, image_offsets};
pub use reset::{ResetAudit, ResetCall, ResetVector, boot_rom_audit};
use serde::{Deserialize, Serialize};

/// A CPU-visible region safe for sequential state capture.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateRegion {
    pub name: String,
    pub address: u64,
    pub size: u64,
    /// Read twice and require equal bytes. A region that changes between reads
    /// of one boot, such as the XP5 boot ROM window, must not be constant.
    pub constant: bool,
}

/// Confirmed processor-family boot ROM extent. An absent extent is not inferred
/// from retained pointers: those may address ROM that cannot be read after boot.
pub fn boot_rom(processor: &str) -> Result<StateRegion, String> {
    match processor {
        "exr2" => Ok(StateRegion {
            name: "boot-rom".into(),
            address: 0x8000_0000,
            size: 0x4000,
            constant: true,
        }),
        "xp5" => Ok(StateRegion {
            name: "boot-rom".into(),
            address: 0xFFC0_0000,
            size: 0x4_0000,
            constant: false,
        }),
        // XPP sequential reads stop at 0xFFF08000: the sparse window past
        // 0xA000 changes between reads of one boot. The first 0x8000 bytes
        // repeat identically, so the extent is constant (issue #355).
        "xpp" => Ok(StateRegion {
            name: "boot-rom".into(),
            address: 0xFFF0_0000,
            size: 0x8000,
            constant: true,
        }),
        _ => Err(format!(
            "{processor}: no established safely readable boot ROM extent"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boot_rom_is_family_scoped_and_does_not_promote_rom_pointers() {
        let rom = boot_rom("exr2").unwrap();
        assert_eq!(
            (rom.address, rom.size, rom.constant),
            (0x80000000, 16384, true)
        );
        let rom = boot_rom("xp5").unwrap();
        assert_eq!(
            (rom.address, rom.size, rom.constant),
            (0xFFC00000, 262144, false)
        );
        let rom = boot_rom("xpp").unwrap();
        assert_eq!(
            (rom.address, rom.size, rom.constant),
            (0xFFF00000, 32768, true)
        );
        for generation in ["exr", "exrpro", "xp4", "unknown"] {
            assert!(boot_rom(generation).is_err());
        }
    }
}
