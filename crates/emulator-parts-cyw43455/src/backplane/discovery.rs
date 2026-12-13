//! Read-only ChipCommon identification and virtual AI enumeration ROM.
//! See README.md for the measured topology and virtual descriptor choices.
//! [ChipCommon layout](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/include/chipcommon.h#L14-L107)
//! and [descriptor fields](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/chip.c#L25-L71).

pub(super) mod wrapper;

use super::Backplane;
use crate::startup;

const PAGE: u32 = 0x1000;
const CHIPCOMMON: u32 = 0x1800_0000;
// BCM4345 ChipStatus straps for this SDIO-only profile, with no external
// SPROM or serial flash declared. Other interfaces are mutually exclusive.
// https://android.googlesource.com/kernel/common/+/bcmdhd-3.10/drivers/net/wireless/bcmdhd/include/sbchipc.h#2904
const CST4345_SDIOD: u32 = 1 << 0;
// Advertise only the integrated PMU, without an always-on bus or
// optional peripherals. The PMU ID is from the BCM4345/6 trace in README.
const CC_CAP_PMU: u32 = 1 << 28;
const PMU_CAPABILITIES: u32 = 0x39d0_5f1b;
// PMU rev 27 exposes the ChipControl count in bits 31:27.
// https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/sbchipc.h#1535
const CHIP_CONTROL_COUNT: u32 = PMU_CAPABILITIES >> 27;
const CHIP_CONTROL_ADDRESS: u32 = CHIPCOMMON + 0x650;
const WRAPPERS: u32 = 0x1810_0000;
const CORES: [(u32, u32); 5] = [
    (0x800, 51),
    (0x812, 54),
    (0x83e, 9),
    (0x83c, 14),
    (0x829, 21),
];
const SPAN: u32 = CORES.len() as u32 * PAGE;

// SDIOD rev 21 CoreControl. CIS and function 2 are always ready in
// this profile, matching Sdio::common. Only the reset route is mutable.
// https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/sbsdpcmdev.h#168
const SDIOD_INDEX: usize = 4;
const CORE_CONTROL: u32 = CHIPCOMMON + SDIOD_INDEX as u32 * PAGE;
// https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/sdio.c#L207-L230
const INT_STATUS: u32 = CORE_CONTROL + 0x20;
const HOST_INT_MASK: u32 = CORE_CONTROL + 0x24;
const TO_SB_MAILBOX: u32 = CORE_CONTROL + 0x40;
const TO_HOST_MAILBOX_DATA: u32 = CORE_CONTROL + 0x4c;
const MAILBOX_INDICATION: u32 = 1 << 7;
const ACK: u32 = 2;
const TO_SB_MAILBOX_DATA: u32 = CORE_CONTROL + 0x48;
const FRAME_INDICATION: u32 = 1 << 6;
const CHIP_ACTIVE: u32 = 1 << 29;
const HOST_INTERRUPTS: u32 = CHIP_ACTIVE | 0xf0;

#[derive(Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HostRegisters {
    status: u32,
    mask: u32,
    mailbox_data: u32,
    #[serde(default)]
    to_host: u32,
    #[serde(default)]
    running: bool,
}

const CIS_READY: u32 = 1;
const BP_RESET_ENABLE: u32 = 2;
const F2_READY: u32 = 4;
const READY: u32 = CIS_READY | F2_READY;

// CR4 bank registers and unit encoding:
// https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/chip.c#L191-L202
// Virtual arrangement for the 800 KiB device. Only the total and the
// backplane base are supported by the public driver trace.
const CR4_INDEX: usize = 2;
const CR4: u32 = CHIPCOMMON + CR4_INDEX as u32 * PAGE;
const CAP: u32 = CR4 + 4;
const BANKIDX: u32 = CR4 + 0x40;
const BANKINFO: u32 = CR4 + 0x44;
const A_BANKS: u32 = 4;
const BANK_UNITS: [u32; 7] = [16, 16, 16, 16, 16, 16, 4];

