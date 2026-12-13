//! The virtual scan environment exposes one 2.4 GHz band, channels 1–11
//! at 20 MHz. These are simulation choices, independent of physical radio
//! capabilities and regional channel permissions.
//!
//! DHD command numbers, band and per-channel flags:
//! <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/wlioctl_defs.h#715>
//! Counted u32 lists, valid channels, channel filters and band discovery:
//! <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/wlioctl.h#979>
//! <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfg80211.c#3159>
//! See also wl_construct_reginfo, __wl_update_wiphybands and
//! wl_cfg80211_get_chanspecs_2g in that file.
//! Linux D11AC bit assignments, brcmf_construct_chaninfo and band list:
//! <https://github.com/torvalds/linux/blob/v6.12/drivers/net/wireless/broadcom/brcm80211/include/brcmu_d11.h#L54-L86>
//! <https://github.com/torvalds/linux/blob/v6.12/drivers/net/wireless/broadcom/brcm80211/brcmfmac/cfg80211.c#L6957-L7061>
//! <https://github.com/torvalds/linux/blob/v6.12/drivers/net/wireless/broadcom/brcm80211/brcmfmac/cfg80211.c#L7658-L7675>

use super::word;

pub(super) const GET_BANDLIST: u32 = 140;
pub(super) const GET_BAND: u32 = 141;
pub(super) const GET_VALID_CHANNELS: u32 = 217;
const GET_VAR: u32 = 262;

pub(super) const CHANNELS: usize = 11;
const BAND_2G: u32 = 2;
const BW20_2G: u16 = 0x1000;
const BW40_2G: u16 = 0x1800;
const BW20_5G: u16 = 0xd000;
const LIST_BYTES: usize = 4 * (1 + CHANNELS);
const BAND: [u8; 4] = BAND_2G.to_le_bytes();
const BANDLIST: [u8; 8] = [1, 0, 0, 0, BAND[0], BAND[1], BAND[2], BAND[3]];
const NUMBERS: [u8; LIST_BYTES] = channel_list(0);
const SPECS: [u8; LIST_BYTES] = channel_list(BW20_2G);
const EMPTY: [u8; 4] = 0u32.to_le_bytes();
// VALID_HW | VALID_SW within the virtual band. No DFS or passive restriction.
const INFO: [u8; 4] = 3u32.to_le_bytes();

pub(super) fn valid_chanspec(spec: u16) -> bool {
    (BW20_2G + 1..=BW20_2G + CHANNELS as u16).contains(&spec)
}

const fn channel_list(prefix: u16) -> [u8; LIST_BYTES] {
    let mut bytes = [0; LIST_BYTES];
    bytes[0] = CHANNELS as u8;
    let mut channel = 1;
    while channel <= CHANNELS {
        let spec = (prefix | channel as u16).to_le_bytes();
        bytes[channel * 4] = spec[0];
        bytes[channel * 4 + 1] = spec[1];
        channel += 1;
    }
    bytes
}

pub(super) fn command(command: u32, input: &[u8]) -> Result<&'static [u8], String> {
    match command {
        // Both use shared output buffers. The driver can initialize BAND to -1.
        GET_BANDLIST => Ok(&BANDLIST),
        GET_BAND => Ok(&BAND),
        GET_VALID_CHANNELS if input.len() >= 4 && word(input, 0) >= CHANNELS as u32 => Ok(&NUMBERS),
        GET_VALID_CHANNELS => Err("missing or insufficient channel list capacity".into()),
        _ => Err("unsupported band command".into()),
    }
}

pub(super) fn get(name: &[u8], input: &[u8]) -> Result<&'static [u8], String> {
    match (name, input) {
        (b"chanspecs", []) => Ok(&SPECS),
        // DHD and brcmfmac can include a zeroed output buffer after the filter.
        (b"chanspecs", [lo, hi, rest @ ..]) if rest.iter().all(|&x| x == 0) => {
            match u16::from_le_bytes([*lo, *hi]) {
                0 | BW20_2G => Ok(&SPECS),
                BW40_2G | BW20_5G => Ok(&EMPTY),
                _ => Err("unsupported chanspec filter".into()),
            }
        }
        (b"per_chan_info", [lo, hi, 0, 0, rest @ ..])
            if valid_chanspec(u16::from_le_bytes([*lo, *hi])) && rest.iter().all(|&x| x == 0) =>
        {
            Ok(&INFO)
        }
        _ => Err("unsupported channel query".into()),
    }
}

