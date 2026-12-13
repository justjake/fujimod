//! Bounded host-side observations of completed BCDC exchanges. These counters
//! are independent of device behavior and do not belong in checkpoints.

use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};

const RECENT: usize = 48;

const MAX_GROUPS: usize = 64;
const GET_VAR: u32 = 262;
const SET_VAR: u32 = 263;

/// The parser supplies only the name before the first NUL, never arguments.
pub(crate) struct Exchange<'a> {
    pub(crate) command: u32,
    pub(crate) set: bool,
    pub(crate) name: Option<&'a [u8]>,
    pub(crate) input_len: usize,
    pub(crate) capacity: usize,
    pub(crate) status: i32,
}

// Only static literals can reach stored state. Exact matching also excludes
// arbitrary suffixes, invalid encodings and embedded parameters. BSS-indexed
// forms group with the same public operation on the primary interface.
//
// Names from Linux v6.12 brcmfmac cfg80211.c, common.c, core.c, p2p.c and feature.c:
// <https://github.com/torvalds/linux/tree/v6.12/drivers/net/wireless/broadcom/brcm80211/brcmfmac>
// DHD dhd_linux.c, dhd_common.c, wl_cfg80211.c and wldev_common.c (bsscfg:):
// <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/>
fn public_name(input: &[u8]) -> &'static str {
    const NAMES: &str = "
        cap ver wlc_ver country cur_etheraddr clmver clmload clmload_status
        event_msgs event_msgs_ext event_log_tag_control event_log_get
        allmulti mcast_list arp_hostip arp_hostip_clear arp_ol arp_table_clear
        arp_version arpoe nd_hostip nd_hostip_clear ndoe nd_ra_filter_enable
        nd_unsolicited_na_filter proxy_arp_advertise ipmcast_l2filter toe toe_ol
        pkt_filter_delete pkt_filter_mode apf_size_limit apf_ver
        mpc pm2_sleep_ret pm_bcnrx mkeep_alive deepsleep lpc lpas adps
        bcn_li_bcn bcn_li_dtim bcn_timeout bcn_to_dly assoc_listen
        wowl wowl_cap wowl_activate wowl_clear wowl_pattern wowl_wakeind
        scan_ver scan_features scancache scansuppress escan iscan iscanresults
        pfn pfn_macaddr chanspec chanspecs per_chan_info if_band nmode vhtmode
        bw_cap mimo_bw_cap ht_features vht_features rateset obss_coex dump_obss
        rxchain txchain rxstreams txstreams txbf txbf_bfe_cap txbf_bfr_cap
        stbc_rx stbc_tx ldpc_cap qtxpower rtsthresh fragthresh rsdb_mode
        ampdu_ba_wsize ampdu_hostreorder ampdu_mpdu ampdu_release ampdu_tid
        amsdu_aggsf wme_ac_sta wme_apsd wme_bss_disable
        apsta ap_isolate mbss bss ssid closednet sta_info scb_probe
        pspretend_retry_limit pspretend_threshold
        interface_create interface_remove vndr_ie ie interworking
        auth wpa_auth wpaie wsec wsec_key sup_wpa mfp bip pmkid_info
        gtk_key_info buf_key_b4_m4 okc_enable okc_info_pmk
        join join_pref assoc_retry_max assoc_info assoc_req_ies assoc_resp_ies
        fullroamperiod roam_off roam_band roam_offload roam_env_detection
        roam_bcnloss_off roam_time_thresh roam_exp_params rssi_event rssi_monitor
        tdls_enable tdls_endpoint tdls_sta_info tdls_auto_op tdls_wfd_mode
        p2p p2p_da_override p2p_dev p2p_disc p2p_ifadd p2p_ifdel p2p_ifdis
        p2p_ifupd p2p_scan p2p_state actframe actframe_abort
    ";
    let name = input.strip_prefix(b"bsscfg:").unwrap_or(input);
    NAMES
        .split_ascii_whitespace()
        .find(|known| known.as_bytes() == name)
        .unwrap_or("unknown")
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    command: u32,
    set: bool,
    status: i32,
    iovar: Option<&'static str>,
}

#[derive(Debug)]
struct Failure {
    first_ms: u64,
    last_ms: u64,
    count: u64,
    input_len: usize,
    capacity: usize,
}

#[derive(Default, Debug)]
pub(crate) struct Diagnostics {
    successful: u64,
    failed: u64,
    overflow: u64,
    failures: BTreeMap<Key, Failure>,
    recent: VecDeque<(u64, Key)>,
}

