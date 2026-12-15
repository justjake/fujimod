//! AI wrapper control signals for the virtual cores.
//! [Linux BCMA registers](https://github.com/torvalds/linux/blob/v6.18/include/linux/bcma/bcma_regs.h#L29-L43)
//! and [brcmfmac core-specific signals](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/chip.c#L77-L82).

use super::{CORES, PAGE, WRAPPERS};
use serde::{Deserialize, Serialize};

const IOCTL: u32 = 0x408;
const RESET_CTL: u32 = 0x800;
const RESET_ST: u32 = 0x804;
const CLK: u32 = 1;
const FGC: u32 = 2;
const PHY_CLOCK: u32 = 4;
const PHY_RESET: u32 = 8;
const CPU_HALT: u32 = 0x20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wrapper {
    control: u32,
    reset: bool,
}

impl Default for Wrapper {
    fn default() -> Self {
        // Virtual powered profile. No physical power-on state is inferred.
        Self {
            control: CLK,
            reset: false,
        }
    }
}

fn control_mask(index: usize) -> u32 {
    CLK | FGC
        | match CORES[index].0 {
            0x812 => PHY_CLOCK | PHY_RESET,
            0x83e => CPU_HALT,
            _ => 0,
        }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::backplane) struct Wrappers([Wrapper; CORES.len()]);

impl Wrappers {
    pub(in crate::backplane) fn validate(&self, enabled: bool) -> Result<(), String> {
        for (index, state) in self.0.iter().enumerate() {
            if state.control & !control_mask(index) != 0
                || (!enabled && *state != Wrapper::default())
            {
                return Err("invalid AI wrapper checkpoint".into());
            }
        }
        Ok(())
    }

    fn decode(absolute: u32) -> Option<(usize, u32)> {
        let offset = absolute.checked_sub(WRAPPERS)?;
        let index = (offset / PAGE) as usize;
        (index < CORES.len()).then_some((index, offset % PAGE))
    }

    pub(super) fn in_reset(&self, index: usize) -> bool {
        self.0[index].reset
    }

    pub(super) fn running(&self, index: usize) -> bool {
        self.core_up(index) && self.0[index].control & CPU_HALT == 0
    }

    pub(super) fn core_up(&self, index: usize) -> bool {
        let core = self.0[index];
        !core.reset && core.control & (CLK | FGC) == CLK
    }

    pub(super) fn read(&self, absolute: u32) -> Option<u32> {
        let (index, offset) = Self::decode(absolute)?;
        let state = self.0[index];
        match offset {
            IOCTL => Some(state.control),
            RESET_CTL => Some(u32::from(state.reset)),
            // All wrapper transfers complete synchronously. No operation
            // remains outstanding, even while the reset line stays asserted.
            RESET_ST => Some(0),
            _ => None,
        }
    }

    pub(in crate::backplane) fn write(
        &mut self,
        absolute: u32,
        value: u32,
    ) -> Result<bool, String> {
        let Some((index, offset)) = Self::decode(absolute) else {
            return Ok(false);
        };
        match offset {
            IOCTL if value & !control_mask(index) == 0 => self.0[index].control = value,
            RESET_CTL if value <= 1 => self.0[index].reset = value != 0,
            _ => {
                return Err(format!(
                    "unsupported AI wrapper write {absolute:#x} = {value:#x}"
                ));
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backplane::Backplane;

    #[test]
    fn restore_rejects_invalid_signals_and_state_without_a_wrapper_map() {
        let plain = Backplane::new(0, 16).unwrap();
        let mapped = plain.clone().with_4345_rev6_discovery(0x18108000).unwrap();
        for mut target in [plain, mapped] {
            let mut invalid = target.clone();
            invalid.wrappers.0[1].control = if target.erom_base.is_some() {
                CPU_HALT
            } else {
                PHY_CLOCK
            };
            let before = target.clone();
            assert!(
                target
                    .restore_checkpoint(&invalid.checkpoint().unwrap())
                    .is_err()
            );
            assert_eq!(target, before);
        }
    }
}