impl Backplane {
    pub(crate) fn registers(&self) -> Vec<(&'static str, u32)> {
        let mut regs = vec![("window", self.window)];
        if self.erom_base.is_some() {
            regs.extend([
                ("cr4_released", u32::from(self.wrappers.running(CR4_INDEX))),
                (
                    "reset_vector_written",
                    u32::from(self.reset_vector.is_some()),
                ),
                ("sdiod_status", self.sdiod.status),
                ("sdiod_host_mask", self.sdiod.mask),
                ("fullmac_running", u32::from(self.sdiod.running)),
            ]);
        }
        regs
    }

    fn tcm_present(&self) -> bool {
        self.erom_base.is_some() && self.base == 0x198000 && self.ram.len() == 0xc8000
    }

    pub(crate) fn enable_fullmac(&mut self, address: u32) -> Result<(), String> {
        if !self.tcm_present()
            || !address.is_multiple_of(4096)
            || address <= self.base
            || address > self.base + self.ram.len() as u32 - 4100
        {
            return Err("invalid FullMAC shared page".into());
        }
        self.shared_base = Some(address);
        Ok(())
    }

    fn ready_bits(&self) -> u32 {
        if self.f2_ready() { READY } else { CIS_READY }
    }

    pub(crate) fn f2_ready(&self) -> bool {
        self.shared_base.is_none() || self.sdiod.running
    }

    // The virtual firmware owns one declared page. A reset-vector write
    // followed by release of the halted CR4 starts its SDPCM interface.
    // No instruction from the downloaded image is inspected or executed.
    fn release_cr4(&mut self, page: u32) -> Result<(), String> {
        if !self.image_started {
            return Err("CR4 release before a FullMAC download at the TCM base".into());
        }
        startup::publish(self.base, &mut self.ram, page..page + 4096, Some(1024))?;
        self.sdiod.running = true;
        self.sdiod.to_host = startup::FW_READY;
        self.sdiod.status |= MAILBOX_INDICATION;
        Ok(())
    }

    pub(super) fn valid_bank(&self) -> bool {
        self.cr4_bank == 0
            || (self.tcm_present()
                && !self.wrappers.in_reset(CR4_INDEX)
                && usize::from(self.cr4_bank) < BANK_UNITS.len())
    }

    pub(super) fn valid_discovery_state(&self) -> bool {
        (self.reset_vector.is_none() || self.tcm_present())
            && u32::from(self.chip_control) < CHIP_CONTROL_COUNT
            && (self.chip_control == 0 || (self.erom_base.is_some() && !self.wrappers.in_reset(0)))
            && (!self.image_started || self.shared_base.is_some())
            && (!self.sdiod.running
                || (self.image_started
                    && self.reset_vector.is_some()
                    && !self.wrappers.in_reset(CR4_INDEX)))
            && (self.sdiod.to_host == 0
                || (self.sdiod.running && self.sdiod.to_host == startup::FW_READY))
            && self.sdiod.status & !(FRAME_INDICATION | MAILBOX_INDICATION | CHIP_ACTIVE) == 0
            && (self.sdiod.status & MAILBOX_INDICATION == 0 || self.sdiod.to_host != 0)
            && self.sdiod.mask & !HOST_INTERRUPTS == 0
            && ((!self.reset_on_res && self.sdiod == HostRegisters::default())
                || (self.erom_base.is_some() && !self.wrappers.in_reset(SDIOD_INDEX)))
    }

    pub(crate) fn frame_arrived(&mut self) {
        if self.erom_base.is_some() && self.wrappers.core_up(SDIOD_INDEX) {
            self.sdiod.status |= FRAME_INDICATION;
        }
    }

    pub(crate) fn chip_active(&mut self) {
        if self.erom_base.is_some() && self.wrappers.core_up(SDIOD_INDEX) {
            self.sdiod.status |= CHIP_ACTIVE;
        }
    }

    /// Without a modeled SDIOD core the FIFO drives the interrupt directly.
    pub(crate) fn host_interrupt(&self, active_only: bool) -> Option<bool> {
        self.erom_base?;
        let filter = if active_only {
            CHIP_ACTIVE
        } else {
            HOST_INTERRUPTS
        };
        Some(
            self.wrappers.core_up(SDIOD_INDEX) && self.sdiod.status & self.sdiod.mask & filter != 0,
        )
    }

