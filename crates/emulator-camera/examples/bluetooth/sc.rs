//! Simulation-only Secure Connections Numeric Comparison initiator.
//! Core 5.4 Vol 3 Part H §§2.2.6–2.2.9, 2.3.5.6, 3.5–3.6:
//! https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-54/out/en/host/security-manager-specification.html
//! No persistence or radio access. Caller owns deadlines and disconnect on error.
//! SMP arrays are little endian; ring's SEC1 points and ECDH output are big endian.
use super::{
    sc_crypto::{f4, f5, f6, g2},
    smp::Action,
};
use ring::{
    agreement,
    rand::{SecureRandom, SystemRandom},
};

/// In-memory identity received during authenticated SC key distribution.
/// No Debug, serialization, or persistence. Addresses use HCI byte order.
pub struct Identity {
    irk: [u8; 16],
    address: [u8; 6],
    kind: u8,
}
impl Identity {
    pub fn matches(&self, address: [u8; 6], kind: u8) -> bool {
        if kind == self.kind && address == self.address {
            return true;
        }
        if kind != 1 || address[5] >> 6 != 1 {
            return false;
        }
        let random = u32::from_le_bytes([address[3], address[4], address[5] & 0x3f, 0]);
        if random == 0 || random == 0x3fffff {
            return false;
        }
        // Core 5.4 Vol 3 H §2.2.2, Appendix D.7; Vol 6 B §1.3.2.2.
        // https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-54/out/en/host/security-manager-specification.html
        use aes::{
            Aes128,
            cipher::{BlockEncrypt, KeyInit},
        };
        let mut key = self.irk;
        key.reverse();
        let mut input = [0; 16];
        input[..3].copy_from_slice(&address[3..]);
        input.reverse();
        let mut block = input.into();
        Aes128::new(&key.into()).encrypt_block(&mut block);
        address[..3]
            .iter()
            .zip(block[13..].iter().rev())
            .fold(0u8, |d, (a, b)| d | (a ^ b))
            == 0
    }
}

const REQUEST: [u8; 7] = [1, 1, 0, 0x0d, 16, 2, 2];
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Response,
    PublicKey,
    Confirm,
    Random,
    Compare,
    Check,
    Encryption,
    Identity,
    Address,
    SendAddress,
    SendComplete,
    Done,
    Failed,
}

