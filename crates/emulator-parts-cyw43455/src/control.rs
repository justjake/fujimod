//! Original, bounded BCDC control subset. No SDPCM or BDC data header here.
//!
//! Wire evidence (Linux v6.12, commit adc218676eef25575469234709c2d87185ca223a):
//! - <https://github.com/torvalds/linux/blob/adc218676eef25575469234709c2d87185ca223a/drivers/net/wireless/broadcom/brcm80211/brcmfmac/bcdc.c#L23-L38>
//! - <https://github.com/torvalds/linux/blob/adc218676eef25575469234709c2d87185ca223a/drivers/net/wireless/broadcom/brcm80211/brcmfmac/bcdc.c#L108-L140>
//! - <https://github.com/torvalds/linux/blob/adc218676eef25575469234709c2d87185ca223a/drivers/net/wireless/broadcom/brcm80211/brcmfmac/fwil.c#L216-L241>
//! - <https://github.com/torvalds/linux/blob/adc218676eef25575469234709c2d87185ca223a/drivers/net/wireless/broadcom/brcm80211/brcmfmac/common.c#L285-L288>
//!
//! Magic, command IDs and D11AC ioctl ABI version 2:
//! <https://android.googlesource.com/kernel/common/+/f02fac63308349b1dbde468adfd084fdb560eeae/drivers/net/wireless/bcmdhd/include/wlioctl.h>
//!
//! This model declares ioctl ABI 2. It does not claim a firmware build/version,
//! radio capabilities, association state or successful configuration writes.
const HEADER: usize = 16;
const MAX_BUFFER: usize = 8192;
const ID_MASK: u32 = 0xffff_0000;

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("validated BCDC header"))
}

/// Reply to GET_MAGIC, GET_VERSION or GET_VAR `cur_etheraddr` on interface zero.
/// All request IDs, including zero after wraparound, are echoed unchanged. This
/// stateless parser cannot detect replay or establish transaction ordering.
/// Requests use either Linux's shared input/output length or explicit upper
/// input/lower output lengths. The exact control payload must be supplied,
/// with transport padding removed. Unsupported requests fail without a reply.
pub fn reply(payload: &[u8], mac: [u8; 6]) -> Result<Vec<u8>, String> {
    if !(HEADER..=HEADER + MAX_BUFFER).contains(&payload.len()) {
        return Err("invalid BCDC control extent".into());
    }
    let command = word(payload, 0);
    let lengths = word(payload, 4);
    let flags = word(payload, 8);
    if flags & !ID_MASK != 0 || word(payload, 12) != 0 {
        return Err("unsupported BCDC interface, flags or request status".into());
    }
    let output_len = (lengths & 0xffff) as usize;
    let input_len = (lengths >> 16) as usize;
    let input_len = if input_len == 0 {
        output_len
    } else {
        input_len
    };
    if output_len > MAX_BUFFER || input_len > MAX_BUFFER || payload.len() - HEADER != input_len {
        return Err("invalid BCDC input/output lengths".into());
    }
    let input = &payload[HEADER..];
    // GET reuses the caller’s buffer. Only the iovar name is input here.
    let mut answer = [0u8; 6];
    let size = match command {
        0 | 1 => {
            if input.len() != 4 {
                return Err("invalid BCDC scalar query".into());
            }
            let value: u32 = if command == 0 { 0x14e4_6c77 } else { 2 };
            answer[..4].copy_from_slice(&value.to_le_bytes());
            4
        }
        262 => {
            let name = b"cur_etheraddr\0";
            if !input.starts_with(name) {
                return Err("unsupported BCDC iovar query".into());
            }
            if mac == [0; 6] || mac[0] & 1 != 0 {
                return Err("invalid declared unicast MAC address".into());
            }
            answer.copy_from_slice(&mac);
            6
        }
        _ => return Err("unsupported BCDC control command".into()),
    };
    if output_len < size {
        return Err("BCDC output buffer too small".into());
    }
    // Only fixed-size supported values allocate output, never the advertised cap.
    let mut response = Vec::with_capacity(HEADER + size);
    response.extend(command.to_le_bytes());
    response.extend((size as u32).to_le_bytes());
    response.extend(flags.to_le_bytes());
    response.extend(0u32.to_le_bytes());
    response.extend(&answer[..size]);
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    const MAC: [u8; 6] = [2, 3, 4, 5, 6, 7];
    fn request(command: u32, lengths: u32, flags: u32, input: &[u8]) -> Vec<u8> {
        let mut b = Vec::new();
        for n in [command, lengths, flags, 0] {
            b.extend(n.to_le_bytes());
        }
        b.extend(input);
        b
    }
    #[test]
    fn constants_and_request_ids_are_exact_little_endian() {
        for id in [0u16, 1, u16::MAX] {
            for (command, expected) in [(0, 0x14e4_6c77u32), (1, 2)] {
                let flags = u32::from(id) << 16;
                let output = reply(&request(command, 4, flags, &[0xa5; 4]), MAC).unwrap();
                assert_eq!(output, request(command, 4, flags, &expected.to_le_bytes()));
            }
        }
    }
    #[test]
    fn mac_query_accepts_linux_buffer_and_explicit_lengths() {
        let mut input = b"cur_etheraddr\0".to_vec();
        input.extend([0xa5; 6]);
        for lengths in [input.len() as u32, ((input.len() as u32) << 16) | 6] {
            let out = reply(&request(262, lengths, 0x1234_0000, &input), MAC).unwrap();
            assert_eq!(out, request(262, 6, 0x1234_0000, &MAC));
        }
    }
    #[test]
    fn malformed_flags_status_lengths_and_commands_refuse() {
        let valid = request(0, 4, 1 << 16, &[0; 4]);
        for len in 0..valid.len() {
            assert!(reply(&valid[..len], MAC).is_err());
        }
        for flags in [1, 2, 4, 0x1000, 0x8000] {
            assert!(reply(&request(0, 4, flags, &[0; 4]), MAC).is_err());
        }
        for lengths in [0, 3, 5, 8193, 0xffff_ffff, (5 << 16) | 4] {
            assert!(reply(&request(0, lengths, 0, &[0; 4]), MAC).is_err());
        }
        let mut bad = valid.clone();
        bad[12] = 1;
        assert!(reply(&bad, MAC).is_err());
        let mut extra = valid;
        extra.push(0);
        assert!(reply(&extra, MAC).is_err());
        for command in [2, 98, 263, u32::MAX] {
            assert!(reply(&request(command, 4, 0, &[0; 4]), MAC).is_err());
        }
        assert!(reply(&vec![0; HEADER + MAX_BUFFER + 1], MAC).is_err());
    }
    #[test]
    fn iovars_require_exact_name_termination_and_valid_mac() {
        for name in [
            b"cur_etheraddr".as_slice(),
            b"cur_etheraddrx\0",
            b"ver\0",
            b"cap\0",
        ] {
            assert!(reply(&request(262, name.len() as u32, 0, name), MAC).is_err());
        }
        let name = b"cur_etheraddr\0";
        for mac in [[0; 6], [0xff; 6], [1, 2, 3, 4, 5, 6]] {
            assert!(reply(&request(262, name.len() as u32, 0, name), mac).is_err());
        }
        assert!(reply(&request(262, ((name.len() as u32) << 16) | 5, 0, name), MAC).is_err());
    }
}