    /// CCCR RES can also reset the cores. Keep TCM bytes and the SDIO
    /// window intact across this warm reset of the virtual backplane.
    pub(crate) fn sdio_reset(&mut self) {
        if self.reset_on_res {
            self.wrappers = Default::default();
            self.chip_control = 0;
            self.cr4_bank = 0;
            self.reset_on_res = false;
            self.sdiod = Default::default();
            if self.shared_base.is_some() {
                self.reset_vector = None;
                self.image_started = false;
            }
        }
    }

    pub(super) fn write_discovery(&mut self, address: u32, value: u32) -> Result<bool, String> {
        // CR4 download writes and verifies the reset instruction at zero.
        // This is one word, separate from the TCM image at its declared base.
        if address == 0 && self.tcm_present() {
            self.reset_vector = Some(value);
            return Ok(true);
        }
        if self.wrappers.core_up(SDIOD_INDEX) {
            match address {
                TO_SB_MAILBOX if value == ACK && self.sdiod.running => {
                    self.sdiod.to_host = 0;
                    self.sdiod.status &= !MAILBOX_INDICATION;
                    return Ok(true);
                }
                INT_STATUS => {
                    self.sdiod.status &= !value;
                    return Ok(true);
                }
                HOST_INT_MASK if value & !HOST_INTERRUPTS == 0 => {
                    self.sdiod.mask = value;
                    return Ok(true);
                }
                TO_SB_MAILBOX_DATA => {
                    self.sdiod.mailbox_data = value;
                    return Ok(true);
                }
                _ => {}
            }
        }
        if address == CHIP_CONTROL_ADDRESS {
            if !self.wrappers.core_up(0) || value >= CHIP_CONTROL_COUNT {
                return Err(format!("unavailable ChipControl index {value:#x}"));
            }
            self.chip_control = value as u8;
            return Ok(true);
        }
        if address == CORE_CONTROL {
            if !self.wrappers.core_up(SDIOD_INDEX) || value & !BP_RESET_ENABLE != self.ready_bits()
            {
                return Err(format!("unsupported SDIOD CoreControl write {value:#x}"));
            }
            self.reset_on_res = value & BP_RESET_ENABLE != 0;
            return Ok(true);
        }
        if address == BANKIDX && self.tcm_present() {
            if !self.wrappers.core_up(CR4_INDEX) || value >= BANK_UNITS.len() as u32 {
                return Err("unavailable CR4 RAM bank".into());
            }
            self.cr4_bank = value as u8;
            return Ok(true);
        }
        let mut next = self.wrappers.clone();
        if !next.write(address, value)? {
            return Ok(false);
        }
        if let Some(page) = self.shared_base
            && self.reset_vector.is_some()
            && !self.sdiod.running
            && !self.wrappers.running(CR4_INDEX)
            && next.running(CR4_INDEX)
        {
            self.release_cr4(page)?;
        }
        self.wrappers = next;
        if self.wrappers.in_reset(0) {
            self.chip_control = 0;
        }
        if self.wrappers.in_reset(SDIOD_INDEX) {
            self.reset_on_res = false;
            self.sdiod = Default::default();
            if self.shared_base.is_some() {
                self.reset_vector = None;
                self.image_started = false;
            }
        }
        if self.wrappers.in_reset(CR4_INDEX) {
            self.cr4_bank = 0;
            if self.sdiod.running {
                self.sdiod.running = false;
                self.sdiod.to_host = 0;
                self.sdiod.status = 0;
                self.reset_vector = None;
                self.image_started = false;
            }
        }
        Ok(true)
    }
}

