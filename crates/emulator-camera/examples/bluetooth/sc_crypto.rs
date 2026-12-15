//! Secure Connections cryptographic functions for the virtual-phone example.
//!
//! Bluetooth Core 5.4, Vol 3 Part H §§2.2.6–2.2.9 and Appendix D.2–D.5:
//! <https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-54/out/en/host/security-manager-specification.html>
//! All public arrays use SMP little-endian order. Addresses are six HCI address
//! octets followed by their type. IO capability is `[io, oob, auth]`.
//! Each field is independently reversed for the specification's CMAC stream.
use aes::Aes128;
use cmac::{Cmac, Mac};

fn reversed<const N: usize>(mut bytes: [u8; N]) -> [u8; N] {
    bytes.reverse();
    bytes
}

// This private helper accepts and returns AES/CMAC (big-endian) byte order.
fn cmac(key: [u8; 16], fields: &[&[u8]]) -> [u8; 16] {
    let mut mac = <Cmac<Aes128> as Mac>::new_from_slice(&key).expect("128-bit CMAC key");
    for field in fields {
        mac.update(field);
    }
    mac.finalize().into_bytes().into()
}

pub fn f4(u: [u8; 32], v: [u8; 32], x: [u8; 16], z: u8) -> [u8; 16] {
    reversed(cmac(reversed(x), &[&reversed(u), &reversed(v), &[z]]))
}

/// Returns `(MacKey, LTK)` in SMP/HCI little-endian order.
pub fn f5(
    w: [u8; 32],
    n1: [u8; 16],
    n2: [u8; 16],
    a1: [u8; 7],
    a2: [u8; 7],
) -> ([u8; 16], [u8; 16]) {
    let salt = [
        0x6c, 0x88, 0x83, 0x91, 0xaa, 0xf5, 0xa5, 0x38, 0x60, 0x37, 0x0b, 0xdb, 0x5a, 0x60, 0x83,
        0xbe,
    ];
    let t = cmac(salt, &[&reversed(w)]);
    let derive = |counter| {
        reversed(cmac(
            t,
            &[
                &[counter],
                b"btle",
                &reversed(n1),
                &reversed(n2),
                &reversed(a1),
                &reversed(a2),
                &[0x01, 0x00],
            ],
        ))
    };
    (derive(0), derive(1))
}

pub fn f6(
    w: [u8; 16],
    n1: [u8; 16],
    n2: [u8; 16],
    r: [u8; 16],
    io_cap: [u8; 3],
    a1: [u8; 7],
    a2: [u8; 7],
) -> [u8; 16] {
    reversed(cmac(
        reversed(w),
        &[
            &reversed(n1),
            &reversed(n2),
            &reversed(r),
            &reversed(io_cap),
            &reversed(a1),
            &reversed(a2),
        ],
    ))
}

/// Numeric comparison value. Render with six decimal digits, including zeros.
pub fn g2(u: [u8; 32], v: [u8; 32], x: [u8; 16], y: [u8; 16]) -> u32 {
    let result = cmac(reversed(x), &[&reversed(u), &reversed(v), &reversed(y)]);
    u32::from_be_bytes(result[12..].try_into().expect("CMAC low word")) % 1_000_000
}

#[cfg(test)]
mod tests {
    use super::*;

    // Appendix D prints integers most-significant octet first. Convert the
    // published values to this module's SMP-order API at the test boundary.
    fn le<const N: usize>(hex: &str) -> [u8; N] {
        assert_eq!(hex.len(), 2 * N);
        let mut bytes = [0; N];
        for (i, byte) in bytes.iter_mut().rev().enumerate() {
            *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap();
        }
        bytes
    }
    fn u() -> [u8; 32] {
        le("20b003d2f297be2c5e2c83a7e9f9a5b9eff49111acf4fddbcc0301480e359de6")
    }
    fn v() -> [u8; 32] {
        le("55188b3d32f6bb9a900afcfbeed4e72a59cb9ac2f19d7cfb6b4fdd49f47fc5fd")
    }
    fn n1() -> [u8; 16] {
        le("d5cb8454d177733effffb2ec712baeab")
    }
    fn n2() -> [u8; 16] {
        le("a6e8e7cc25a75f6e216583f7ff3dc4cf")
    }
    fn a1() -> [u8; 7] {
        le("0056123737bfce")
    }
    fn a2() -> [u8; 7] {
        le("00a713702dcfc1")
    }

    #[test]
    fn core_d2_f4() {
        assert_eq!(
            f4(u(), v(), n1(), 0),
            le("f2c916f107a9bd1cf1eda1bea974872d")
        );
    }
    #[test]
    fn core_d3_f5_both_keys() {
        let (mac, ltk) = f5(
            le("ec0234a357c8ad05341010a60a397d9b99796b13b4f866f1868d34f373bfa698"),
            n1(),
            n2(),
            a1(),
            a2(),
        );
        assert_eq!(mac, le("2965f176a1084a02fd3f6a20ce636e20"));
        assert_eq!(ltk, le("6986791169d7cd23980522b594750a38"));
    }
    #[test]
    fn core_d4_f6_and_field_conventions() {
        // Published IOcap 010102 means SMP [IO=02, OOB=01, AuthReq=01].
        assert_eq!(a1(), [0xce, 0xbf, 0x37, 0x37, 0x12, 0x56, 0]);
        assert_eq!(
            f6(
                le("2965f176a1084a02fd3f6a20ce636e20"),
                n1(),
                n2(),
                le("12a3343bb453bb5408da42d20c2d0fc8"),
                [2, 1, 1],
                a1(),
                a2()
            ),
            le("e3c473989cd0e8c5d26c0b09da958f61")
        );
    }
    #[test]
    fn core_d5_g2_decimal_digits() {
        assert_eq!(g2(u(), v(), n1(), n2()), 0x2f9ed5bau32 % 1_000_000);
        assert_eq!(g2(u(), v(), n1(), n2()), 938_554);
    }
}
