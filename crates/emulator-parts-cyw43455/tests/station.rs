//! Complete F2 transfers with a synthetic station host and the normal SDK virtual PC.
use fujimod_emulator_parts_cyw43455::{backplane::Backplane, sdio::Sdio};
use fujimod_emulator_parts_cyw43455_fullmac::station::Station;
use fujimod_emulator_parts_cyw43455_wire::{self as wire, Channel, SdpcmHeader};
use fujimod_emulator_parts_wifi_network::virtual_network::{ipv4, ipv4_frame, udp_frame};
use smoltcp::wire::{IpProtocol, Ipv4Packet, TcpPacket};

mod common;
use common::{CAMERA_IP, MAC, PC, PC_IP, ap};

fn frame(seq: u8, channel: Channel, payload: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0u8; (12 + payload.len()).next_multiple_of(4)];
    wire::encode_sdpcm(
        SdpcmHeader {
            sequence: seq,
            channel,
            next_length_units: 0,
            flow_control: 0,
            transmit_window: 0,
        },
        &[],
        payload,
        &mut bytes,
    )
    .unwrap();
    bytes
}

fn data(seq: u8, ethernet: &[u8]) -> Vec<u8> {
    let mut p = vec![0x20, 0, 0, 0];
    p.extend(ethernet);
    frame(seq, Channel::Data, &p)
}

fn tcp(seq: u32, ack: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0; 20 + payload.len()];
    let mut t = TcpPacket::new_unchecked(&mut bytes[..]);
    t.set_src_port(9432);
    t.set_dst_port(51542);
    t.set_seq_number(smoltcp::wire::TcpSeqNumber(seq as i32));
    t.set_header_len(20);
    t.set_window_len(4096);
    t.set_syn(ack == 0);
    t.set_ack(ack != 0);
    t.set_ack_number(smoltcp::wire::TcpSeqNumber(ack as i32));
    t.payload_mut().copy_from_slice(payload);
    t.fill_checksum(&ipv4(CAMERA_IP), &ipv4(PC_IP));
    ipv4_frame(&MAC, PC, CAMERA_IP, PC_IP, IpProtocol::Tcp, &bytes)
}

const FIFO: u32 = (2 << 28) | (0x8000 << 9);

fn transmit(s: &mut Sdio, mut packet: Vec<u8>, now: u64) {
    let arg = (1 << 31) | FIFO | packet.len() as u32;
    s.extended(arg, &mut packet, now).unwrap();
}

fn reply(station: &mut Sdio, seq: u8, now: u64) -> TcpPacket<Vec<u8>> {
    assert!(station.irq());
    let mut bytes = [0; 512];
    station.extended(FIFO | 12, &mut bytes[..12], now).unwrap();
    assert!(station.irq());
    station.extended(FIFO | 500, &mut bytes[12..], now).unwrap();
    let (frame, len) = wire::decode_sdpcm(&bytes).unwrap().unwrap();
    assert_eq!(
        (frame.header.sequence, frame.header.channel),
        (seq, Channel::Data)
    );
    assert!(bytes[len..].iter().all(|&v| v == 0));
    let eth = wire::decode_bdc(frame.payload).unwrap().ethernet;
    assert_eq!(&eth[..6], &MAC);
    let ip = Ipv4Packet::new_checked(&eth[14..]).unwrap();
    assert!(ip.verify_checksum());
    let tcp = TcpPacket::new_checked(ip.payload().to_vec()).unwrap();
    assert!(tcp.verify_checksum(&ipv4(PC_IP), &ipv4(CAMERA_IP)));
    tcp
}

