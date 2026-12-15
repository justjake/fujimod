//! Simulation-only LE legacy Just Works initiator. No radio or persistence.
//! Core 5.4, Vol 3 Part H §§2.2.3–2.2.4, 2.3.5, 3.5–3.6:
//! <https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-54/out/en/host/security-manager-specification.html>
//! Addresses, nonces, confirms, and keys use SMP/HCI least-significant-byte-first
//! order. The initiator uses a public address. The caller supplies a fresh nonce
//! for each pairing and owns deadlines, encryption, and disconnect on error.
use aes::{
    Aes128,
    cipher::{BlockEncrypt, KeyInit},
};

pub enum Action {
    Compare(u32),
    Send(Vec<u8>),
    /// STK in HCI byte order. Use zero EDIV and Rand for the initial encryption.
    Encrypt([u8; 16]),
    Wait,
    Complete,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Response,
    Confirm,
    Random,
    Encryption,
    Keys,
    Done,
    Failed,
}

pub struct Pairing {
    initiator: [u8; 6],
    responder: [u8; 6],
    responder_type: u8,
    nonce: [u8; 16],
    response: [u8; 7],
    confirm: [u8; 16],
    phase: Phase,
    keys: u8,
    step: u8,
    // Received keys stay local to this simulation. No bond persistence or logs.
    ltk: Option<[u8; 16]>,
    identity: Option<[u8; 16]>,
}
const REQUEST: [u8; 7] = [1, 3, 0, 1, 16, 0, 3];

impl Pairing {
    pub fn new(
        initiator: [u8; 6],
        responder: [u8; 6],
        responder_type: u8,
        nonce: [u8; 16],
    ) -> Self {
        Self {
            initiator,
            responder,
            responder_type,
            nonce,
            response: [0; 7],
            confirm: [0; 16],
            phase: if responder_type <= 1 {
                Phase::Response
            } else {
                Phase::Failed
            },
            keys: 0,
            step: 0,
            ltk: None,
            identity: None,
        }
    }
    pub fn request(&self) -> Vec<u8> {
        REQUEST.to_vec()
    }

