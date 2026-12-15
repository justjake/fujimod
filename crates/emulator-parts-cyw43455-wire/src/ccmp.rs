//! CCMP-128 for one unfragmented, non-QoS three-address infrastructure
//! Data MPDU, excluding FCS. The caller binds the addresses to the link,
//! selects the pairwise/group key and owns the per-key packet counters.
//! Linux v6.18 AAD masks, nonce and packet number layout:
//! <https://github.com/torvalds/linux/blob/v6.18/net/mac80211/wpa.c#L321-L423>
//! <https://github.com/torvalds/linux/blob/v6.18/include/linux/ieee80211.h#L31-L61>
use aes::Aes128;
use ccm::{
    Ccm,
    aead::{AeadInPlace, KeyInit},
    consts::{U8, U13},
};

type Ccmp = Ccm<Aes128, U8, U13>;

const MAX_PN: u64 = (1 << 48) - 1;
const PROTECTED: u8 = 0x40;
const MUTABLE: u8 = 0x38; // Retry, Power Management and More Data
const MAX_BODY: usize = 8 + 1500; // LLC/SNAP and Ethernet payload

fn header(mpdu: &[u8], encrypted: bool) -> Result<([u8; 24], &[u8]), String> {
    let (hdr, body) = mpdu
        .split_first_chunk::<24>()
        .ok_or("short CCMP MAC header")?;
    let overhead = if encrypted { 16 } else { 0 };
    if !(1 + overhead..=MAX_BODY + overhead).contains(&body.len())
        || hdr[0] != 8
        || (hdr[1] & PROTECTED != 0) != encrypted
        || !matches!(hdr[1] & !(PROTECTED | MUTABLE), 1 | 2)
        || hdr[22] & 15 != 0
    {
        return Err("unsupported CCMP frame control, fragment or length".into());
    }
    let to_ap = hdr[1] & 1 != 0;
    if hdr[4..22].as_chunks::<6>().0.contains(&[0; 6])
        || hdr[4..10] == hdr[10..16]
        || hdr[10] & 1 != 0
        || (if to_ap { hdr[4] } else { hdr[16] }) & 1 != 0
    {
        return Err("invalid CCMP infrastructure addresses".into());
    }
    Ok((*hdr, body))
}

fn inputs(hdr: &[u8; 24], pn: u64) -> ([u8; 13], [u8; 22]) {
    let mut nonce = [0; 13];
    nonce[1..7].copy_from_slice(&hdr[10..16]);
    nonce[7..].copy_from_slice(&pn.to_be_bytes()[2..]);
    // Duration and the sequence number are omitted or masked. The fragment
    // number is zero for this profile. CCM supplies the AAD length prefix.
    let mut aad = [0; 22];
    aad[0] = hdr[0];
    aad[1] = hdr[1] & !MUTABLE;
    aad[2..20].copy_from_slice(&hdr[4..22]);
    (nonce, aad)
}

/// Protect a clear MPDU with a fresh, nonzero 48-bit PN. Retransmit the
/// original ciphertext on retry. Never reuse a PN with different plaintext.
pub fn protect(key: &[u8; 16], key_id: u8, pn: u64, mpdu: &[u8]) -> Result<Vec<u8>, String> {
    if key_id > 3 || !(1..=MAX_PN).contains(&pn) {
        return Err("invalid CCMP key index or packet number".into());
    }
    let (mut hdr, body) = header(mpdu, false)?;
    hdr[1] |= PROTECTED;
    let (nonce, aad) = inputs(&hdr, pn);
    let [a, b, c, d, e, f, _, _] = pn.to_le_bytes();
    let mut out = Vec::with_capacity(mpdu.len() + 16);
    out.extend(hdr);
    out.extend([a, b, 0, 0x20 | key_id << 6, c, d, e, f]);
    out.extend(body);
    let mic = Ccmp::new(key.into())
        .encrypt_in_place_detached(&nonce.into(), &aad, &mut out[32..])
        .map_err(|_| "CCMP encryption failed")?;
    out.extend(mic);
    Ok(out)
}

