//! EXR II SD host, SDIO, NAND and SATA controllers.
pub mod card_bridge;
pub mod construct;
pub mod nand;
pub mod sata_host;

/// EXR II placement of the shared SDHCI Wi-Fi transport.
pub mod sdio {
    pub use fujimod_emulator_parts_wifi::sdhci::{Options, SdioHost, Wiring};

    pub const BASE: u64 = 0xfff51000;
}