impl Diagnostics {
    pub(crate) fn record(&mut self, now_ms: u64, exchange: Exchange<'_>) {
        let key = Key {
            command: exchange.command,
            set: exchange.set,
            status: exchange.status,
            iovar: matches!(exchange.command, GET_VAR | SET_VAR)
                .then(|| public_name(exchange.name.unwrap_or_default())),
        };
        // Preserve ordering across successful and failed commands, including
        // state changes that precede a refusal. Never retain request arguments.
        if self.recent.len() == RECENT {
            self.recent.pop_front();
        }
        self.recent.push_back((now_ms, key.clone()));
        if exchange.status == 0 {
            self.successful = self.successful.saturating_add(1);
            return;
        }
        self.failed = self.failed.saturating_add(1);
        let full = self.failures.len() == MAX_GROUPS;
        let group = match self.failures.entry(key) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(_) if full => {
                self.overflow = self.overflow.saturating_add(1);
                return;
            }
            std::collections::btree_map::Entry::Vacant(entry) => entry.insert(Failure {
                first_ms: now_ms,
                last_ms: now_ms,
                count: 0,
                input_len: exchange.input_len,
                capacity: exchange.capacity,
            }),
        };
        group.count = group.count.saturating_add(1);
        group.last_ms = now_ms;
        group.input_len = exchange.input_len;
        group.capacity = exchange.capacity;
    }

    /// Lengths describe the most recent occurrence. Overflow counts failed
    /// exchanges without a stored group and is included in the failed total.
    pub(crate) fn report(&self) -> Value {
        let failures: Vec<_> = self
            .failures
            .iter()
            .map(|(key, group)| {
                json!({
                    "command": key.command,
                    "set": key.set,
                    "status": key.status,
                    "iovar": key.iovar,
                    "first_ms": group.first_ms,
                    "last_ms": group.last_ms,
                    "count": group.count,
                    "input_len": group.input_len,
                    "capacity": group.capacity,
                })
            })
            .collect();
        json!({
            "successful": self.successful,
            "failed": self.failed,
            "overflow": self.overflow,
            "failures": failures,
            "recent": self.recent.iter().map(|(ms, key)| json!({
                "ms": ms, "command": key.command, "set": key.set,
                "iovar": key.iovar, "status": key.status,
            })).collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(name: &[u8]) -> Exchange<'_> {
        Exchange {
            command: GET_VAR,
            set: false,
            name: Some(name),
            input_len: 10,
            capacity: 32,
            status: -23,
        }
    }

    #[test]
    fn recent_commands_keep_order_and_only_public_names() {
        let mut d = Diagnostics::default();
        for i in 0..=RECENT {
            d.record(i as u64, query(b"bss"));
        }
        d.record(
            99,
            Exchange {
                status: 0,
                ..query(b"private")
            },
        );
        let report = d.report();
        let recent = report["recent"].as_array().unwrap();
        assert_eq!(recent.len(), RECENT);
        assert_eq!(recent[0]["ms"], 2);
        assert_eq!(recent[0]["iovar"], "bss");
        assert_eq!(recent[RECENT - 1]["status"], 0);
        assert_eq!(recent[RECENT - 1]["iovar"], "unknown");
        assert!(!report.to_string().contains("private"));
    }

    #[test]
    fn counts_success_and_groups_failures_by_public_operation() {
        let mut d = Diagnostics::default();
        d.record(
            1,
            Exchange {
                status: 0,
                ..query(b"wsec_key")
            },
        );
        d.record(7, query(b"escan"));
        d.record(
            12,
            Exchange {
                input_len: 22,
                capacity: 64,
                ..query(b"bsscfg:escan")
            },
        );
        assert_eq!(
            d.report(),
            json!({
                "recent":[
                    {"ms":1, "command":262, "set":false, "status":0, "iovar":"wsec_key"},
                    {"ms":7, "command":262, "set":false, "status":-23, "iovar":"escan"},
                    {"ms":12, "command":262, "set":false, "status":-23, "iovar":"escan"}
                ],
                "successful":1, "failed":2, "overflow":0, "failures":[{
                    "command":262, "set":false, "status":-23, "iovar":"escan",
                    "first_ms":7, "last_ms":12, "count":2, "input_len":22, "capacity":64
                }]
            })
        );
        d.record(13, query(b"mcast_list"));
        d.record(
            14,
            Exchange {
                set: true,
                ..query(b"escan")
            },
        );
        d.record(
            15,
            Exchange {
                status: -14,
                ..query(b"escan")
            },
        );
        d.record(
            16,
            Exchange {
                command: SET_VAR,
                ..query(b"escan")
            },
        );
        assert_eq!(d.failures.len(), 5);
    }

    #[test]
    fn arbitrary_names_never_enter_state_or_output() {
        let mut d = Diagnostics::default();
        for name in [
            b"unknown-one".as_slice(),
            b"bsscfg:unknown-two",
            b"ssid\0extra",
            b"auth\xff",
            b"bsscfg:bsscfg:auth",
        ] {
            d.record(5, query(name));
        }
        d.record(
            6,
            Exchange {
                name: None,
                ..query(b"")
            },
        );
        d.record(
            7,
            Exchange {
                command: 140,
                ..query(b"ssid")
            },
        );
        let report = d.report();
        let groups = report["failures"].as_array().unwrap();
        assert_eq!(groups.len(), 2);
        assert!(groups[0]["iovar"].is_null());
        assert_eq!(groups[1]["iovar"], "unknown");
        assert_eq!(groups[1]["count"], 6);
        for text in [format!("{d:?}"), report.to_string()] {
            for fragment in ["unknown-one", "unknown-two", "ssid", "auth", "extra"] {
                assert!(!text.contains(fragment));
            }
        }
    }

    #[test]
    fn cap_keeps_existing_groups_live_and_counts_overflow() {
        let mut d = Diagnostics::default();
        for command in 0..MAX_GROUPS as u32 + 2 {
            d.record(
                0,
                Exchange {
                    command,
                    ..query(b"")
                },
            );
        }
        d.record(
            1,
            Exchange {
                command: 0,
                ..query(b"")
            },
        );
        assert_eq!(d.failures.len(), MAX_GROUPS);
        assert_eq!(d.overflow, 2);
        assert_eq!(d.failed, MAX_GROUPS as u64 + 3);
        assert_eq!(d.report()["failures"][0]["count"], 2);
        d.overflow = u64::MAX;
        d.failed = u64::MAX;
        d.record(2, query(b"auth"));
        assert_eq!((d.failed, d.overflow), (u64::MAX, u64::MAX));
    }
}
