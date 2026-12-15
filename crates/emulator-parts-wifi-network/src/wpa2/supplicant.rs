//! Virtual station for one WPA2-Personal CCMP exchange. The caller supplies
//! a fresh station nonce per exchange. No rekeying, PMK caching or key logging.
//! IEEE 802.11i EAPOL-Key version 2, SHA-1 MIC and RFC 3394 AES key wrap.

use super::*;

const PAIRWISE: u16 = DESCRIPTOR_VERSION | KEY_TYPE_PAIRWISE;
const FIRST: u16 = PAIRWISE | KEY_ACK;
const THIRD: u16 = FIRST | KEY_MIC | KEY_INSTALL | KEY_SECURE | KEY_ENCRYPTED;
// The fixed virtual AP advertises one RSN element and sends one GTK KDE.
// RSNE (22) + KDE (24) + DD 00 padding + eight wrap integrity bytes.
const WRAPPED: usize = 56;

pub struct Supplicant {
    station: [u8; 6],
    ap: [u8; 6],
    pmk: [u8; 32],
    snonce: [u8; 32],
    exchange: Option<Exchange>,
}

struct Exchange {
    replay: [u8; 8],
    anonce: [u8; 32],
    ptk: [u8; 48],
    installed: Option<Installed>,
}

struct Installed {
    third: Vec<u8>,
    fourth: Vec<u8>,
    id: u8,
    gtk: [u8; 16],
}

impl Supplicant {
    pub fn new(
        passphrase: &str,
        ssid: &str,
        station: [u8; 6],
        ap: [u8; 6],
        snonce: [u8; 32],
    ) -> Result<Self, String> {
        if !(8..=63).contains(&passphrase.len()) || !(1..=32).contains(&ssid.len()) {
            return Err("invalid WPA2 passphrase or SSID length".into());
        }
        if station == ap
            || [station, ap]
                .iter()
                .any(|mac| *mac == [0; 6] || mac[0] & 1 != 0)
            || snonce == [0; 32]
        {
            return Err("invalid WPA2 endpoints or station nonce".into());
        }
        let mut pmk = [0; 32];
        pbkdf2_hmac::<Sha1>(passphrase.as_bytes(), ssid.as_bytes(), 4096, &mut pmk);
        Ok(Self {
            station,
            ap,
            pmk,
            snonce,
            exchange: None,
        })
    }

    pub fn pairwise_key(&self) -> Option<&[u8; 16]> {
        let exchange = self.exchange.as_ref()?;
        exchange.installed.as_ref()?;
        exchange.ptk[32..].try_into().ok()
    }

    pub fn group_key(&self) -> Option<(u8, &[u8; 16])> {
        let keys = self.exchange.as_ref()?.installed.as_ref()?;
        Some((keys.id, &keys.gtk))
    }

