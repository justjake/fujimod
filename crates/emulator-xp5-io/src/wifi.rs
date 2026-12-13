//! Build the XP5 SDH30 host with its soldered CYW43455 endpoint.
use fujimod_emulator_ip::sdhci::sdh30::{Config, Sdh30};
use fujimod_emulator_parts_cyw43455::{
    backplane::Backplane,
    sdio::{CommandPort, Sdio, cis::FullSpeed},
};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FullMac {
    mac: [u8; 6],
    shared_base: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    fullmac: Option<FullMac>,
    host: Config,
    cis: FullSpeed,
    cis_fill: u8,
    rca: u16,
    ram_base: u32,
    ram_bytes: usize,
    fifo_address: u32,
    bcm4345_rev6_erom_base: Option<u32>,
    alp_start_ms: u64,
    ht_start_ms: u64,
}
/// Type for board device inputs. Use `endpoint_input` to exchange radio
/// frames with the chip while keeping SDH30 timing and IRQ delivery active.
pub type WifiHost = Sdh30<CommandPort>;

impl Options {
    pub fn build(self, base: u64) -> Result<WifiHost, String> {
        let mut ram = Backplane::new(self.ram_base, self.ram_bytes)?;
        if let Some(page) = self.bcm4345_rev6_erom_base {
            ram = ram.with_4345_rev6_discovery(page)?;
        }
        let cis = self.cis.read_only()?;
        let device = match self.fullmac {
            Some(profile) => Sdio::virtual_fullmac(
                ram,
                self.fifo_address,
                cis,
                profile.mac,
                profile.shared_base,
            )?,
            None => Sdio::unassociated(ram, self.fifo_address, cis)?,
        }
        .with_cis_fill(self.cis_fill);
        Sdh30::new(
            base,
            self.host,
            CommandPort::new(device, self.cis.voltage, self.rca)?
                .with_clock_latency(self.alp_start_ms, self.ht_start_ms)?,
        )
    }
}
