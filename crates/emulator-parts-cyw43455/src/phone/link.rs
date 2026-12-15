//! One virtual phone association. Handshake retries never replace the
//! installed packet counters. A new association needs a fresh Link and nonce.
use crate::wire::{ccmp, data};
use fujimod_emulator_parts_wifi_network::wpa2::supplicant::Supplicant;

pub(super) enum Received {
    Reply(Vec<u8>),
    Ethernet(Vec<u8>),
    Ignored,
}

pub(super) struct Link {
    pub(super) ap: [u8; 6],
    peer: [u8; 6],
    supplicant: Supplicant,
    sequence: u16,
    tx: u64,
    rx: u64,
    group_rx: u64,
}

impl Link {
    pub(super) fn new(
        passphrase: &str,
        ssid: &str,
        peer: [u8; 6],
        ap: [u8; 6],
        snonce: [u8; 32],
    ) -> Result<Self, String> {
        Ok(Self {
            ap,
            peer,
            supplicant: Supplicant::new(passphrase, ssid, peer, ap, snonce)?,
            sequence: 13, // Management frames reserve 0 through 12.
            tx: 0,
            rx: 0,
            group_rx: 0,
        })
    }

    pub(super) fn installed(&self) -> bool {
        self.supplicant.pairwise_key().is_some()
    }

    pub(super) fn receive(&mut self, mpdu: &[u8]) -> Result<Received, String> {
        if mpdu.len() < 24 || mpdu[0] != 8 || mpdu[1] & 3 != 2 || mpdu[10..16] != self.ap {
            return Ok(Received::Ignored);
        }
        let group = mpdu[4] & 1 != 0;
        if !group && mpdu[4..10] != self.peer {
            return Ok(Received::Ignored);
        }
        if mpdu[1] & 0x40 != 0 {
            let (id, key, counter) = if group {
                let Some((id, key)) = self.supplicant.group_key() else {
                    return Ok(Received::Ignored);
                };
                (id, key, &mut self.group_rx)
            } else {
                let Some(key) = self.supplicant.pairwise_key() else {
                    return Ok(Received::Ignored);
                };
                (0, key, &mut self.rx)
            };
            let Ok((pn, clear)) = ccmp::unprotect(key, id, *counter, mpdu) else {
                return Ok(Received::Ignored);
            };
            let Some(frame) = data::to_peer(self.ap, self.peer, &clear)? else {
                return Ok(Received::Ignored);
            };
            *counter = pn;
            // Rekeying is outside the one-exchange profile. Never deliver
            // key management traffic as a phone network packet.
            return Ok(if frame[12..14] == [0x88, 0x8e] {
                Received::Ignored
            } else {
                Received::Ethernet(frame)
            });
        }
        if group {
            return Ok(Received::Ignored);
        }
        let Some(frame) = data::to_peer(self.ap, self.peer, mpdu)? else {
            return Ok(Received::Ignored);
        };
        if frame[12..14] != [0x88, 0x8e] || frame[6..12] != self.ap {
            return Ok(Received::Ignored);
        }
        // Route by EAPOL-Key MIC flag. The supplicant checks the complete
        // descriptor, addresses, nonce, MIC and replay counter.
        if frame.get(15) != Some(&3) {
            return Ok(Received::Ignored);
        }
        let info = frame.get(19).ok_or("short EAPOL-Key frame")?;
        let response = if info & 1 == 0 {
            self.supplicant.message1(&frame)?
        } else {
            self.supplicant.message3(&frame)?
        };
        let reply = data::from_peer(self.ap, self.peer, &response, self.sequence)?;
        self.sequence = (self.sequence + 1) & 0xfff;
        Ok(Received::Reply(reply))
    }

