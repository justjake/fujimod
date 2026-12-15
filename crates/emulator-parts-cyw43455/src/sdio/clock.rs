//! Optional guest-time model for the crystal (ALP) and PLL (HT).
//! [Linux brcmfmac](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/sdio.c#L175-L196)
//! defines the requests and expects both status bits for HT. The driver
//! [requests and releases HT](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/sdio.c#L795-L897)
//! and [switches from requesting to forcing ALP](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/sdio.c#L3845-L3886).
//! The two startup delays and immediate release are virtual profile choices.
//! Only software requests are modeled. There is no autonomous hardware demand.

use super::{ALP_AVAILABLE, HT_AVAILABLE};
use serde::{Deserialize, Serialize};

const ALP: u8 = 0x01 | 0x08; // FORCE_ALP or ALP_AVAIL_REQ
const HT: u8 = 0x02 | 0x10; // FORCE_HT or HT_AVAIL_REQ

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Clock {
    alp_ms: u64,
    ht_ms: u64,
    now_ms: u64,
    alp_at: Option<u64>,
    ht_at: Option<u64>,
}

impl Clock {
    pub fn new(alp_ms: u64, ht_ms: u64) -> Result<Self, String> {
        if alp_ms == 0 || ht_ms == 0 || alp_ms.checked_add(ht_ms).is_none() {
            return Err("invalid SDIO clock startup delays".into());
        }
        Ok(Self {
            alp_ms,
            ht_ms,
            now_ms: 0,
            alp_at: None,
            ht_at: None,
        })
    }

    pub fn validate(&self, saved: Self, control: u8) -> Result<(), String> {
        if (self.alp_ms, self.ht_ms) != (saved.alp_ms, saved.ht_ms)
            || saved.alp_at.is_some() != (control & (ALP | HT) != 0)
            || saved.ht_at.is_some() != (control & HT != 0)
            || saved
                .alp_at
                .is_some_and(|at| at < self.alp_ms || at - self.alp_ms > saved.now_ms)
        {
            return Err("inconsistent SDIO clock profile or ALP deadline".into());
        }
        if let (Some(alp), Some(ht)) = (saved.alp_at, saved.ht_at)
            && (ht < self.ht_ms || !(alp..=alp.max(saved.now_ms)).contains(&(ht - self.ht_ms)))
        {
            return Err("inconsistent SDIO HT deadline".into());
        }
        Ok(())
    }

    pub fn advance(&mut self, now_ms: u64) -> Result<(), String> {
        if now_ms < self.now_ms {
            return Err("SDIO clock time moved backwards".into());
        }
        self.now_ms = now_ms;
        Ok(())
    }

    pub fn now_ms(self) -> u64 {
        self.now_ms
    }

    pub fn request(&mut self, control: u8) -> Result<(), String> {
        // Keep existing startup deadlines on repeated or upgraded requests.
        // Anchor PLL startup to ALP readiness even if the host polls late.
        if control & (ALP | HT) == 0 {
            self.alp_at = None;
            self.ht_at = None;
            return Ok(());
        }
        let alp = self
            .alp_at
            .or_else(|| self.now_ms.checked_add(self.alp_ms))
            .ok_or("SDIO ALP deadline overflow")?;
        let ht = if control & HT != 0 {
            Some(
                self.ht_at
                    .or_else(|| alp.max(self.now_ms).checked_add(self.ht_ms))
                    .ok_or("SDIO HT deadline overflow")?,
            )
        } else {
            None
        };
        self.alp_at = Some(alp);
        self.ht_at = ht;
        Ok(())
    }

    pub fn available(self) -> u8 {
        if self.ht_at.is_some_and(|at| at <= self.now_ms) {
            ALP_AVAILABLE | HT_AVAILABLE
        } else if self.alp_at.is_some_and(|at| at <= self.now_ms) {
            ALP_AVAILABLE
        } else {
            0
        }
    }

    pub fn next_poll_ms(self) -> Option<u64> {
        [self.alp_at, self.ht_at]
            .into_iter()
            .flatten()
            .find(|&at| at > self.now_ms)
    }
}