    fn incoming<'a>(&self, frame: &'a [u8], info: u16, len: usize) -> Result<&'a [u8], String> {
        if frame.len() != 14 + KEY_DATA_OFFSET + len
            || frame[..6] != self.station
            || frame[6..12] != self.ap
            || frame[12..14] != [0x88, 0x8e]
        {
            return Err("unexpected EAPOL Ethernet frame".into());
        }
        let body = &frame[14..];
        if body[..2] != [2, EAPOL_KEY]
            || body[2..4] != ((KEY_BODY + len) as u16).to_be_bytes()
            || body[4] != 2
            || body[5..7] != info.to_be_bytes()
            || body[7..9] != [0, 16]
            || body[49..65] != [0; 16]
            || body[73..81] != [0; 8]
            || body[KEY_DATA_OFFSET - 2..KEY_DATA_OFFSET] != (len as u16).to_be_bytes()
        {
            return Err("invalid WPA2 key descriptor".into());
        }
        Ok(body)
    }

    /// Consume 1/4 and produce 2/4. A duplicate cannot replace the AP nonce.
    pub fn message1(&mut self, ethernet: &[u8]) -> Result<Vec<u8>, String> {
        let body = self.incoming(ethernet, FIRST, 0)?;
        let replay = body[KEY_REPLAY_OFFSET..KEY_NONCE_OFFSET]
            .try_into()
            .unwrap();
        let anonce = body[KEY_NONCE_OFFSET..49].try_into().unwrap();
        if anonce == [0; 32]
            || anonce == self.snonce
            || body[65..KEY_DATA_OFFSET - 2].iter().any(|&b| b != 0)
        {
            return Err("invalid WPA2 message one".into());
        }
        if let Some(old) = &self.exchange
            && (old.installed.is_some() || old.replay != replay || old.anonce != anonce)
        {
            return Err("unexpected WPA2 restart".into());
        }
        let exchange = self.exchange.get_or_insert_with(|| Exchange {
            replay,
            anonce,
            ptk: derive_ptk(&self.pmk, self.station, self.ap, &anonce, &self.snonce),
            installed: None,
        });
        Ok(reply(
            self.ap,
            self.station,
            &exchange.ptk,
            &replay,
            PAIRWISE | KEY_MIC,
            &self.snonce,
            &RSN_ELEMENT,
        ))
    }

    /// Consume 3/4 and produce 4/4. An identical retransmission returns the
    /// cached fourth frame without reinstalling keys or resetting counters.
    pub fn message3(&mut self, ethernet: &[u8]) -> Result<Vec<u8>, String> {
        let body = self.incoming(ethernet, THIRD, WRAPPED)?;
        let exchange = self
            .exchange
            .as_mut()
            .ok_or("unexpected WPA2 message three")?;
        if let Some(keys) = &exchange.installed {
            return if keys.third == body {
                Ok(keys.fourth.clone())
            } else {
                Err("unexpected WPA2 rekey".into())
            };
        }
        let replay: [u8; 8] = body[KEY_REPLAY_OFFSET..KEY_NONCE_OFFSET]
            .try_into()
            .unwrap();
        if replay <= exchange.replay || body[KEY_NONCE_OFFSET..49] != exchange.anonce {
            return Err("invalid WPA2 replay counter or nonce".into());
        }
        let mut signed = body.to_vec();
        signed[KEY_MIC_OFFSET..KEY_DATA_OFFSET - 2].fill(0);
        if !mac_eq(
            &eapol_mic(&exchange.ptk[..16], &signed),
            &body[KEY_MIC_OFFSET..KEY_DATA_OFFSET - 2],
        ) {
            return Err("WPA2 message three MIC mismatch".into());
        }
        let kek: [u8; 16] = exchange.ptk[16..32].try_into().unwrap();
        let cipher = KwAes128::new(&kek.into());
        let mut plaintext = [0; WRAPPED - 8];
        let data = cipher
            .unwrap_key(&body[KEY_DATA_OFFSET..], &mut plaintext)
            .map_err(|_| "invalid WPA2 key wrap")?;
        let (id, gtk) = group_data(data)?;
        let fourth = reply(
            self.ap,
            self.station,
            &exchange.ptk,
            &replay,
            PAIRWISE | KEY_MIC | KEY_SECURE,
            &[0; 32],
            &[],
        );
        exchange.installed = Some(Installed {
            third: body.to_vec(),
            fourth: fourth.clone(),
            id,
            gtk,
        });
        Ok(fourth)
    }
}

fn group_data(data: &[u8]) -> Result<(u8, [u8; 16]), String> {
    let kde = data
        .strip_prefix(&RSN_ELEMENT)
        .ok_or("unexpected WPA2 RSN element")?;
    let [221, 22, 0, 15, 172, 1, id, 0, gtk @ .., 221, 0] = kde else {
        return Err("invalid WPA2 group key element or padding".into());
    };
    if *id > 3 || gtk.len() != 16 {
        return Err("invalid WPA2 group key identifier or length".into());
    }
    Ok((*id, gtk.try_into().unwrap()))
}

fn reply(
    ap: [u8; 6],
    station: [u8; 6],
    ptk: &[u8; 48],
    replay: &[u8; 8],
    info: u16,
    nonce: &[u8; 32],
    data: &[u8],
) -> Vec<u8> {
    let mut body = key_frame(replay, info, 0, nonce, &[0; 16], data);
    let mic = eapol_mic(&ptk[..16], &body);
    body[KEY_MIC_OFFSET..KEY_DATA_OFFSET - 2].copy_from_slice(&mic);
    ethernet(ap, station, &body)
}