/// Verify and decrypt. Commit the returned PN to the receive counter only
/// on success. Use zero for a newly installed key's initial receive counter.
pub fn unprotect(
    key: &[u8; 16],
    key_id: u8,
    last_pn: u64,
    mpdu: &[u8],
) -> Result<(u64, Vec<u8>), String> {
    let (mut hdr, body) = header(mpdu, true)?;
    if key_id > 3 || last_pn > MAX_PN || body[2] != 0 || body[3] != 0x20 | key_id << 6 {
        return Err("invalid CCMP header or receive counter".into());
    }
    let pn = u64::from_le_bytes([body[0], body[1], body[4], body[5], body[6], body[7], 0, 0]);
    if pn <= last_pn {
        return Err("stale CCMP packet number".into());
    }
    let (nonce, aad) = inputs(&hdr, pn);
    let (ciphertext, mic) = body[8..].split_at(body.len() - 16);
    let mut clear = Vec::with_capacity(mpdu.len() - 16);
    hdr[1] &= !PROTECTED;
    clear.extend(hdr);
    clear.extend(ciphertext);
    let tag: &[u8; 8] = mic.try_into().expect("fixed CCMP MIC");
    Ccmp::new(key.into())
        .decrypt_in_place_detached(&nonce.into(), &aad, &mut clear[24..], tag.into())
        .map_err(|_| "CCMP authentication failed")?;
    Ok((pn, clear))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data;

    const AP: [u8; 6] = [2, 0, 0, 0, 0, 1];
    const PEER: [u8; 6] = [2, 0, 0, 0, 0, 2];
    const KEY: [u8; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
    const PN: u64 = 0x0102_0304_0506;

    fn uplink() -> Vec<u8> {
        let ethernet = [
            2, 0, 0, 0, 0, 3, 2, 0, 0, 0, 0, 2, 8, 0, 0x45, 0, 0, 20, 0x12, 0x34, 0, 0, 64, 17, 0,
            0, 192, 0, 2, 1, 192, 0, 2, 2,
        ];
        data::from_peer(AP, PEER, &ethernet, 0xabc).unwrap()
    }

    #[test]
    fn independent_ccm_vector_checks_nonce_aad_pn_and_tag_order() {
        // Node crypto (OpenSSL aes-128-ccm, 8-byte tag) with explicit
        // nonce 00020000000002010203040506 and the 22-byte AAD
        // 08410200000000010200000000020200000000030000.
        let frame = uplink();
        let encrypted = protect(&KEY, 0, PN, &frame).unwrap();
        assert_eq!(&encrypted[..2], &[8, 0x41]);
        assert_eq!(&encrypted[2..24], &frame[2..24]);
        assert_eq!(&encrypted[24..32], &[6, 5, 0, 0x20, 4, 3, 2, 1]);
        assert_eq!(
            &encrypted[32..],
            &[
                0x29, 0x10, 0xaa, 0x2b, 0xa8, 0x39, 0xe3, 0xdd, 0x37, 0x3f, 0x15, 0x89, 0x93, 0xe9,
                0xd3, 0x69, 0xf8, 0xf3, 0x38, 0x7d, 0xec, 0x4f, 0xd6, 0x34, 0x3a, 0xa4, 0x32, 0xc8,
                0x5a, 0x88, 0x2b, 0x20, 0xb2, 0x1a, 0x9e, 0xd3
            ]
        );
        assert_eq!(unprotect(&KEY, 0, PN - 1, &encrypted).unwrap(), (PN, frame));
    }

    #[test]
    fn group_and_unicast_downlinks_round_trip_at_counter_limits() {
        for (da, id, pn) in [(PEER, 0, 1), ([255; 6], 3, MAX_PN)] {
            let mut ethernet = [da, AP].concat();
            ethernet.extend([8, 6]);
            ethernet.resize(1514, 0x55);
            let frame = data::from_ap(AP, PEER, &ethernet, 4095).unwrap();
            let encrypted = protect(&KEY, id, pn, &frame).unwrap();
            assert_eq!(encrypted[27], 0x20 | id << 6);
            let (counter, clear) = unprotect(&KEY, id, pn - 1, &encrypted).unwrap();
            assert_eq!(counter, pn);
            assert_eq!(data::to_peer(AP, PEER, &clear).unwrap(), Some(ethernet));
            assert!(unprotect(&KEY, id, pn, &encrypted).is_err());
            assert!(unprotect(&KEY, id, MAX_PN + 1, &encrypted).is_err());
        }
    }

    #[test]
    fn masks_mutable_fields_but_authenticates_addresses_pn_payload_and_mic() {
        let frame = uplink();
        let encrypted = protect(&KEY, 0, PN, &frame).unwrap();
        let mut retry = encrypted.clone();
        let mut expected = frame;
        for (at, mask) in [(1, 0x38), (2, 255), (3, 255), (22, 0xf0), (23, 255)] {
            retry[at] ^= mask;
            expected[at] ^= mask;
        }
        assert_eq!(unprotect(&KEY, 0, 0, &retry).unwrap(), (PN, expected));
        for (at, mask) in [
            (1, 3),
            (9, 8),
            (15, 8),
            (21, 8),
            (24, 1),
            (26, 1),
            (27, 1),
            (27, 32),
            (31, 1),
            (32, 1),
            (encrypted.len() - 1, 1),
        ] {
            let mut bad = encrypted.clone();
            bad[at] ^= mask;
            assert!(unprotect(&KEY, 0, 0, &bad).is_err(), "byte {at}");
        }
        assert!(unprotect(&[0; 16], 0, 0, &encrypted).is_err());
        assert!(unprotect(&KEY, 1, 0, &encrypted).is_err());
        assert!(unprotect(&KEY, 0, PN + 1, &encrypted).is_err());
    }

    #[test]
    fn rejects_invalid_counters_headers_and_truncation() {
        let frame = uplink();
        let encrypted = protect(&KEY, 0, PN, &frame).unwrap();
        assert!(protect(&KEY, 0, 0, &frame).is_err());
        assert!(protect(&KEY, 0, MAX_PN + 1, &frame).is_err());
        assert!(protect(&KEY, 4, 1, &frame).is_err());
        assert!(protect(&KEY, 0, 1, &encrypted).is_err());
        assert!(unprotect(&KEY, 0, 0, &frame).is_err());
        for end in 0..encrypted.len() {
            assert!(unprotect(&KEY, 0, 0, &encrypted[..end]).is_err());
        }
        for (at, value) in [(0, 0x88), (1, 0), (1, 3), (1, 5), (4, 1), (10, 1), (22, 1)] {
            let mut bad = frame.clone();
            bad[at] = value;
            assert!(protect(&KEY, 0, 1, &bad).is_err());
        }
        let mut bad = frame;
        bad.resize(1533, 0);
        assert!(protect(&KEY, 0, 1, &bad).is_err());
    }
}
