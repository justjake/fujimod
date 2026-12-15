//! Dewhitened LE 1M packets: preamble, access address, PDU and CRC. Bytes
//! are in transmission order and each byte is transmitted least significant bit first.
//! Bluetooth Core 5.4 Vol 6 Part B §§2.1, 2.3, 2.4 and 3.1.1.
//! <https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-54/out/en/low-energy-controller/link-layer-specification.html>
use super::{ConnectionParameters, Controller, LinkEvent};

mod exchange;
pub(super) use exchange::ExchangeState;
pub use exchange::{Exchange, Reply};

const ADV_ADDRESS: u32 = 0x8e89_bed6;
const ADV_INIT: [u8; 3] = [0x55; 3];

/// Compute CRC-24/BLE over the PDU alone. Supply CRCInit in CONNECT_IND
/// octet order (least significant octet first), or `[0x55; 3]` for legacy
/// advertising. The returned octets are ready to append to the PDU.
pub fn crc24(crc_init: [u8; 3], pdu: &[u8]) -> [u8; 3] {
    let [a, b, c] = crc_init;
    let mut state = u32::from_le_bytes([a, b, c, 0]);
    for &byte in pdu {
        for bit in 0..8 {
            let feedback = ((state >> 23) ^ u32::from(byte >> bit)) & 1;
            state = (state << 1) & 0xff_ffff;
            if feedback != 0 {
                state ^= 0x00065b;
            }
        }
    }
    // The CRC register is transmitted from position 23 down to 0.
    let [_, high, mid, low] = state.to_be_bytes();
    [high.reverse_bits(), mid.reverse_bits(), low.reverse_bits()]
}

fn preamble(address: u32) -> u8 {
    if address & 1 == 0 { 0xaa } else { 0x55 }
}

fn framed(address: u32, init: [u8; 3], pdu: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(pdu.len() + 8);
    bytes.push(preamble(address));
    bytes.extend(address.to_le_bytes());
    bytes.extend_from_slice(pdu);
    bytes.extend(crc24(init, pdu));
    bytes
}

fn check_length(pdu: &[u8]) -> Result<(), String> {
    if pdu.len() < 2 || usize::from(pdu[1]) + 2 != pdu.len() {
        return Err("invalid LE PDU length".into());
    }
    Ok(())
}

/// Frame a legacy advertising-channel header and payload.
pub fn advertising(pdu: &[u8]) -> Result<Vec<u8>, String> {
    check_length(pdu)?;
    if pdu[1] > 37 {
        return Err("oversize legacy advertising PDU".into());
    }
    Ok(framed(ADV_ADDRESS, ADV_INIT, pdu))
}

/// Verify a dewhitened legacy advertising packet. An unrelated access
/// address or corrupt CRC delivers no PDU to the receiver.
pub fn advertising_pdu(bytes: &[u8]) -> Result<Option<&[u8]>, String> {
    let packet = Packet::parse(bytes)?;
    if packet.pdu[1] > 37 {
        return Err("oversize legacy advertising PDU".into());
    }
    Ok(
        (packet.address == ADV_ADDRESS && packet.crc == crc24(ADV_INIT, packet.pdu))
            .then_some(packet.pdu),
    )
}

fn check_data(pdu: &[u8]) -> Result<(), String> {
    check_length(pdu)?;
    let llid = pdu[0] & 3;
    if pdu[0] & 0x20 != 0 || llid == 0 || (pdu[1] == 0 && llid != 1) {
        return Err("unsupported or malformed LE data header".into());
    }
    Ok(())
}

/// Frame a data-channel PDU without a constant tone extension. If the link
/// is encrypted, the caller supplies ciphertext and any MIC as part of the PDU.
pub fn data(link: &ConnectionParameters, pdu: &[u8]) -> Result<Vec<u8>, String> {
    check_data(pdu)?;
    Ok(framed(link.access_address, link.crc_init, pdu))
}

struct Packet<'a> {
    address: u32,
    pdu: &'a [u8],
    crc: &'a [u8],
}

impl<'a> Packet<'a> {
    fn parse(bytes: &'a [u8]) -> Result<Self, String> {
        if bytes.len() < 10 {
            return Err("truncated LE 1M packet".into());
        }
        let address = u32::from_le_bytes(bytes[1..5].try_into().expect("four address octets"));
        if bytes[0] != preamble(address) {
            return Err("invalid LE 1M preamble".into());
        }
        let (pdu, crc) = bytes[5..].split_at(bytes.len() - 8);
        check_length(pdu)?;
        Ok(Self { address, pdu, crc })
    }
}

impl Controller {
    /// Receive a dewhitened legacy SCAN_REQ and frame the SCAN_RSP on the
    /// same channel. A malformed request cannot consume a reply opportunity.
    pub fn scan_request_packet_at(
        &mut self,
        elapsed_us: u64,
        channel: u8,
        bytes: &[u8],
    ) -> Result<Option<Vec<u8>>, String> {
        let Some(request) = advertising_pdu(bytes)? else {
            return Ok(None);
        };
        if request.len() != 14 || request[0] & 0x0f != 3 {
            return Err("expected legacy SCAN_REQ".into());
        }
        self.scan_request_at(elapsed_us, channel, request)
            .as_deref()
            .map(advertising)
            .transpose()
    }

    /// Verify a dewhitened LE 1M CONNECT_IND before accepting it at the
    /// current advertising opportunity. Returns H4 bytes for the host.
    pub fn connect_packet_at(
        &mut self,
        elapsed_us: u64,
        channel: u8,
        bytes: &[u8],
    ) -> Result<Vec<u8>, String> {
        let packet = Packet::parse(bytes)?;
        if packet.address != ADV_ADDRESS {
            return Ok(Vec::new());
        }
        if packet.pdu.len() != 36 || packet.pdu[0] & 0xf != 5 {
            return Err("expected legacy CONNECT_IND".into());
        }
        if packet.crc != crc24(ADV_INIT, packet.pdu) {
            self.take_request(elapsed_us, channel);
            return Ok(Vec::new());
        }
        self.connect_ind_at(elapsed_us, channel, packet.pdu)
    }

    /// Observe a dewhitened LE 1M data packet for link supervision. Time is
    /// the packet start in microseconds since advertising enable. This checks
    /// channel selection, access address and CRC. The caller still supplies
    /// L2CAP frames separately. No MIC verification or ACL delivery occurs.
    pub fn data_packet_at(
        &mut self,
        elapsed_us: u64,
        channel: u8,
        bytes: &[u8],
    ) -> Result<Vec<u8>, String> {
        let packet = Packet::parse(bytes)?;
        check_data(packet.pdu)?;
        let event = self.packet_event(elapsed_us, channel, &packet)?;
        self.link_event_at(elapsed_us, event)
    }

    fn packet_event(
        &self,
        elapsed_us: u64,
        channel: u8,
        packet: &Packet<'_>,
    ) -> Result<LinkEvent, String> {
        if channel >= 37 {
            return Err("invalid LE data channel".into());
        }
        let timer = self.supervision.ok_or("no timed LE link")?;
        let link = self
            .connection_parameters()
            .ok_or("missing LE link parameters")?;
        let expected = timer
            .event_index(link, elapsed_us)
            .and_then(|event| link.data_channel(event));
        Ok(
            if packet.address == link.access_address && expected == Some(channel) {
                LinkEvent::Packet {
                    crc_ok: packet.crc == crc24(link.crc_init, packet.pdu),
                }
            } else {
                LinkEvent::Poll
            },
        )
    }
}
