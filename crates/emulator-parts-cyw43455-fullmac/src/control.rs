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
//! The profiles declare ioctl ABI 2. The unassociated endpoint uses DHD
//! error responses and an emulator version string. The downloaded profile
//! tracks regulatory downloads independently for each station.
const HEADER: usize = 16;
const MAX_BUFFER: usize = 8192;
const ID_MASK: u32 = 0xffff_0000;

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("validated BCDC header"))
}

mod ap;
mod bands;
pub(crate) mod diagnostics;
pub mod events;
pub mod filter;
pub(crate) mod keys;
pub(crate) mod radio;
pub mod regulatory;
mod revision;
mod roam;
pub(crate) mod scan;
mod unassociated;
mod vendor;
pub use unassociated::{Firmware, validate_unassociated_reply};

const SET: u32 = 2;
const MAGIC: &[u8] = &0x14e4_6c77u32.to_le_bytes();
const VERSION: &[u8] = &2u32.to_le_bytes();

#[derive(Clone, Copy, PartialEq, Eq)]
enum Framing {
    StrictQuery,
    Dhd,
}

struct Request<'a> {
    command: u32,
    flags: u32,
    output_len: usize,
    input: &'a [u8],
}

impl<'a> Request<'a> {
    fn parse(payload: &'a [u8], framing: Framing) -> Result<Self, String> {
        if !(HEADER..=HEADER + MAX_BUFFER).contains(&payload.len()) {
            return Err("invalid BCDC control extent".into());
        }
        let command = word(payload, 0);
        let lengths = word(payload, 4);
        let flags = word(payload, 8);
        let mask = if framing == Framing::Dhd {
            ID_MASK | SET
        } else {
            ID_MASK
        };
        if flags & !mask != 0 || word(payload, 12) != 0 {
            return Err("unsupported BCDC interface, flags or request status".into());
        }
        let output_len = (lengths & 0xffff) as usize;
        let explicit = (lengths >> 16) as usize;
        let input_len = if explicit == 0 { output_len } else { explicit };
        let input = &payload[HEADER..];
        // DHD caps the entire CDC request at ETHER_MAX_LEN even when
        // advertising a larger shared response buffer. No arbitrary prefixes.
        let clipped = framing == Framing::Dhd
            && explicit == 0
            && flags & SET == 0
            && payload.len() == 1518
            && input_len > input.len();
        if output_len > MAX_BUFFER
            || input_len > MAX_BUFFER
            || (input.len() != input_len && !clipped)
        {
            return Err("invalid BCDC input/output lengths".into());
        }
        Ok(Self {
            command,
            flags,
            output_len,
            input,
        })
    }

    fn name(&self) -> Result<&[u8], String> {
        let end = self
            .input
            .iter()
            .position(|&b| b == 0)
            .filter(|&n| n != 0)
            .ok_or("invalid BCDC iovar name")?;
        Ok(&self.input[..end])
    }

    fn encode(&self, status: i32, length: usize, data: &[u8]) -> Vec<u8> {
        let mut response = Vec::with_capacity(HEADER + data.len());
        response.extend(self.command.to_le_bytes());
        response.extend((length as u32).to_le_bytes());
        response.extend((self.flags | u32::from(status != 0)).to_le_bytes());
        response.extend(status.to_le_bytes());
        response.extend(data);
        response
    }
}

fn check_mac(mac: [u8; 6]) -> Result<(), String> {
    if mac == [0; 6] || mac[0] & 1 != 0 {
        return Err("invalid declared unicast MAC address".into());
    }
    Ok(())
}

/// Reply to GET_MAGIC, GET_VERSION or GET_VAR `cur_etheraddr` on interface zero.
/// All request IDs, including zero after wraparound, are echoed unchanged. This
/// stateless parser cannot detect replay or establish transaction ordering.
/// Requests use either Linux's shared input/output length or explicit upper
/// input/lower output lengths. The exact control payload must be supplied,
/// with transport padding removed. Unsupported requests fail without a reply.
pub fn reply(payload: &[u8], mac: [u8; 6]) -> Result<Vec<u8>, String> {
    let request = Request::parse(payload, Framing::StrictQuery)?;
    let answer = match request.command {
        0 | 1 if request.input.len() != 4 => return Err("invalid BCDC scalar query".into()),
        0 => MAGIC,
        1 => VERSION,
        262 if request.name()? == b"cur_etheraddr" => {
            check_mac(mac)?;
            &mac
        }
        _ => return Err("unsupported BCDC control command".into()),
    };
    if request.output_len < answer.len() {
        return Err("BCDC output buffer too small".into());
    }
    Ok(request.encode(0, answer.len(), answer))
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