    pub(super) fn send(&mut self, ethernet: &[u8]) -> Result<Vec<u8>, String> {
        let key = self
            .supplicant
            .pairwise_key()
            .ok_or("phone pairwise key not installed")?;
        let frame = data::from_peer(self.ap, self.peer, ethernet, self.sequence)?;
        // Uplinks always address the AP, including group Ethernet traffic.
        let packet = ccmp::protect(key, 0, self.tx + 1, &frame)?;
        self.tx += 1;
        self.sequence = (self.sequence + 1) & 0xfff;
        Ok(packet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_parts_wifi_network::wpa2::Authenticator;

    const AP: [u8; 6] = [2, 0, 0, 0, 0, 1];
    const PEER: [u8; 6] = [2, 0, 0, 0, 0, 2];

    fn reply(phone: &mut Link, packet: &[u8], sequence: u16) -> Vec<u8> {
        let Received::Reply(frame) = phone.receive(packet).unwrap() else {
            panic!("missing EAPOL reply");
        };
        assert_eq!(u16::from_le_bytes([frame[22], frame[23]]) >> 4, sequence);
        data::to_ap(AP, PEER, &frame).unwrap().unwrap()
    }

    fn ignored(phone: &mut Link, packet: &[u8]) {
        assert!(matches!(phone.receive(packet).unwrap(), Received::Ignored));
    }

    #[test]
    fn retries_preserve_pairwise_and_group_replay_windows() {
        let mut phone = Link::new("synthetic", "probe", PEER, AP, [9; 32]).unwrap();
        let mut ap = Authenticator::new("synthetic", "probe").unwrap();
        let outgoing = [PEER.as_slice(), &AP, &[8, 0, 1, 2, 3]].concat();
        let incoming = [AP.as_slice(), &PEER, &[8, 0, 4, 5, 6]].concat();
        let clear = data::from_ap(AP, PEER, &outgoing, 1).unwrap();
        ignored(&mut phone, &clear);
        assert!(!phone.installed());
        assert!(phone.send(&incoming).is_err());
        let first = data::from_ap(AP, PEER, &ap.message1(PEER, AP), 2).unwrap();
        let second = reply(&mut phone, &first, 13);
        assert!(reply(&mut phone, &first, 14) == second);
        assert!(!phone.installed());
        let third = data::from_ap(AP, PEER, &ap.message2(&second, PEER, AP).unwrap(), 3).unwrap();
        let fourth = reply(&mut phone, &third, 15);
        assert!(ap.message4(&fourth));
        assert!(phone.installed());
        ignored(&mut phone, &clear);
        let tk = ap.pairwise_key(PEER, AP).unwrap();
        let unicast = ccmp::protect(&tk, 0, 1, &clear).unwrap();
        let mut damaged = unicast.clone();
        *damaged.last_mut().unwrap() ^= 1;
        ignored(&mut phone, &damaged);
        assert!(
            matches!(phone.receive(&unicast).unwrap(), Received::Ethernet(frame) if frame == outgoing)
        );
        let (id, gtk) = ap.group_key().unwrap();
        let mut broadcast = outgoing;
        broadcast[..6].fill(0xff);
        let group = data::from_ap(AP, PEER, &broadcast, 4).unwrap();
        let group = ccmp::protect(gtk, id, 1, &group).unwrap();
        assert!(
            matches!(phone.receive(&group).unwrap(), Received::Ethernet(frame) if frame == broadcast)
        );
        let sent = phone.send(&incoming).unwrap();
        let (pn, plain) = ccmp::unprotect(&tk, 0, 0, &sent).unwrap();
        assert_eq!(pn, 1);
        assert_eq!(data::to_ap(AP, PEER, &plain).unwrap().unwrap(), incoming);
        assert!(reply(&mut phone, &third, 17) == fourth);
        ignored(&mut phone, &unicast);
        ignored(&mut phone, &group);
        let sent = phone.send(&incoming).unwrap();
        assert_eq!(ccmp::unprotect(&tk, 0, pn, &sent).unwrap().0, 2);
        phone.tx = (1 << 48) - 1;
        assert!(phone.send(&incoming).is_err());
    }
}