    /// Malformed, duplicate, unsupported, or out-of-order PDUs terminally fail.
    pub fn receive(&mut self, pdu: &[u8]) -> Result<Action, String> {
        let result = self.receive_inner(pdu);
        if result.is_err() {
            self.phase = Phase::Failed;
        }
        result
    }
    fn receive_inner(&mut self, pdu: &[u8]) -> Result<Action, String> {
        if pdu.first() == Some(&5) {
            return Err("peer rejected pairing".into());
        }
        match self.phase {
            Phase::Response => {
                // Require full 128-bit keys and the requested bonding mode.
                // Core §2.3.5.1 table 2.8 and §3.5.2. Only the responder
                // may advertise SC. This NoInputNoOutput initiator selects
                // legacy Just Works even if the peer requests MITM. Preserve
                // both flags for c1. The result is unauthenticated.
                if pdu.len() != 7 || pdu[0] != 2 {
                    return Err("expected SMP pairing response".into());
                }
                if pdu[1] > 4
                    || pdu[2] != 0
                    || pdu[3] & !0x0c != 1
                    || pdu[4] != 16
                    || pdu[5] != 0
                    || pdu[6] & !3 != 0
                {
                    return Err(format!(
                        "unsupported SMP capabilities: IO={} OOB={} AuthReq={:#04x} key_size={} initiator={:#04x} responder={:#04x}",
                        pdu[1], pdu[2], pdu[3], pdu[4], pdu[5], pdu[6]
                    ));
                }
                self.response.copy_from_slice(pdu);
                self.keys = pdu[6];
                let confirm = c1(
                    self.nonce,
                    REQUEST,
                    self.response,
                    0,
                    self.responder_type,
                    self.initiator,
                    self.responder,
                );
                self.phase = Phase::Confirm;
                Ok(Action::Send(packet(3, &confirm)))
            }
            Phase::Confirm => {
                if pdu.len() != 17 || pdu[0] != 3 {
                    return Err("expected pairing confirm".into());
                }
                self.confirm.copy_from_slice(&pdu[1..]);
                self.phase = Phase::Random;
                Ok(Action::Send(packet(4, &self.nonce)))
            }
            Phase::Random => {
                if pdu.len() != 17 || pdu[0] != 4 {
                    return Err("expected pairing random".into());
                }
                let random: [u8; 16] = pdu[1..].try_into().unwrap();
                let expected = c1(
                    random,
                    REQUEST,
                    self.response,
                    0,
                    self.responder_type,
                    self.initiator,
                    self.responder,
                );
                let difference = expected
                    .iter()
                    .zip(self.confirm)
                    .fold(0u8, |d, (a, b)| d | (a ^ b));
                if difference != 0 {
                    return Err("pairing confirm mismatch".into());
                }
                self.phase = Phase::Encryption;
                // s1(TK, responder random, initiator random).
                Ok(Action::Encrypt(s1(random, self.nonce)))
            }
            Phase::Keys => {
                let (opcode, size) = match self.step {
                    0 => (6, 17),
                    1 => (7, 11),
                    2 => (8, 17),
                    3 => (9, 8),
                    _ => return Err("invalid key distribution state".into()),
                };
                if pdu.len() != size || pdu[0] != opcode {
                    return Err("unexpected key distribution PDU".into());
                }
                match self.step {
                    0 => self.ltk = Some(pdu[1..].try_into().unwrap()),
                    2 => self.identity = Some(pdu[1..].try_into().unwrap()),
                    3 if pdu[1] > 1 || (pdu[1] == 1 && pdu[7] & 0xc0 != 0xc0) => {
                        return Err("unsupported identity address".into());
                    }
                    _ => {}
                }
                self.step += 1;
                if self.step == 2 && self.keys & 2 == 0 {
                    self.step = 4;
                }
                if self.step == 4 {
                    self.phase = Phase::Done;
                    Ok(Action::Complete)
                } else {
                    Ok(Action::Wait)
                }
            }
            _ => Err("SMP PDU outside pairing receive phase".into()),
        }
    }
    /// Call only after the controller confirms successful STK encryption.
    pub fn encrypted(&mut self) -> Result<Action, String> {
        if self.phase != Phase::Encryption {
            self.phase = Phase::Failed;
            return Err("unexpected encryption completion".into());
        }
        if self.keys == 0 {
            self.phase = Phase::Done;
            return Ok(Action::Complete);
        }
        self.step = if self.keys & 1 != 0 { 0 } else { 2 };
        self.phase = Phase::Keys;
        Ok(Action::Wait)
    }
}
fn packet(opcode: u8, bytes: &[u8]) -> Vec<u8> {
    let mut pdu = Vec::with_capacity(1 + bytes.len());
    pdu.push(opcode);
    pdu.extend(bytes);
    pdu
}
// TK is zero for Just Works. Reverse between SMP integer order and AES order.
fn e(mut value: [u8; 16]) -> [u8; 16] {
    value.reverse();
    let cipher = Aes128::new(&[0u8; 16].into());
    let mut block = value.into();
    cipher.encrypt_block(&mut block);
    let mut out: [u8; 16] = block.into();
    out.reverse();
    out
}
fn c1(
    random: [u8; 16],
    request: [u8; 7],
    response: [u8; 7],
    iat: u8,
    rat: u8,
    ia: [u8; 6],
    ra: [u8; 6],
) -> [u8; 16] {
    let mut p1 = [0; 16];
    p1[0] = iat;
    p1[1] = rat;
    p1[2..9].copy_from_slice(&request);
    p1[9..].copy_from_slice(&response);
    for (a, b) in p1.iter_mut().zip(random) {
        *a ^= b;
    }
    let mut value = e(p1);
    for (a, b) in value[..6].iter_mut().zip(ra) {
        *a ^= b;
    }
    for (a, b) in value[6..12].iter_mut().zip(ia) {
        *a ^= b;
    }
    e(value)
}
fn s1(responder: [u8; 16], initiator: [u8; 16]) -> [u8; 16] {
    let mut value = [0; 16];
    value[..8].copy_from_slice(&initiator[..8]);
    value[8..].copy_from_slice(&responder[..8]);
    e(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn le<const N: usize>(hex: &str) -> [u8; N] {
        assert_eq!(hex.len(), N * 2);
        let mut out = [0; N];
        for (i, b) in out.iter_mut().rev().enumerate() {
            *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap();
        }
        out
    }
    #[test]
    fn core_c1_and_s1_vectors() {
        assert_eq!(
            c1(
                le("5783D52156AD6F0E6388274EC6702EE0"),
                le("07071000000101"),
                le("05000800000302"),
                1,
                0,
                le("A1A2A3A4A5A6"),
                le("B1B2B3B4B5B6")
            ),
            le("1E1E3FEF878988EAD2A74DC5BEF13B86")
        );
        assert_eq!(
            s1(
                le("000F0E0D0C0B0A091122334455667788"),
                le("010203040506070899AABBCCDDEEFF00")
            ),
            le("9a1fe1f0e8b0f49b5b4216ae796da062")
        );
    }
    fn ready(keys: u8) -> Pairing {
        let mut p = Pairing::new([1; 6], [2; 6], 0, [3; 16]);
        assert_eq!(p.request(), REQUEST);
        assert!(matches!(
            p.receive(&[2, 3, 0, 1, 16, 0, keys]).unwrap(),
            Action::Send(_)
        ));
        let random = [4; 16];
        let confirm = c1(random, REQUEST, p.response, 0, 0, [1; 6], [2; 6]);
        assert!(
            matches!(p.receive(&packet(3,&confirm)).unwrap(),Action::Send(v) if v == packet(4,&[3;16]))
        );
        assert!(
            matches!(p.receive(&packet(4,&random)).unwrap(),Action::Encrypt(k) if k == s1(random,[3;16]))
        );
        p
    }
    #[test]
    fn encrypted_key_distribution_is_ordered() {
        for keys in 0..=3 {
            let mut p = ready(keys);
            if keys == 0 {
                assert!(matches!(p.encrypted().unwrap(), Action::Complete));
                continue;
            }
            assert!(matches!(p.encrypted().unwrap(), Action::Wait));
            if keys & 1 != 0 {
                assert!(matches!(
                    p.receive(&packet(6, &[7; 16])).unwrap(),
                    Action::Wait
                ));
                let action = p.receive(&packet(7, &[0; 10])).unwrap();
                assert!(matches!(action, Action::Complete) == (keys == 1));
            }
            if keys & 2 != 0 {
                assert!(matches!(
                    p.receive(&packet(8, &[8; 16])).unwrap(),
                    Action::Wait
                ));
                assert!(matches!(
                    p.receive(&[9, 0, 2, 2, 2, 2, 2, 2]).unwrap(),
                    Action::Complete
                ));
            }
            assert!(p.receive(&[9, 0, 2, 2, 2, 2, 2, 2]).is_err());
        }
    }
    #[test]
    fn responder_flags_are_part_of_the_legacy_confirm() {
        for flags in [1, 5, 9, 13] {
            let response = [2, 4, 0, flags, 16, 0, 3];
            let mut p = Pairing::new([1; 6], [2; 6], 1, [3; 16]);
            let expected = c1([3; 16], REQUEST, response, 0, 1, [1; 6], [2; 6]);
            assert!(
                matches!(p.receive(&response).unwrap(), Action::Send(v) if v == packet(3, &expected))
            );
        }
    }

    #[test]
    fn unsupported_and_malformed_are_terminal() {
        for response in [
            vec![],
            vec![2, 3, 0, 0, 16, 0, 3],
            vec![2, 3, 0, 0x11, 16, 0, 3],
            vec![2, 3, 0, 1, 15, 0, 3],
            vec![2, 3, 0, 1, 16, 1, 3],
            vec![2, 3, 0, 1, 16, 0, 7],
        ] {
            let mut p = Pairing::new([1; 6], [2; 6], 0, [3; 16]);
            assert!(p.receive(&response).is_err());
            assert!(p.receive(&[2, 3, 0, 1, 16, 0, 3]).is_err());
        }
        let mut p = ready(3);
        assert!(p.receive(&packet(6, &[0; 16])).is_err());
        assert!(p.encrypted().is_err());
        let mut p = Pairing::new([1; 6], [2; 6], 0, [3; 16]);
        p.receive(&[2, 3, 0, 1, 16, 0, 0]).unwrap();
        p.receive(&packet(3, &[0; 16])).unwrap();
        assert!(p.receive(&packet(4, &[4; 16])).is_err());
        assert!(p.encrypted().is_err());
    }
}
