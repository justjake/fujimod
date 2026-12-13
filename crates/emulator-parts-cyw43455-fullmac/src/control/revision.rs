//! Virtual BCM4345 rev 6 hardware identification for WLC_GET_REVINFO.
//!
//! The [DHD command number](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/wlioctl_defs.h#673)
//! selects [wlc_rev_info_t](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/wlioctl.h#1968).
//! [DHD](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_cdc.c#698)
//! requests the full object before preinit. Linux
//! [requests](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/common.c#L308-L336)
//! the [17-word prefix](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/fwil_types.h#L791-L809).
//!
//! The [public CYW43455 module log](https://community.infineon.com/t5/Wi-Fi-Bluetooth-for-Linux/Monitor-Mode-Feature-on-CYW43455/td-p/138749)
//! supplies PCI, radio and PHY identifiers for this virtual profile. Chip,
//! package, and D11 revision match our enumeration ROM. We do not identify
//! the camera's actual module, board, calibration, or firmware build.

pub(super) const COMMAND: u32 = 98;
pub(super) const LEGACY: usize = 48;
const LINUX: usize = 17 * 4;
// 23 u32 fields, two u16 fields, then UC_URL_LEN bytes.
const DHD: usize = 23 * 4 + 2 * 2 + 128;

/// Simulation policy for intermediate buffer lengths: return the largest
/// complete published layout that fits. Never return a partial field.
pub(super) fn length(capacity: usize) -> Option<usize> {
    [DHD, LINUX, LEGACY]
        .into_iter()
        .find(|&len| len <= capacity)
}

pub(super) fn data() -> [u8; DHD] {
    // Zero denotes an unmodeled field here. In particular, leave the board
    // and NVRAM identities empty and do not copy a module's software version.
    // The log reports bus 0 for this field, despite the host using SDIO.
    let mut bytes = [0; DHD];
    for (offset, value) in [
        (0, 0x14e4_u32), // vendorid
        (4, 0x43ab),     // deviceid
        (8, 0x58_030b),  // radiorev
        (12, 6),         // chiprev
        (16, 54),        // corerev (D11)
        (44, 0x4345),    // chipnum
        (48, 0x0b),      // phytype
        (52, 20),        // phyrev
        (60, 2),         // chippkg
    ] {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes
}
