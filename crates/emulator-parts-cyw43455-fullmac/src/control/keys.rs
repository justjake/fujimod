//! Interface-zero AP temporal keys. Checkpoints contain sensitive simulated
//! key material. No Debug, diagnostic, or GET interface exposes it.
//!
//! [brcmf_wsec_key_le](https://github.com/torvalds/linux/blob/v6.12/drivers/net/wireless/broadcom/brcm80211/brcmfmac/fwil_types.h)
//! and [conversion](https://github.com/torvalds/linux/blob/v6.12/drivers/net/wireless/broadcom/brcm80211/brcmfmac/cfg80211.c#L533-L562)
//! write named fields only. Ignore ABI padding and unused key bytes.
//! [Linux key operations](https://github.com/torvalds/linux/blob/v6.12/drivers/net/wireless/broadcom/brcm80211/brcmfmac/cfg80211.c#L2744-L2877)
//! and [DHD peer](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfg80211.c#7035)
//! and [default keys](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfg80211.c#7273)
//! distinguish the station address from a primary transmit key.
//! This model reserves index zero for the associated peer and keeps a
//! single transmit GTK. It does not negotiate keys or implement rekey overlap.

use super::word;
use serde::{Deserialize, Serialize};

const PRIMARY: u32 = 2;
const AES_CCM: u32 = 4;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Key {
    pub(crate) material: [u8; 16],
    pub(crate) id: u8,
    pub(crate) tx_pn: u64,
    pub(crate) rx_pn: u64,
    address: [u8; 6],
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Keys {
    #[serde(skip)]
    pub(super) changed: bool,
    pub(super) pairwise: Option<Key>,
    pub(super) group: Option<Key>,
}

impl Keys {
    pub(super) fn forget_peer(&mut self) {
        self.changed |= self.pairwise.take().is_some();
    }

    pub(super) fn forget_group(&mut self) {
        self.changed |= self.group.take().is_some();
    }

    pub(super) fn validate(
        &self,
        protected_bss: bool,
        peer: Option<[u8; 6]>,
    ) -> Result<(), String> {
        for key in self.pairwise.iter().chain(&self.group) {
            if !protected_bss || key.tx_pn >> 48 != 0 || key.rx_pn >> 48 != 0 {
                return Err("invalid AP key lifetime or packet number".into());
            }
        }
        if self
            .pairwise
            .as_ref()
            .is_some_and(|key| key.id != 0 || peer != Some(key.address))
            || self
                .group
                .as_ref()
                .is_some_and(|key| !(1..=3).contains(&key.id) || key.address != [0; 6])
            || matches!((&self.group, &self.pairwise), (Some(g),Some(p)) if g.material == p.material)
        {
            return Err("invalid AP key binding".into());
        }
        Ok(())
    }

    pub(super) fn set(&mut self, input: &[u8], peer: Option<[u8; 6]>) -> Result<(), String> {
        if input.len() != 164 || word(input, 0) > 3 {
            return Err("invalid wsec_key extent or index".into());
        }
        let id = input[0];
        let flags = word(input, 116);
        let address: [u8; 6] = input[156..162].try_into().unwrap();
        let (slot, other) = if id == 0 {
            (&mut self.pairwise, &self.group)
        } else {
            (&mut self.group, &self.pairwise)
        };
        let initialized = word(input, 132);
        let rx_pn = (u64::from(word(input, 140)) << 16)
            | u64::from(u16::from_le_bytes([input[144], input[145]]));
        if initialized > 1 || (initialized == 0 && rx_pn != 0) {
            return Err("invalid wsec_key receive sequence".into());
        }
        let algo = word(input, 112);
        let len = word(input, 4);
        if len == 0 && algo == 0 && initialized == 0 {
            // Linux deletes by index. DHD can also specify a peer address.
            if (flags == PRIMARY && address == [0; 6])
                || (id == 0 && flags == 0 && Some(address) == peer)
            {
                if slot.as_ref().is_some_and(|key| key.id == id) {
                    self.changed = true;
                    *slot = None;
                }
                return Ok(());
            }
            return Err("invalid wsec_key deletion".into());
        }
        if len != 16
            || algo != AES_CCM
            || !(if id == 0 {
                flags == 0 && Some(address) == peer
            } else {
                flags == PRIMARY && address == [0; 6]
            })
        {
            return Err("unsupported wsec_key parameters".into());
        }
        let material: [u8; 16] = input[8..24].try_into().unwrap();
        if other.as_ref().is_some_and(|key| key.material == material) {
            return Err("shared AP key material across roles".into());
        }
        if let Some(key) = slot
            && key.material == material
        {
            // The CCMP nonce does not include the key index.
            self.changed |= key.id != id;
            key.id = id;
            key.rx_pn = key.rx_pn.max(rx_pn);
            return Ok(());
        }
        self.changed = true;
        *slot = Some(Key {
            material,
            id,
            tx_pn: 0,
            rx_pn,
            address,
        });
        Ok(())
    }
}