impl Backplane {
    /// Add the BCM4345 revision 6 discovery profile. The caller chooses the
    /// virtual enumeration page. The core and wrapper pages are reserved,
    /// including unimplemented registers. All other accesses remain strict.
    pub fn with_4345_rev6_discovery(mut self, erom_base: u32) -> Result<Self, String> {
        if self.erom_base.is_some() || erom_base == 0 || !erom_base.is_multiple_of(PAGE) {
            return Err("invalid or duplicate enumeration page".into());
        }
        let ram_end = u64::from(self.base) + self.ram.len() as u64;
        for (start, size) in [(CHIPCOMMON, SPAN), (WRAPPERS, SPAN), (erom_base, PAGE)] {
            let end = u64::from(start) + u64::from(size);
            if u64::from(self.base) < end && u64::from(start) < ram_end {
                return Err("discovery region overlaps backplane RAM".into());
            }
        }
        if (CHIPCOMMON..CHIPCOMMON + SPAN).contains(&erom_base)
            || (WRAPPERS..WRAPPERS + SPAN).contains(&erom_base)
        {
            return Err("enumeration page overlaps a core or wrapper".into());
        }
        self.erom_base = Some(erom_base);
        Ok(self)
    }

    pub(super) fn word_address(&self, address: u32) -> Option<u32> {
        self.erom_base?;
        // brcmf_sdiod_readl sets the 2/4-byte flag for each word.
        if !(0x8000..=0xffff).contains(&address) || address & 3 != 0 {
            return None;
        }
        Some(self.window | (address & 0x7fff))
    }

    pub(super) fn discovery_word(&self, absolute: u32) -> Option<u32> {
        let erom = self.erom_base?;
        if (WRAPPERS..WRAPPERS + SPAN).contains(&absolute) {
            return self.wrappers.read(absolute);
        }
        // Only expose ChipCommon registers when the driver can use the core.
        // The enumeration ROM and wrapper controls are independent.
        if (CHIPCOMMON..CHIPCOMMON + PAGE).contains(&absolute) {
            if !self.wrappers.core_up(0) {
                return None;
            }
            return match absolute - CHIPCOMMON {
                0 => Some(0x1526_4345),
                0x04 => Some(CC_CAP_PMU),
                0x2c => Some(CST4345_SDIOD),
                0xac => Some(0), // no extended capabilities
                0xfc => Some(erom),
                0x604 => Some(PMU_CAPABILITIES),
                0x650 => Some(u32::from(self.chip_control)),
                // This profile has no save/restore engine. DHD tests
                // ChipControl3 bit 2. Other indirect words stay strict.
                // https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_sdio.c#966
                0x654 if self.chip_control == 3 => Some(0),
                _ => None,
            };
        }
        if absolute == 0 && self.tcm_present() {
            return self.reset_vector;
        }
        if self.wrappers.core_up(SDIOD_INDEX) {
            match absolute {
                INT_STATUS => return Some(self.sdiod.status),
                HOST_INT_MASK => return Some(self.sdiod.mask),
                TO_SB_MAILBOX_DATA => return Some(self.sdiod.mailbox_data),
                TO_HOST_MAILBOX_DATA if self.shared_base.is_some() => {
                    return Some(self.sdiod.to_host);
                }
                _ => {}
            }
        }
        if absolute == CORE_CONTROL && self.wrappers.core_up(SDIOD_INDEX) {
            return Some(
                self.ready_bits()
                    | if self.reset_on_res {
                        BP_RESET_ENABLE
                    } else {
                        0
                    },
            );
        }
        if self.tcm_present() && self.wrappers.core_up(CR4_INDEX) {
            match absolute {
                CAP => return Some(A_BANKS | ((BANK_UNITS.len() as u32 - A_BANKS) << 4)),
                BANKINFO => return Some(BANK_UNITS[usize::from(self.cr4_bank)] - 1),
                _ => {}
            }
        }
        let offset = absolute.checked_sub(erom)?;
        if offset == CORES.len() as u32 * 16 {
            return Some(0x0f); // end of table
        }
        let index = offset / 16;
        let &(part, revision) = CORES.get(index as usize)?;
        // One 4 KiB slave port and one 4 KiB slave wrapper per component.
        // Manufacturer 0x4bf (Broadcom), generic class 0xe.
        Some(match offset % 16 {
            0 => (0x4bf << 20) | (part << 8) | (0xe << 4) | 1,
            4 => (revision << 24) | (1 << 19) | (1 << 9) | 1,
            8 => (CHIPCOMMON + index * PAGE) | 5,
            _ => (WRAPPERS + index * PAGE) | 0x80 | 5,
        })
    }
}
