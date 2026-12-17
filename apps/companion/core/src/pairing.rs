//! The credentials never enter the event log, view model or serialized bridge.
//! Render an FM1 symbol directly into the shell's private grayscale buffer.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use qrcodegen::{QrCode, QrCodeEcc};

fn payload(name: &[u8], password: &[u8], key: &[u8; 32]) -> Result<String, i32> {
    if !(1..=32).contains(&name.len())
        || std::str::from_utf8(name).map_or(true, |s| {
            // Keep network names unambiguous on the camera's consent screen.
            s.chars()
                .any(|c| c.is_control() || matches!(c as u32, 0x2028..=0x202e | 0x2066..=0x2069))
        })
    {
        return Err(-1);
    }
    if !(8..=63).contains(&password.len()) || !password.iter().all(|b| (32..=126).contains(b)) {
        return Err(-2);
    }
    if key == &[0; 32] {
        return Err(-3);
    }
    let mut bytes = vec![name.len() as u8];
    bytes.extend_from_slice(name);
    bytes.push(password.len() as u8);
    bytes.extend_from_slice(password);
    bytes.extend_from_slice(key);
    Ok(format!("FM1:{}", URL_SAFE_NO_PAD.encode(bytes)))
}

pub(crate) fn render(
    name: &[u8],
    password: &[u8],
    key: &[u8; 32],
    out: &mut [u8],
) -> Result<i32, i32> {
    let qr =
        QrCode::encode_text(&payload(name, password, key)?, QrCodeEcc::Medium).map_err(|_| -3)?;
    let side = qr.size() + 8;
    let pixels = out.get_mut(..(side * side) as usize).ok_or(-3)?;
    for y in 0..side {
        for x in 0..side {
            pixels[(y * side + x) as usize] = if qr.get_module(x - 4, y - 4) { 0 } else { 255 };
        }
    }
    Ok(side)
}

/// # Safety
/// Inputs are readable for their specified lengths, secret for exactly 32 bytes.
/// Output is writable for capacity bytes and disjoint from the inputs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fm_pairing_qr(
    ssid: *const u8,
    ssid_len: usize,
    password: *const u8,
    password_len: usize,
    secret: *const [u8; 32],
    out: *mut u8,
    capacity: usize,
) -> i32 {
    if ssid.is_null() || ssid_len > 32 {
        return -1;
    }
    if password.is_null() || password_len > 63 {
        return -2;
    }
    if secret.is_null() || out.is_null() || capacity > isize::MAX as usize {
        return -3;
    }
    unsafe {
        render(
            std::slice::from_raw_parts(ssid, ssid_len),
            std::slice::from_raw_parts(password, password_len),
            &*secret,
            std::slice::from_raw_parts_mut(out, capacity),
        )
        .unwrap_or_else(|error| error)
    }
}

// Use a distinct receipt namespace even when PC AUTO SAVE has the same camera name.
pub(crate) fn identity(key: &[u8; 32]) -> String {
    use sha2::{Digest, Sha256};
    let hash = Sha256::new()
        .chain_update(b"FujiMod receipt scope")
        .chain_update(key)
        .finalize();
    format!(
        "{:032x}",
        u128::from_be_bytes(hash[..16].try_into().unwrap())
    )
}

/// # Safety
/// The secret and output are separate 32-byte buffers valid for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fm_pairing_identity(secret: *const [u8; 32], out: *mut [u8; 32]) -> bool {
    // SAFETY: input and output are supplied by the shell as specified above.
    let (Some(secret), Some(out)) = (unsafe { secret.as_ref() }, unsafe { out.as_mut() }) else {
        return false;
    };
    if secret == &[0; 32] {
        return false;
    }
    out.copy_from_slice(identity(secret).as_bytes());
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotspot_symbol_has_an_unpadded_binary_payload_and_quiet_zone() {
        let name = "Café".as_bytes();
        let pass = b"abc ~123";
        let key = [0xfb; 32];
        let text = payload(name, pass, &key).unwrap();
        assert!(!text.contains(['=', '+', '/']));
        let bytes = URL_SAFE_NO_PAD
            .decode(text.strip_prefix("FM1:").unwrap())
            .unwrap();
        assert_eq!(bytes[0], 5);
        assert_eq!(&bytes[1..6], name);
        assert_eq!(bytes[6], 8);
        assert_eq!(&bytes[7..15], pass);
        assert_eq!(&bytes[15..], &key);
        let mut out = [0; 128 * 128];
        let n = render(&[b'a'; 32], &[b'!'; 63], &key, &mut out).unwrap() as usize;
        assert!(out[..4 * n].iter().all(|&pixel| pixel == 255));
        assert_eq!(out[4 * n + 4], 0);
        assert!(out[(n - 4) * n..n * n].iter().all(|&pixel| pixel == 255));
        assert_eq!(render(name, pass, &key, &mut [0; 20]), Err(-3));
        assert_eq!(payload(&[b'x'; 33], pass, &key), Err(-1));
        assert_eq!(payload(b"bad\n", pass, &key), Err(-1));
        for hidden in [0x2028, 0x202e, 0x2066, 0x2069] {
            let ssid = format!("Phone{}123", char::from_u32(hidden).unwrap());
            assert_eq!(payload(ssid.as_bytes(), pass, &key), Err(-1));
        }
        assert_eq!(payload(name, b"short", &key), Err(-2));
        assert_eq!(payload(name, &[0; 8], &key), Err(-2));
        assert_eq!(payload(name, pass, &[0; 32]), Err(-3));
    }
}