/// Check saved replies against this inventory, including required sizes
/// when the guest supplied a short output buffer.
pub(super) fn valid_reply(command: u32, length: usize, data: Option<&[u8]>) -> bool {
    let matches = |expected: &[u8]| length == expected.len() && data.is_none_or(|d| d == expected);
    match command {
        GET_BANDLIST => matches(&BANDLIST),
        GET_BAND => matches(&BAND),
        GET_VALID_CHANNELS => matches(&NUMBERS),
        GET_VAR => matches(&SPECS) || matches(&EMPTY) || matches(&INFO),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advertised_channels_match_escan_and_per_channel_info() {
        assert_eq!(
            command(GET_BANDLIST, &[0; 12]).unwrap(),
            [1, 0, 0, 0, 2, 0, 0, 0]
        );
        assert_eq!(command(GET_BAND, &[0xff; 4]).unwrap(), [2, 0, 0, 0]);
        let numbers = command(GET_VALID_CHANNELS, &256u32.to_le_bytes()).unwrap();
        let specs = get(b"chanspecs", &[0; 1536]).unwrap();
        assert_eq!(specs, get(b"chanspecs", &[]).unwrap());
        assert_eq!(specs, get(b"chanspecs", &[0, 16]).unwrap());
        assert_eq!(specs.len(), 48);
        assert_eq!(word(specs, 0), 11);
        assert_eq!(word(numbers, 0), 11);
        for channel in 1..=11 {
            assert_eq!(word(numbers, channel * 4), channel as u32);
            let spec = word(specs, channel * 4);
            assert_eq!(spec, 0x1000 + channel as u32);
            assert!(valid_chanspec(spec as u16));
            let mut query = [0; 242];
            query[..4].copy_from_slice(&spec.to_le_bytes());
            assert_eq!(get(b"per_chan_info", &query).unwrap(), [3, 0, 0, 0]);
        }
    }

    #[test]
    fn known_empty_filters_and_unsupported_queries_are_distinct() {
        for filter in [[0, 0x18], [0, 0xd0]] {
            assert_eq!(get(b"chanspecs", &filter).unwrap(), [0; 4]);
        }
        for bad in [&[0][..], &[1, 16], &[0, 16, 1], &[0, 0xff]] {
            assert!(get(b"chanspecs", bad).is_err());
        }
        for bad in [0x1000u32, 0x100c, 0x1801, 0xd001, 0x11001, 1] {
            assert!(get(b"per_chan_info", &bad.to_le_bytes()).is_err());
        }
        assert!(get(b"per_chan_info", &[1, 16]).is_err());
        assert!(command(GET_VALID_CHANNELS, &[]).is_err());
        assert!(command(GET_VALID_CHANNELS, &10u32.to_le_bytes()).is_err());
    }

    #[test]
    fn checkpoint_checks_exact_values_and_short_reply_lengths() {
        for (id, bytes) in [
            (GET_BANDLIST, BANDLIST.as_slice()),
            (GET_BAND, &BAND),
            (GET_VALID_CHANNELS, &NUMBERS),
            (GET_VAR, &SPECS),
            (GET_VAR, &INFO),
            (GET_VAR, &EMPTY),
        ] {
            assert!(valid_reply(id, bytes.len(), Some(bytes)));
            assert!(valid_reply(id, bytes.len(), None));
            assert!(!valid_reply(id, bytes.len() - 1, None));
            let mut bad = bytes.to_vec();
            bad[0] ^= 0x80;
            assert!(!valid_reply(id, bytes.len(), Some(&bad)));
        }
        assert!(!valid_reply(GET_VALID_CHANNELS, SPECS.len(), Some(&SPECS)));
    }
}