#[cfg(test)]
mod tests {
    use super::*;
    const STA: [u8; 6] = [2, 0, 0, 0, 0, 1];
    const AP: [u8; 6] = [2, 0, 0, 0, 0, 2];

    fn parties() -> (Authenticator, Supplicant) {
        (
            Authenticator::new("test-only", "virtual").unwrap(),
            Supplicant::new("test-only", "virtual", STA, AP, [9; 32]).unwrap(),
        )
    }

    #[test]
    fn handshake_and_retries_install_once() {
        let (mut ap, mut phone) = parties();
        let first = ap.message1(STA, AP);
        let second = phone.message1(&first).unwrap();
        assert!(phone.message1(&first).unwrap() == second);
        let third = ap.message2(&second, STA, AP).unwrap();
        assert!(phone.group_key().is_none() && phone.pairwise_key().is_none());
        let fourth = phone.message3(&third).unwrap();
        assert!(ap.message4(&fourth));
        assert!(phone.pairwise_key().is_some());
        assert!(phone.pairwise_key().copied() == ap.pairwise_key(STA, AP));
        assert!(phone.group_key() == ap.group_key());
        assert!(phone.message1(&first).is_err());
        assert!(phone.message3(&third).unwrap() == fourth);
        let mut changed = third;
        changed[14 + KEY_MIC_OFFSET] ^= 1;
        assert!(phone.message3(&changed).is_err());
        assert!(phone.group_key() == ap.group_key());
    }

    #[test]
    fn invalid_messages_never_commit_state() {
        let (mut ap, mut phone) = parties();
        let first = ap.message1(STA, AP);
        for offset in [0, 6, 12, 14, 15, 17, 18, 20, 22, 14 + KEY_MIC_OFFSET] {
            let mut bad = first.clone();
            bad[offset] ^= 1;
            assert!(phone.message1(&bad).is_err());
        }
        let second = phone.message1(&first).unwrap();
        let mut restart = first.clone();
        restart[14 + KEY_NONCE_OFFSET] ^= 1;
        assert!(phone.message1(&restart).is_err());
        let third = ap.message2(&second, STA, AP).unwrap();
        for end in 0..third.len() {
            assert!(phone.message3(&third[..end]).is_err());
        }
        for offset in [
            0,
            6,
            19,
            20,
            22,
            14 + KEY_MIC_OFFSET,
            14 + KEY_DATA_OFFSET - 1,
            14 + KEY_DATA_OFFSET,
        ] {
            let mut bad = third.clone();
            bad[offset] ^= 1;
            assert!(phone.message3(&bad).is_err());
        }
        // Re-sign invalid inputs to test checks independent of MIC failures.
        for offset in [KEY_REPLAY_OFFSET + 7, KEY_NONCE_OFFSET, KEY_DATA_OFFSET] {
            let mut bad = third.clone();
            let body = &mut bad[14..];
            body[offset] ^= if offset == KEY_REPLAY_OFFSET + 7 {
                3
            } else {
                1
            };
            body[KEY_MIC_OFFSET..KEY_MIC_OFFSET + 16].fill(0);
            let mic = eapol_mic(&ap.kck, body);
            body[KEY_MIC_OFFSET..KEY_MIC_OFFSET + 16].copy_from_slice(&mic);
            assert!(phone.message3(&bad).is_err());
        }
        assert!(phone.group_key().is_none() && phone.pairwise_key().is_none());
        assert!(ap.message4(&phone.message3(&third).unwrap()));
    }

    #[test]
    fn authenticated_group_data_still_requires_rsn_kde_and_padding() {
        let mut data = RSN_ELEMENT.to_vec();
        data.extend([221, 22, 0, 15, 172, 1, 1, 0]);
        data.extend([7; 16]);
        data.extend([221, 0]);
        assert!(group_data(&data).is_ok());
        for offset in [0, 7, 13, 19, 20, 22, 23, 24, 27, 28, 29, 46, 47] {
            let mut bad = data.clone();
            bad[offset] ^= 4;
            assert!(group_data(&bad).is_err());
        }
    }
}