#[test]
fn discover_and_register_through_the_station_fifo() {
    let mut s = Sdio::new(
        Backplane::new(0, 4096).unwrap(),
        Station::associated(MAC, ap()).unwrap(),
        0x8000,
        Default::default(),
    )
    .unwrap();
    // Enable functions 1 and 2 and unmask the F1 interrupt.
    s.direct(0x8000_0406).unwrap();
    s.direct(0x8000_0803).unwrap();
    let discover = b"DISCOVER * HTTP/1.1\r\nMX:3\r\nHOST:192.168.4.255:$\r\nDSCADDR:192.168.4.100\r\nSERVICE:PCAUTOSAVE/1.0\r\n";
    let udp = udp_frame(
        &[255; 6],
        &MAC,
        CAMERA_IP,
        [192, 168, 4, 255],
        52491,
        51542,
        discover,
    );
    transmit(&mut s, data(0, &udp), 0);
    let mut buf = [0xff; 64];
    s.extended(FIFO | 64, &mut buf, 0).unwrap();
    let (credit, len) = wire::decode_sdpcm(&buf).unwrap().unwrap();
    assert_eq!((len, credit.header.transmit_window), (12, 9));
    let first = s.next_poll_ms().unwrap();
    s.poll(first).unwrap();
    s.poll(first + 99).unwrap();
    assert!(!s.irq());
    s.poll(first + 100).unwrap();
    let notify = reply(&mut s, 1, first + 100);
    assert!(notify.syn() && !notify.ack());
    assert_eq!(notify.dst_port(), 51540);

    transmit(&mut s, data(1, &tcp(1000, 0, &[])), 200);
    let syn_ack = reply(&mut s, 2, 200);
    assert!(syn_ack.syn() && syn_ack.ack());
    let ack = (syn_ack.seq_number().0 as u32).wrapping_add(1);
    let register = b"REGISTER * HTTP/1.1\r\nHOST:192.168.4.10:51542\r\nDSCNAME:FUJIFILM-X100T\r\nDSCMODEL:X100T\r\n";
    transmit(&mut s, data(2, &tcp(1001, ack, register)), 300);
    assert!(reply(&mut s, 3, 300).ack());
    assert_eq!(
        TcpPacket::new_checked(reply(&mut s, 4, 300).into_inner().as_slice())
            .unwrap()
            .payload(),
        b"HTTP/1.1 200 OK\r\nFOLDER: guest\r\nServiceName: PCAUTOSAVE/1.0\r\n"
    );
    assert!(reply(&mut s, 5, 300).fin());
    assert!(!s.irq());
    assert_eq!(s.dropped(), 0);
}

fn version(seq: u8) -> Vec<u8> {
    frame(
        seq,
        Channel::Control,
        &[1, 0, 0, 0, 4, 0, 0, 0, 0, 0, seq, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    )
}

#[test]
fn partial_read_preserves_credit_and_sequence_wraps() {
    let mut s = Station::associated(MAC, ap()).unwrap();
    for i in 0..8 {
        s.write(&version(i), 0).unwrap();
    }
    let mut out = [0; 64];
    s.read(&mut out[..11]).unwrap();
    assert!(s.write(&version(8), 0).is_err());
    s.read(&mut out[11..]).unwrap();
    for i in 1..=260 {
        s.write(&version((i + 7) as u8), 0).unwrap();
        s.read(&mut out).unwrap();
        let (f, n) = wire::decode_sdpcm(&out).unwrap().unwrap();
        assert_eq!(n, 32);
        assert_eq!(f.header.sequence, i as u8);
        assert_eq!(f.payload[10], i as u8);
        assert_eq!(f.payload[16..], [2, 0, 0, 0]);
    }
}

#[test]
fn rejected_frames_do_not_advance_time_or_sequence() {
    let mut a = ap();
    a.wpa2_passphrase = Some("test password".into());
    assert!(Station::associated(MAC, a).is_err());
    assert!(Station::associated(PC, ap()).is_err());
    let mut s = Station::associated(MAC, ap()).unwrap();
    let mut bad = version(0);
    bad[12] = 99;
    for bytes in [
        bad,
        version(1),
        data(0, &[0xff; 14]),
        frame(0, Channel::Event, &[]),
    ] {
        assert!(s.write(&bytes, 3).is_err());
        assert!(!s.pending());
    }
    let mut empty = [255; 16];
    s.read(&mut empty).unwrap();
    assert_eq!(empty, [0; 16]);
    s.write(&version(0), 2).unwrap();
    assert!(s.poll(1).is_err());
    assert!(s.write(&version(1), 1).is_err());
    s.write(&version(1), 2).unwrap();
}

#[test]
fn unassociated_ethernet_returns_only_a_credit_and_tracks_loss() {
    let mut station = Station::unassociated(MAC).unwrap();
    let mut bytes = tcp(1234, 0, &[]);
    bytes[6..12].copy_from_slice(&PC);
    let saved = station.checkpoint().unwrap();
    assert!(station.write(&data(0, &bytes), 1).is_err());
    assert_eq!(station.checkpoint().unwrap(), saved);
    bytes[6..12].copy_from_slice(&MAC);
    station.write(&data(0, &bytes), 1).unwrap();
    let mut copy = Station::unassociated(MAC).unwrap();
    copy.restore_checkpoint(&station.checkpoint().unwrap())
        .unwrap();
    assert_eq!(copy.dropped(), 1);
    let mut packet = [0; 128];
    copy.read(&mut packet).unwrap();
    let (reply, used) = wire::decode_sdpcm(&packet).unwrap().unwrap();
    assert_eq!(reply.header.channel, Channel::Data);
    assert_eq!(reply.header.transmit_window, 9);
    assert_eq!(used, 12);
    assert!(reply.payload.is_empty());
    assert!(!copy.pending());
    copy.write(&version(1), 2).unwrap();
}