// Intentionally no Debug: this object owns ephemeral secrets.
pub struct Pairing {
    phase: Phase,
    private: Option<agreement::EphemeralPrivateKey>,
    public: [u8; 64],
    peer: [u8; 64],
    nonce: [u8; 16],
    irk: [u8; 16],
    peer_nonce: [u8; 16],
    commitment: [u8; 16],
    dh: [u8; 32],
    mac: [u8; 16],
    ltk: [u8; 16],
    a: [u8; 7],
    b: [u8; 7],
    response: [u8; 7],
    peer_irk: Option<[u8; 16]>,
    identity: Option<Identity>,
}
impl Pairing {
    pub fn new(initiator: [u8; 6], responder: [u8; 6], responder_type: u8) -> Result<Self, String> {
        if responder_type > 1 {
            return Err("invalid responder address type".into());
        }
        let rng = SystemRandom::new();
        let private = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng)
            .map_err(|_| "P-256 key generation failed")?;
        let public = private
            .compute_public_key()
            .map_err(|_| "P-256 public key failed")?;
        let public = from_sec1(public.as_ref());
        let mut nonce = [0; 16];
        rng.fill(&mut nonce)
            .map_err(|_| "pairing randomness unavailable")?;
        let mut irk = [0; 16];
        rng.fill(&mut irk)
            .map_err(|_| "identity randomness unavailable")?;
        let mut a = [0; 7];
        a[..6].copy_from_slice(&initiator);
        let mut b = [0; 7];
        b[..6].copy_from_slice(&responder);
        b[6] = responder_type;
        Ok(Self {
            phase: Phase::Response,
            private: Some(private),
            public,
            peer: [0; 64],
            nonce,
            irk,
            peer_nonce: [0; 16],
            commitment: [0; 16],
            dh: [0; 32],
            mac: [0; 16],
            ltk: [0; 16],
            a,
            b,
            response: [0; 7],
            peer_irk: None,
            identity: None,
        })
    }
    pub fn request(&self) -> Vec<u8> {
        REQUEST.to_vec()
    }
    fn fail(&mut self) {
        self.phase = Phase::Failed;
        self.peer_irk = None;
        self.identity = None;
        self.private = None;
        self.dh.fill(0);
        self.irk.fill(0);
        self.mac.fill(0);
        self.ltk.fill(0);
        self.nonce.fill(0);
    }
    pub fn receive(&mut self, pdu: &[u8]) -> Result<Action, String> {
        let result = self.receive_inner(pdu);
        if result.is_err() {
            self.fail();
        }
        result
    }
    fn receive_inner(&mut self, pdu: &[u8]) -> Result<Action, String> {
        if pdu.first() == Some(&5) {
            return Err("peer rejected Secure Connections pairing".into());
        }
        match self.phase {
            Phase::Response => {
                if pdu.len() != 7 || pdu[0] != 2 {
                    return Err("expected pairing response".into());
                }
                // DisplayYesNo or KeyboardDisplay selects Numeric Comparison.
                // No downgrade, OOB, key-size reduction, CTKD, or signing keys.
                if !matches!(pdu[1], 1 | 4)
                    || pdu[2] != 0
                    || pdu[3] != 0x0d
                    || pdu[4] != 16
                    || pdu[5] & !2 != 0
                    || pdu[6] & !2 != 0
                {
                    return Err(
                        "peer does not support requested numeric comparison capabilities".into(),
                    );
                }
                self.response.copy_from_slice(pdu);
                self.phase = Phase::PublicKey;
                Ok(Action::Send(packet(0x0c, &self.public)))
            }
            Phase::PublicKey => {
                if pdu.len() != 65 || pdu[0] != 0x0c {
                    return Err("expected P-256 public key".into());
                }
                self.peer.copy_from_slice(&pdu[1..]);
                if self.peer == self.public {
                    return Err("reflected P-256 public key".into());
                }
                let point = to_sec1(self.peer);
                let peer = agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, point);
                self.dh = agreement::agree_ephemeral(
                    self.private.take().ok_or("missing ephemeral key")?,
                    &peer,
                    |bytes| {
                        let mut dh: [u8; 32] = bytes.try_into().expect("P-256 agreement length");
                        dh.reverse();
                        dh
                    },
                )
                .map_err(|_| "invalid P-256 public key")?;
                self.phase = Phase::Confirm;
                Ok(Action::Wait)
            }
            Phase::Confirm => {
                self.commitment = value(pdu, 3)?;
                self.phase = Phase::Random;
                Ok(Action::Send(packet(4, &self.nonce)))
            }
            Phase::Random => {
                self.peer_nonce = value(pdu, 4)?;
                if !equal(
                    f4(x(self.peer), x(self.public), self.peer_nonce, 0),
                    self.commitment,
                ) {
                    return Err("Secure Connections commitment mismatch".into());
                }
                (self.mac, self.ltk) = f5(self.dh, self.nonce, self.peer_nonce, self.a, self.b);
                self.dh.fill(0);
                self.phase = Phase::Compare;
                Ok(Action::Compare(g2(
                    x(self.public),
                    x(self.peer),
                    self.nonce,
                    self.peer_nonce,
                )))
            }
            Phase::Check => {
                let received = value(pdu, 0x0d)?;
                let expected = f6(
                    self.mac,
                    self.peer_nonce,
                    self.nonce,
                    [0; 16],
                    self.response[1..4].try_into().unwrap(),
                    self.b,
                    self.a,
                );
                if !equal(received, expected) {
                    return Err("Secure Connections DHKey check mismatch".into());
                }
                self.mac.fill(0);
                self.phase = Phase::Encryption;
                Ok(Action::Encrypt(std::mem::take(&mut self.ltk)))
            }
            Phase::Identity => {
                self.peer_irk = Some(value(pdu, 8)?);
                self.phase = Phase::Address;
                Ok(Action::Wait)
            }
            Phase::Address => {
                if pdu.len() != 8
                    || pdu[0] != 9
                    || pdu[1] > 1
                    || (pdu[1] == 1 && pdu[7] & 0xc0 != 0xc0)
                {
                    return Err("invalid identity address".into());
                }
                self.identity = Some(Identity {
                    irk: self.peer_irk.take().ok_or("missing responder IRK")?,
                    address: pdu[2..].try_into().unwrap(),
                    kind: pdu[1],
                });
                Ok(self.send_identity())
            }
            _ => Err("SMP PDU outside expected Secure Connections phase".into()),
        }
    }
    /// Call only after a person confirms the same six digits on both devices.
    /// A rejection or timeout is handled by dropping this pairing and disconnecting.
    pub fn confirm(&mut self) -> Result<Action, String> {
        if self.phase != Phase::Compare {
            self.fail();
            return Err("numeric confirmation out of order".into());
        }
        let check = f6(
            self.mac,
            self.nonce,
            self.peer_nonce,
            [0; 16],
            REQUEST[1..4].try_into().unwrap(),
            self.a,
            self.b,
        );
        self.phase = Phase::Check;
        Ok(Action::Send(packet(0x0d, &check)))
    }
    /// Call only after the virtual controller confirms successful encryption.
    pub fn encrypted(&mut self) -> Result<Action, String> {
        if self.phase != Phase::Encryption {
            self.fail();
            return Err("encryption completion out of order".into());
        }
        if self.response[6] & 2 != 0 {
            self.phase = Phase::Identity;
            Ok(Action::Wait)
        } else {
            Ok(self.send_identity())
        }
    }
    /// Identity is available only after both negotiated distributions finish.
    pub fn take_identity(&mut self) -> Option<Identity> {
        if self.phase == Phase::Done {
            self.identity.take()
        } else {
            None
        }
    }
    fn send_identity(&mut self) -> Action {
        if self.response[5] & 2 == 0 {
            self.irk.fill(0);
            self.phase = Phase::Done;
            Action::Complete
        } else {
            self.phase = Phase::SendAddress;
            Action::Send(packet(8, &std::mem::take(&mut self.irk)))
        }
    }
    /// Drain after successfully delivering each returned Send, before receiving
    /// another peer PDU. Drop/disconnect on delivery failure; never drain past it.
    /// Completion follows delivery of both initiator identity PDUs.
    pub fn next_outbound(&mut self) -> Option<Action> {
        match self.phase {
            Phase::SendAddress => {
                let mut address = vec![9, 0]; // Initiator identity is public.
                address.extend_from_slice(&self.a[..6]);
                self.phase = Phase::SendComplete;
                Some(Action::Send(address))
            }
            Phase::SendComplete => {
                self.phase = Phase::Done;
                Some(Action::Complete)
            }
            _ => None,
        }
    }
}
fn value(pdu: &[u8], opcode: u8) -> Result<[u8; 16], String> {
    if pdu.len() != 17 || pdu[0] != opcode {
        return Err("unexpected Secure Connections PDU".into());
    }
    Ok(pdu[1..].try_into().unwrap())
}
fn equal(a: [u8; 16], b: [u8; 16]) -> bool {
    a.iter().zip(b).fold(0u8, |d, (a, b)| d | (a ^ b)) == 0
}
fn packet(opcode: u8, body: &[u8]) -> Vec<u8> {
    let mut p = vec![opcode];
    p.extend(body);
    p
}
fn x(point: [u8; 64]) -> [u8; 32] {
    point[..32].try_into().unwrap()
}
fn from_sec1(point: &[u8]) -> [u8; 64] {
    let mut result: [u8; 64] = point[1..].try_into().expect("P-256 uncompressed point");
    result[..32].reverse();
    result[32..].reverse();
    result
}
fn to_sec1(mut point: [u8; 64]) -> [u8; 65] {
    point[..32].reverse();
    point[32..].reverse();
    let mut result = [0; 65];
    result[0] = 4;
    result[1..].copy_from_slice(&point);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn start() -> Pairing {
        Pairing::new([1; 6], [2; 6], 0).unwrap()
    }
    fn comparison_with_keys(initiator_keys: u8, keys: u8) -> (Pairing, [u8; 16], [u8; 16]) {
        let mut p = start();
        assert_eq!(p.request(), REQUEST);
        assert!(matches!(
            p.receive(&[2, 1, 0, 0x0d, 16, initiator_keys, keys])
                .unwrap(),
            Action::Send(_)
        ));
        let peer =
            agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &SystemRandom::new())
                .unwrap();
        let public = from_sec1(peer.compute_public_key().unwrap().as_ref());
        let own = agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, to_sec1(p.public));
        let dh = agreement::agree_ephemeral(peer, &own, |b| {
            let mut v: [u8; 32] = b.try_into().unwrap();
            v.reverse();
            v
        })
        .unwrap();
        assert!(matches!(
            p.receive(&packet(12, &public)).unwrap(),
            Action::Wait
        ));
        let nb = [7; 16];
        let cb = f4(x(public), x(p.public), nb, 0);
        assert!(
            matches!(p.receive(&packet(3,&cb)).unwrap(),Action::Send(v) if v==packet(4,&p.nonce))
        );
        let (mac, ltk) = f5(dh, p.nonce, nb, p.a, p.b);
        assert!(
            matches!(p.receive(&packet(4,&nb)).unwrap(),Action::Compare(n) if n==g2(x(p.public),x(public),p.nonce,nb) && n<1_000_000)
        );
        (p, mac, ltk)
    }
    fn comparison(keys: u8) -> (Pairing, [u8; 16], [u8; 16]) {
        comparison_with_keys(0, keys)
    }
    #[test]
    fn published_ah_vector_and_address_types() {
        // Core 5.4 Vol 3 H D.7, MSB-first printed IRK reversed to SMP order.
        let id = Identity {
            irk: [
                0x9b, 0x7d, 0x39, 0x0a, 0xa6, 0x10, 0x10, 0x34, 0x05, 0xad, 0xc8, 0x57, 0xa3, 0x34,
                0x02, 0xec,
            ],
            address: [2; 6],
            kind: 0,
        };
        let rpa = [0xaa, 0xfb, 0x0d, 0x94, 0x81, 0x70];
        assert!(id.matches(rpa, 1));
        assert!(!id.matches(rpa, 0));
        assert!(!id.matches(rpa, 2));
        assert!(id.matches([2; 6], 0));
        assert!(!id.matches([2; 6], 1));
        for index in 0..6 {
            let mut bad = rpa;
            bad[index] ^= 1;
            assert!(!id.matches(bad, 1));
        }
        for high in [0x30, 0xb0, 0xf0] {
            let mut bad = rpa;
            bad[5] = high;
            assert!(!id.matches(bad, 1));
        }
        let wrong = Identity {
            irk: [0; 16],
            address: [2; 6],
            kind: 0,
        };
        assert!(!wrong.matches(rpa, 1));
    }
    #[test]
    fn reciprocal_identity_is_sent_after_responder_keys() {
        for initiator in [0, 2] {
            for responder in [0, 2] {
                let (mut p, mac, _) = comparison_with_keys(initiator, responder);
                let irk = p.irk;
                assert!(p.take_identity().is_none());
                assert!(p.next_outbound().is_none());
                p.confirm().unwrap();
                let eb = f6(mac, p.peer_nonce, p.nonce, [0; 16], [1, 0, 13], p.b, p.a);
                p.receive(&packet(13, &eb)).unwrap();
                let mut action = p.encrypted().unwrap();
                if responder != 0 {
                    assert!(matches!(action, Action::Wait));
                    assert!(p.next_outbound().is_none());
                    assert!(matches!(
                        p.receive(&packet(8, &[8; 16])).unwrap(),
                        Action::Wait
                    ));
                    assert!(p.next_outbound().is_none());
                    action = p.receive(&[9, 0, 2, 2, 2, 2, 2, 2]).unwrap();
                }
                if initiator != 0 {
                    assert!(matches!(action, Action::Send(v) if v==packet(8,&irk)));
                    assert!(
                        matches!(p.next_outbound(), Some(Action::Send(v)) if v==[9,0,1,1,1,1,1,1])
                    );
                    assert!(matches!(p.next_outbound(), Some(Action::Complete)));
                } else {
                    assert!(matches!(action, Action::Complete));
                }
                assert!(p.next_outbound().is_none());
                assert_eq!(p.irk, [0; 16]);
                let identity = p.take_identity();
                assert_eq!(identity.is_some(), responder != 0);
                if let Some(identity) = identity {
                    assert!(identity.matches([2; 6], 0));
                }
                assert!(p.take_identity().is_none());
            }
        }
    }
    #[test]
    fn inbound_during_outbound_distribution_fails_closed() {
        for address_sent in [false, true] {
            let (mut p, mac, _) = comparison_with_keys(2, 0);
            p.confirm().unwrap();
            let eb = f6(mac, p.peer_nonce, p.nonce, [0; 16], [1, 0, 13], p.b, p.a);
            p.receive(&packet(13, &eb)).unwrap();
            assert!(matches!(p.encrypted().unwrap(), Action::Send(_)));
            if address_sent {
                assert!(matches!(p.next_outbound(), Some(Action::Send(_))));
            }
            assert!(p.receive(&packet(8, &[8; 16])).is_err());
            assert!(p.next_outbound().is_none());
        }
        let mut p = start();
        p.phase = Phase::Identity;
        assert!(p.receive(&[9, 0, 2, 2, 2, 2, 2, 2]).is_err());
        assert!(p.next_outbound().is_none());
    }
    #[test]
    fn numeric_confirmation_precedes_check_and_encryption() {
        for keys in [0, 2] {
            let (mut p, mac, ltk) = comparison(keys);
            let ea = f6(mac, p.nonce, p.peer_nonce, [0; 16], [1, 0, 0x0d], p.a, p.b);
            let eb = f6(mac, p.peer_nonce, p.nonce, [0; 16], [1, 0, 0x0d], p.b, p.a);
            assert!(matches!(p.confirm().unwrap(),Action::Send(v) if v==packet(13,&ea)));
            assert!(matches!(p.receive(&packet(13,&eb)).unwrap(),Action::Encrypt(k) if k==ltk));
            let action = p.encrypted().unwrap();
            if keys == 0 {
                assert!(matches!(action, Action::Complete));
            } else {
                assert!(matches!(action, Action::Wait));
                assert!(matches!(
                    p.receive(&packet(8, &[8; 16])).unwrap(),
                    Action::Wait
                ));
                assert!(matches!(
                    p.receive(&[9, 0, 2, 2, 2, 2, 2, 2]).unwrap(),
                    Action::Complete
                ));
            }
            assert!(p.encrypted().is_err());
        }
    }
    #[test]
    fn commitment_and_public_key_validation_are_terminal() {
        let mut p = start();
        p.receive(&[2, 1, 0, 13, 16, 0, 0]).unwrap();
        let reflected = packet(12, &p.public);
        assert!(p.receive(&reflected).is_err());
        let mut p = start();
        p.receive(&[2, 1, 0, 13, 16, 0, 0]).unwrap();
        let peer = start();
        p.receive(&packet(12, &peer.public)).unwrap();
        p.receive(&packet(3, &[0; 16])).unwrap();
        assert!(p.receive(&packet(4, &[7; 16])).is_err());
        assert!(p.confirm().is_err());
        assert!(p.private.is_none());
        assert_eq!(p.dh, [0; 32]);
        let a = start();
        let b = start();
        assert_ne!(a.public, b.public);
        assert_ne!(a.nonce, b.nonce);
        assert_ne!(a.irk, b.irk);
    }

    #[test]
    fn malformed_downgrade_and_mismatch_fail_closed() {
        for response in [
            vec![],
            vec![2, 3, 0, 13, 16, 0, 2],
            vec![2, 1, 0, 1, 16, 0, 2],
            vec![2, 1, 0, 13, 15, 0, 2],
            vec![2, 1, 0, 13, 16, 1, 2],
            vec![2, 1, 0, 13, 16, 0, 3],
        ] {
            let mut p = start();
            assert!(p.receive(&response).is_err());
            assert!(p.confirm().is_err());
        }
        let mut p = start();
        p.receive(&[2, 1, 0, 13, 16, 0, 0]).unwrap();
        assert!(p.receive(&packet(12, &[0; 64])).is_err());
        let (mut p, _, _) = comparison(0);
        assert!(p.receive(&packet(13, &[0; 16])).is_err()); // No user approval.
        let (mut p, _, _) = comparison(0);
        p.confirm().unwrap();
        assert!(p.receive(&packet(13, &[0; 16])).is_err());
        assert!(p.encrypted().is_err());
        let (mut p, _, _) = comparison(0);
        assert!(p.encrypted().is_err());
        let mut p = start();
        assert!(p.confirm().is_err());
    }
}
