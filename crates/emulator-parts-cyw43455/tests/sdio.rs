//! Raw SDIO command arguments exercised without camera firmware or hardware.
mod common;
use common::{MAC, ap};
use fujimod_emulator_parts_cyw43455::{
    backplane::Backplane,
    sdio::{
        CommandPort, Sdio,
        cis::{FullSpeed, Function},
    },
};
use fujimod_emulator_parts_cyw43455_fullmac::station::Station;
use fujimod_emulator_parts_cyw43455_wire::{self as wire, Channel, SdpcmHeader};
use std::collections::BTreeMap;

const FIFO: u32 = 0x8000;
fn device() -> Sdio {
    Sdio::new(
        Backplane::new(0x12348000, 0x10000).unwrap(),
        Station::associated(MAC, ap()).unwrap(),
        FIFO,
        BTreeMap::from([(0x1000, 0x20), (0x1001, 0x04)]),
    )
    .unwrap()
}
fn cmd52(write: bool, function: u32, address: u32, value: u8) -> u32 {
    (u32::from(write) << 31) | (function << 28) | (address << 9) | u32::from(value)
}
fn cmd53(
    write: bool,
    function: u32,
    increment: bool,
    block: bool,
    address: u32,
    count: u32,
) -> u32 {
    (u32::from(write) << 31)
        | (function << 28)
        | (u32::from(block) << 27)
        | (u32::from(increment) << 26)
        | (address << 9)
        | count
}
fn get(s: &mut Sdio, f: u32, a: u32) -> u8 {
    s.direct(cmd52(false, f, a, 0)).unwrap()
}
fn put(s: &mut Sdio, f: u32, a: u32, value: u8) {
    s.direct(cmd52(true, f, a, value)).unwrap();
}
fn version() -> Vec<u8> {
    let mut out = vec![0; 32];
    wire::encode_sdpcm(
        SdpcmHeader {
            sequence: 0,
            channel: Channel::Control,
            next_length_units: 0,
            flow_control: 0,
            transmit_window: 0,
        },
        &[],
        &[1, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        &mut out,
    )
    .unwrap();
    out
}

#[test]
fn function_enable_and_ram_round_trip() {
    let mut s = device();
    assert_eq!(get(&mut s, 0, 2), 0);
    assert_eq!(get(&mut s, 0, 3), 0);
    assert!(s.direct(cmd52(true, 1, 0x1000a, 0x80)).is_err());
    put(&mut s, 0, 2, 6);
    assert_eq!(get(&mut s, 0, 3) & 6, 6);
    for (a, v) in [(0x1000a, 0x80), (0x1000b, 0x34), (0x1000c, 0x12)] {
        put(&mut s, 1, a, v);
        assert_eq!(get(&mut s, 1, a), v);
    }
    let mut bytes = [1, 2, 3, 4];
    s.extended(cmd53(true, 1, true, false, 0x8000, 4), &mut bytes, 0)
        .unwrap();
    bytes.fill(0);
    s.extended(cmd53(false, 1, true, false, 0x8000, 4), &mut bytes, 0)
        .unwrap();
    assert_eq!(bytes, [1, 2, 3, 4]);
    put(&mut s, 0, 2, 0);
    assert!(
        s.extended(cmd53(false, 1, true, false, 0x8000, 4), &mut bytes, 0)
            .is_err()
    );
}

#[test]
fn fifo_reply_partial_reads_and_interrupt_masks() {
    let mut s = device();
    let mut request = version();
    assert!(
        s.extended(cmd53(true, 2, false, false, FIFO, 32), &mut request, 0)
            .is_err()
    );
    put(&mut s, 0, 2, 6);
    s.extended(cmd53(true, 2, false, false, FIFO, 32), &mut request, 0)
        .unwrap();
    assert!(!s.irq());
    assert_eq!(get(&mut s, 0, 5), 2);
    put(&mut s, 0, 4, 2); // Master disabled.
    assert!(!s.irq());
    put(&mut s, 0, 4, 5); // F2 alone cannot dispatch the WLAN interrupt.
    assert!(!s.irq());
    put(&mut s, 0, 4, 3);
    assert!(s.irq());
    let mut response = [0; 32];
    s.extended(
        cmd53(false, 2, false, false, FIFO, 11),
        &mut response[..11],
        0,
    )
    .unwrap();
    assert!(s.irq());
    s.extended(
        cmd53(false, 2, false, false, FIFO, 21),
        &mut response[11..],
        0,
    )
    .unwrap();
    assert!(!s.irq());
    assert_eq!(get(&mut s, 0, 5), 0);
    let (frame, len) = wire::decode_sdpcm(&response).unwrap().unwrap();
    assert_eq!(len, 32);
    assert_eq!(frame.header.channel, Channel::Control);
    assert_eq!(frame.header.sequence, 0);
    assert_eq!(frame.header.transmit_window, 9);
    assert_eq!(&frame.payload[16..], &[2, 0, 0, 0]);
}

#[test]
fn optional_cis_fill_is_read_only_and_bound_to_the_declared_rom() {
    let mut s = device().with_cis_fill(0xff);
    assert_eq!(get(&mut s, 0, 0x1000), 0x20);
    assert_eq!(get(&mut s, 0, 0x1002), 0xff);
    assert_eq!(get(&mut s, 0, 0x17fff), 0xff);
    for address in [0xfff, 0x18000] {
        assert!(s.direct(cmd52(false, 0, address, 0)).is_err());
    }
    assert!(s.direct(cmd52(true, 0, 0x1011, 0)).is_err());
    let saved = s.checkpoint().unwrap();
    assert!(device().restore_checkpoint(&saved).is_err());
    assert!(
        device()
            .with_cis_fill(0)
            .restore_checkpoint(&saved)
            .is_err()
    );
    let mut copy = device().with_cis_fill(0xff);
    copy.restore_checkpoint(&saved).unwrap();
    assert_eq!(get(&mut copy, 0, 0x1011), 0xff);
}

#[test]
fn cis_is_read_only_and_invalid_commands_do_not_write() {
    let mut s = device();
    assert_eq!(get(&mut s, 0, 0x1000), 0x20);
    assert!(s.direct(cmd52(true, 0, 0x1000, 0xff)).is_err());
    assert_eq!(get(&mut s, 0, 0x1000), 0x20);
    assert!(s.direct(cmd52(false, 0, 0x1002, 0)).is_err());
    assert!(s.direct(cmd52(false, 3, 0, 0)).is_err());
    assert!(s.direct(cmd52(true, 0, 3, 6)).is_err());
    put(&mut s, 0, 2, 6);
    let mut bytes = [0xaa; 4];
    for arg in [
        cmd53(true, 1, false, false, 0x8000, 4),
        cmd53(false, 2, true, false, FIFO, 4),
        cmd53(true, 2, false, false, FIFO + 1, 4),
        cmd53(true, 1, true, false, 0x8000, 3),
        cmd53(true, 1, true, true, 0x8000, 1),
    ] {
        assert!(s.extended(arg, &mut bytes, 0).is_err());
        assert_eq!(bytes, [0xaa; 4]);
    }
    assert!(!s.irq());
}

#[test]
fn explicit_function_block_sizes() {
    let mut s = device();
    put(&mut s, 0, 2, 6);
    assert_eq!(get(&mut s, 0, 0x110), 0);
    assert_eq!(get(&mut s, 0, 0x210), 0);
    for (a, v) in [(0x1000a, 0x80), (0x1000b, 0x34), (0x1000c, 0x12)] {
        put(&mut s, 1, a, v);
    }
    // A partial two-byte update may temporarily exceed the limit. Reject
    // such a size at transfer time even when the host length agrees.
    put(&mut s, 0, 0x110, 65);
    assert!(
        s.extended(cmd53(false, 1, true, true, 0x8000, 1), &mut [0; 65], 0)
            .is_err()
    );
    put(&mut s, 0, 0x110, 64);
    assert_eq!(get(&mut s, 0, 0x110), 64);
    put(&mut s, 0, 0x211, 2);
    assert_eq!(get(&mut s, 0, 0x211), 2);
    put(&mut s, 0, 0x210, 1);
    assert!(
        s.extended(cmd53(false, 2, false, true, FIFO, 1), &mut [0; 513], 0)
            .is_err()
    );
    put(&mut s, 0, 0x210, 0);
    assert_eq!(get(&mut s, 0, 0x210), 0);
    let mut bytes = [0x55; 64];
    s.extended(cmd53(true, 1, true, true, 0x8000, 1), &mut bytes, 0)
        .unwrap();
    bytes.fill(0);
    s.extended(cmd53(false, 1, true, true, 0x8000, 1), &mut bytes, 0)
        .unwrap();
    assert_eq!(bytes, [0x55; 64]);
    let mut fifo = [0xaa; 512];
    s.extended(cmd53(false, 2, false, true, FIFO, 1), &mut fifo, 0)
        .unwrap();
    assert_eq!(fifo, [0; 512]);
}

#[test]
fn durable_checkpoint_resumes_partial_fifo_without_replaying_request() {
    let mut original = device();
    put(&mut original, 0, 2, 6);
    put(&mut original, 0, 4, 3);
    let mut request = version();
    original
        .extended(cmd53(true, 2, false, false, FIFO, 32), &mut request, 17)
        .unwrap();
    let mut prefix = [0; 11];
    original
        .extended(cmd53(false, 2, false, false, FIFO, 11), &mut prefix, 17)
        .unwrap();
    let saved = original.checkpoint().unwrap();
    let mut restored = device();
    restored.restore_checkpoint(&saved).unwrap();
    assert!(restored.irq());
    assert_eq!(restored.checkpoint().unwrap(), saved);
    assert!(restored.poll(16).is_err());
    let mut a = [0; 21];
    let mut b = [0; 21];
    original
        .extended(cmd53(false, 2, false, false, FIFO, 21), &mut a, 17)
        .unwrap();
    restored
        .extended(cmd53(false, 2, false, false, FIFO, 21), &mut b, 17)
        .unwrap();
    assert_eq!(a, b);
    assert!(!restored.irq());
    assert_eq!(
        original.checkpoint().unwrap(),
        restored.checkpoint().unwrap()
    );
    let mut response = prefix.to_vec();
    response.extend(b);
    let (frame, _) = wire::decode_sdpcm(&response).unwrap().unwrap();
    assert_eq!(frame.header.transmit_window, 9);
    assert_eq!(&frame.payload[16..], &[2, 0, 0, 0]);
}

#[test]
fn checkpoint_rejects_changed_constructor_and_attachments_atomically() {
    let saved = device().checkpoint().unwrap();
    let mut ap_changed = ap();
    ap_changed.ssid = "Different".into();
    let mut other = Sdio::new(
        Backplane::new(0x12348000, 0x10000).unwrap(),
        Station::associated(MAC, ap_changed).unwrap(),
        FIFO,
        BTreeMap::from([(0x1000, 0x20), (0x1001, 0x04)]),
    )
    .unwrap();
    let before = other.checkpoint().unwrap();
    assert!(other.restore_checkpoint(&saved).is_err());
    assert_eq!(other.checkpoint().unwrap(), before);
    let mut same = device();
    assert!(
        same.restore_checkpoint(&saved.clone().with_children(vec![saved.clone()]))
            .is_err()
    );
    assert_eq!(same.checkpoint().unwrap(), saved);
}

fn direct(
    port: &mut CommandPort,
    write: bool,
    f: u32,
    address: u32,
    value: u8,
) -> Result<u32, String> {
    port.complete(
        if write { 0x341a_0000 } else { 0x341a_0010 },
        cmd52(write, f, address, value),
        0,
        0,
        &mut [],
        0,
    )?
    .ok_or_else(|| "missing CMD52 response".into())
}

fn selected_port() -> CommandPort {
    let mut port = CommandPort::new(device(), 0x20_0000, 0x1234).unwrap();
    select(&mut port);
    port
}

fn select(port: &mut CommandPort) {
    assert!(direct(port, true, 0, 2, 6).is_err());
    assert!(port.complete(0x031a_0000, 0, 0, 0, &mut [], 0).is_err());
    assert_eq!(
        port.complete(0x0502_0000, 0, 0, 0, &mut [], 0).unwrap(),
        Some(0x2020_0000)
    );
    assert_eq!(
        port.complete(0x0502_0000, 0x20_0000, 0, 0, &mut [], 0)
            .unwrap(),
        Some(0xa020_0000)
    );
    assert_eq!(
        port.complete(0x031a_0000, 0, 0, 0, &mut [], 0).unwrap(),
        Some(0x1234_0000)
    );
    assert!(
        port.complete(0x071b_0000, 0x1235_0000, 0, 0, &mut [], 0)
            .is_err()
    );
    port.complete(0x071b_0000, 0x1234_0000, 0, 0, &mut [], 0)
        .unwrap();
}

#[test]
fn command_port_selection_ram_fifo_and_refused_reads() {
    let mut port = selected_port();
    direct(&mut port, true, 0, 2, 6).unwrap();
    direct(&mut port, true, 0, 4, 3).unwrap();
    for (a, v) in [(0x1000a, 0x80), (0x1000b, 0x34), (0x1000c, 0x12)] {
        direct(&mut port, true, 1, a, v).unwrap();
    }
    direct(&mut port, true, 0, 0x110, 64).unwrap();
    let mut ram = [0x77; 64];
    port.complete(
        0x353a_0023,
        cmd53(true, 1, true, true, 0x8000, 1),
        64,
        1,
        &mut ram,
        0,
    )
    .unwrap();
    ram.fill(0);
    port.complete(
        0x353a_0033,
        cmd53(false, 1, true, true, 0x8000, 1),
        64,
        1,
        &mut ram,
        0,
    )
    .unwrap();
    assert_eq!(ram, [0x77; 64]);
    let mut request = version();
    port.complete(
        0x353a_0001,
        cmd53(true, 2, false, false, FIFO, 32),
        32,
        0,
        &mut request,
        7,
    )
    .unwrap();
    assert!(port.irq());
    let read = cmd53(false, 2, false, false, FIFO, 32);
    let mut response = [0xaa; 32];
    for (word, size, count) in [
        (0x353a_0001, 32, 0),
        (0x353a_0011, 31, 0),
        (0x353a_0011, 32, 2),
    ] {
        assert!(
            port.complete(word, read, size, count, &mut response, 7)
                .is_err()
        );
        assert_eq!(response, [0xaa; 32]);
        assert!(port.irq());
    }
    assert!(
        port.complete(0x353a_0011, read, 32, 0, &mut response[..31], 7)
            .is_err()
    );
    assert_eq!(response, [0xaa; 32]);
    port.complete(0x071b_0000, 0, 0, 0, &mut [], 7).unwrap();
    assert!(
        port.complete(0x353a_0011, read, 32, 0, &mut response, 7)
            .is_err()
    );
    assert!(port.irq());
    port.complete(0x071b_0000, 0x1234_0000, 0, 0, &mut [], 7)
        .unwrap();
    port.complete(0x353a_0011, read, 32, 0, &mut response, 7)
        .unwrap();
    let (frame, _) = wire::decode_sdpcm(&response).unwrap().unwrap();
    assert_eq!(frame.header.transmit_window, 9);
    assert_eq!(&frame.payload[16..], &[2, 0, 0, 0]);
    assert!(!port.irq());
    assert!(CommandPort::new(device(), 0, 1).is_err());
    assert!(CommandPort::new(device(), 0x20_0000, 0).is_err());
}

#[test]
fn linux_single_block_sdma_and_command_only_register_reuse() {
    let mut port = selected_port();
    let read = cmd52(false, 0, 2, 0);
    let enable = cmd52(true, 0, 2, 6);
    // Reads start with a cleared transfer register. Auto CMD or an actual
    // data phase on CMD52 must fail before enabling either function.
    for word in [0x341a_0004, 0x341a_0008, 0x341a_0040, 0x343a_0000] {
        assert!(port.complete(word, enable, 0, 0, &mut [], 0).is_err());
    }
    assert_eq!(
        port.complete(0x341a_0000, read, 0, 0, &mut [], 0).unwrap(),
        Some(0)
    );
    port.complete(0x341a_0000, enable, 0, 0, &mut [], 0)
        .unwrap();
    for (a, v) in [(0x1000a, 0x80), (0x1000b, 0x34), (0x1000c, 0x12)] {
        direct(&mut port, true, 1, a, v).unwrap();
    }
    direct(&mut port, true, 0, 0x110, 64).unwrap();
    let mut data = [0x5e; 64];
    port.complete(
        0x353a_0001,
        cmd53(true, 1, true, true, 0x8000, 1),
        64,
        1,
        &mut data,
        0,
    )
    .unwrap();
    data.fill(0);
    port.complete(
        0x353a_0011,
        cmd53(false, 1, true, false, 0x8000, 64),
        64,
        1,
        &mut data,
        0,
    )
    .unwrap();
    assert_eq!(data, [0x5e; 64]);
    // The previous read leaves DMA and READ set even on a direct write.
    port.complete(0x341a_0011, cmd52(true, 0, 2, 2), 64, 1, &mut [], 0)
        .unwrap();
    assert_eq!(
        port.complete(0x341a_0033, read, 64, 2, &mut [], 0).unwrap(),
        Some(2)
    );
    port.complete(0x071b_0011, 0, 64, 1, &mut [], 0).unwrap();
    assert!(port.complete(0x341a_0011, read, 64, 1, &mut [], 0).is_err());
}

#[test]
fn port_checkpoint_resumes_selection_and_an_unread_reply_atomically() {
    let mut port = selected_port();
    direct(&mut port, true, 0, 2, 6).unwrap();
    direct(&mut port, true, 0, 4, 3).unwrap();
    port.complete(
        0x353a_0001,
        cmd53(true, 2, false, false, FIFO, 32),
        32,
        1,
        &mut version(),
        7,
    )
    .unwrap();
    let transfer = port.checkpoint().unwrap();
    assert!(direct(&mut port, true, 0, 6, 8).is_err());
    assert_eq!(port.checkpoint().unwrap(), transfer);
    port.complete(0x071b_0000, 0, 0, 0, &mut [], 7).unwrap();
    let standby = port.checkpoint().unwrap();

    let mut resumed = CommandPort::new(device(), 0x20_0000, 0x1234).unwrap();
    resumed.validate_checkpoint(&standby).unwrap();
    resumed.restore_checkpoint(&standby).unwrap();
    assert!(resumed.irq());
    assert!(direct(&mut resumed, false, 0, 2, 0).is_err());
    resumed
        .complete(0x071b_0000, 0x1234_0000, 0, 0, &mut [], 7)
        .unwrap();
    assert_eq!(resumed.checkpoint().unwrap(), transfer);

    for invalid in [
        CommandPort::new(device(), 0x10_0000, 0x1234)
            .unwrap()
            .checkpoint()
            .unwrap(),
        CommandPort::new(device(), 0x20_0000, 1)
            .unwrap()
            .checkpoint()
            .unwrap(),
        standby.clone().with_children(vec![]),
        standby.clone().with_children(vec![transfer.clone()]),
        standby
            .clone()
            .with_blobs(vec![std::sync::Arc::from([42u8])]),
    ] {
        assert!(resumed.validate_checkpoint(&invalid).is_err());
        assert!(resumed.restore_checkpoint(&invalid).is_err());
        assert_eq!(resumed.checkpoint().unwrap(), transfer);
    }
    port.restore_checkpoint(&transfer).unwrap();
    for p in [&mut port, &mut resumed] {
        let mut reply = [0; 32];
        p.complete(
            0x353a_0011,
            cmd53(false, 2, false, false, FIFO, 32),
            32,
            1,
            &mut reply,
            7,
        )
        .unwrap();
        assert_eq!(
            wire::decode_sdpcm(&reply).unwrap().unwrap().0.payload[16..],
            [2, 0, 0, 0]
        );
        assert!(!p.irq());
    }
    assert_eq!(port.checkpoint().unwrap(), resumed.checkpoint().unwrap());
}

#[test]
fn linux_clock_request_poll_force_and_read_only_status() {
    let mut s = device();
    let clock = 0x1000e;
    assert!(s.direct(cmd52(false, 1, clock, 0)).is_err());
    put(&mut s, 0, 2, 2);
    assert_eq!(get(&mut s, 1, clock), 0);
    // brcmf_sdio_buscoreprep: disable hardware requests and request ALP.
    put(&mut s, 1, clock, 0x28);
    for _ in 0..3 {
        assert_eq!(get(&mut s, 1, clock), 0x28);
    }
    assert_eq!(s.clock_control(), 0x28);
    assert!(!s.irq());
    s.set_clock_available(true, false).unwrap();
    assert_eq!(get(&mut s, 1, clock), 0x68);
    // Read-after-write returns status, while a plain write echoes its byte.
    assert_eq!(
        s.direct(cmd52(true, 1, clock, 0x21) | (1 << 27)).unwrap(),
        0x61
    );
    put(&mut s, 1, clock, 0x10);
    assert_eq!(get(&mut s, 1, clock), 0x50);
    s.set_clock_available(true, true).unwrap();
    assert_eq!(get(&mut s, 1, clock), 0xd0);
    put(&mut s, 1, clock, 0xd0); // Firmware may write back observed status.
    assert_eq!(s.clock_control(), 0x10);
    s.set_clock_available(false, false).unwrap();
    assert_eq!(get(&mut s, 1, clock), 0x10);
    put(&mut s, 1, clock, 0xc0); // A write cannot manufacture availability.
    assert_eq!(get(&mut s, 1, clock), 0);
}

#[test]
fn clock_state_restores_and_rejected_operations_are_atomic() {
    let mut s = device();
    put(&mut s, 0, 2, 2);
    put(&mut s, 1, 0x1000e, 0x28);
    s.set_clock_available(true, false).unwrap();
    let saved = s.checkpoint().unwrap();
    assert!(s.set_clock_available(false, true).is_err());
    assert_eq!(get(&mut s, 1, 0x1000e), 0x68);
    assert!(s.direct(cmd52(true, 1, 0x1000e, 0) | (1 << 26)).is_err());
    let mut bytes = [0xaa; 2];
    assert!(
        s.extended(cmd53(false, 1, true, false, 0x1000e, 2), &mut bytes, 0)
            .is_err()
    );
    assert_eq!(bytes, [0xaa; 2]);
    assert_eq!(get(&mut s, 1, 0x1000e), 0x68);
    put(&mut s, 1, 0x1000e, 0);
    s.set_clock_available(false, false).unwrap();
    s.restore_checkpoint(&saved).unwrap();
    assert_eq!(get(&mut s, 1, 0x1000e), 0x68);
    assert!(!s.irq());
}

#[test]
fn selected_port_exposes_clock_transitions_during_bus_preparation() {
    // Linux brcmf_sdio_buscoreprep requests ALP, polls, forces ALP and
    // disables extra SDIO pull-ups. The board owns oscillator timing.
    // https://github.com/torvalds/linux/blob/adc218676eef25575469234709c2d87185ca223a/drivers/net/wireless/broadcom/brcm80211/brcmfmac/sdio.c#L3843-L3887
    let mut port = selected_port();
    let clock = 0x1000e;
    let pullup = 0x1000f;
    assert!(direct(&mut port, true, 1, clock, 0x28).is_err());
    assert_eq!(port.clock_control(), 0);
    direct(&mut port, true, 0, 2, 2).unwrap();
    direct(&mut port, true, 1, clock, 0x28).unwrap();
    assert_eq!(port.clock_control(), 0x28);
    assert_eq!(direct(&mut port, false, 1, clock, 0).unwrap(), 0x28);
    assert!(port.set_clock_available(false, true).is_err());
    assert_eq!(direct(&mut port, false, 1, clock, 0).unwrap(), 0x28);
    port.set_clock_available(true, false).unwrap();
    assert_eq!(direct(&mut port, false, 1, clock, 0).unwrap(), 0x68);
    direct(&mut port, true, 1, clock, 0x21).unwrap();
    assert_eq!(port.clock_control(), 0x21);
    direct(&mut port, true, 1, pullup, 0).unwrap();
    assert_eq!(direct(&mut port, false, 1, pullup, 0).unwrap(), 0);
    assert_eq!(direct(&mut port, false, 1, clock, 0).unwrap(), 0x61);
    assert!(!port.irq());
}

#[test]
fn sdio_pullups_preserve_known_pad_configuration() {
    let mut s = device();
    let pullup = 0x1000f;
    put(&mut s, 0, 2, 2);
    assert!(s.direct(cmd52(false, 1, pullup, 0)).is_err());
    for bits in 0..=0x0f {
        assert_eq!(
            s.direct(cmd52(true, 1, pullup, bits) | (1 << 27)).unwrap(),
            bits
        );
        assert_eq!(get(&mut s, 1, pullup), bits);
    }
    let saved = s.checkpoint().unwrap();
    assert!(s.direct(cmd52(true, 1, pullup, 0x10)).is_err());
    assert_eq!(get(&mut s, 1, pullup), 0x0f);
    put(&mut s, 1, pullup, 0);
    s.restore_checkpoint(&saved).unwrap();
    assert_eq!(get(&mut s, 1, pullup), 0x0f);
}

fn unassociated() -> CommandPort {
    let sdio = Sdio::unassociated(
        Backplane::new(0x12348000, 0x10000).unwrap(),
        FIFO,
        BTreeMap::from([(0x1000, 0x20), (0x1001, 0x04)]),
    )
    .unwrap();
    CommandPort::new(sdio, 0x20_0000, 0x1234).unwrap()
}

#[test]
fn dhd_reads_vendor_command_modes_before_enabling_functions() {
    let mut port = unassociated();
    select(&mut port);
    // X-E5 1.12 bcmdhd sdioh_attach at 25 MHz, before the first CMD53.
    let read = |p: &mut CommandPort| {
        p.complete(0x341a_0000, 0x0001_e000, 0, 0, &mut [], 0)
            .unwrap()
    };
    assert_eq!(read(&mut port), Some(0));
    for bits in [6, 8] {
        let raw = cmd52(true, 0, 0xf0, bits) | (1 << 27);
        assert_eq!(
            port.complete(0x341a_0000, raw, 0, 0, &mut [], 0).unwrap(),
            Some(bits.into())
        );
        assert_eq!(read(&mut port), Some(bits.into()));
    }
    let saved = port.checkpoint().unwrap();
    for bits in [1, 0x10, 0xff] {
        assert!(direct(&mut port, true, 0, 0xf0, bits).is_err());
    }
    assert_eq!(port.checkpoint().unwrap(), saved);
    direct(&mut port, true, 0, 0xf0, 0).unwrap();
    port.restore_checkpoint(&saved).unwrap();
    assert_eq!(read(&mut port), Some(8));
    direct(&mut port, true, 0, 6, 8).unwrap();
    select(&mut port);
    assert_eq!(read(&mut port), Some(0));
    assert!(
        Sdio::unassociated(
            Backplane::new(0x12348000, 0x10000).unwrap(),
            FIFO,
            BTreeMap::from([(0xf0, 0)])
        )
        .is_err()
    );
}

#[test]
fn linux_cold_probe_and_selected_io_reset() {
    // https://github.com/gregkh/linux/blob/v4.9.92/drivers/mmc/core/core.c#L2651-L2668
    let mut port = unassociated();
    let initial = port.checkpoint().unwrap();
    for (word, arg) in [
        (0x341a_0000, cmd52(false, 0, 6, 0)),
        (0x341a_0000, cmd52(true, 0, 6, 8)),
        (0, 0),
        (0x081a_0000, 0x1aa),
    ] {
        assert_eq!(port.complete(word, arg, 0, 0, &mut [], 0).unwrap(), None);
    }
    assert_eq!(port.checkpoint().unwrap(), initial);
    select(&mut port);
    for (addr, value) in [(2, 6), (4, 3), (7, 2), (0x10, 32), (0x110, 64), (0x211, 2)] {
        direct(&mut port, true, 0, addr, value).unwrap();
    }
    let configured = port.checkpoint().unwrap();
    assert_eq!(port.complete(0, 0, 0, 0, &mut [], 0).unwrap(), None);
    for (word, arg) in [
        (0, 1),
        (0x001a_0000, 0),
        (0x341a_0000, 0x8000_0c01),
        (0x341a_0000, 0x8800_0c08),
        (0x341a_0000, 0x8000_0c18),
        (0x343a_0000, 0x8000_0c08),
    ] {
        assert!(port.complete(word, arg, 0, 0, &mut [], 0).is_err());
    }
    assert!(
        port.complete(0x341a_0000, 0x8000_0c08, 0, 0, &mut [1], 0)
            .is_err()
    );
    assert_eq!(port.checkpoint().unwrap(), configured);
    let abort = direct(&mut port, false, 0, 6, 0).unwrap() as u8;
    assert_eq!(direct(&mut port, true, 0, 6, abort | 8).unwrap(), 8);
    assert_eq!(port.checkpoint().unwrap(), initial);
    select(&mut port);
    direct(&mut port, true, 0, 6, 0x0f).unwrap();
    assert_eq!(port.checkpoint().unwrap(), initial);
}

#[test]
fn unassociated_port_refuses_fifo_and_station_checkpoints() {
    let mut port = unassociated();
    select(&mut port);
    assert_eq!(direct(&mut port, false, 0, 0x1000, 0).unwrap(), 0x20);
    direct(&mut port, true, 0, 2, 6).unwrap();
    direct(&mut port, true, 0, 4, 3).unwrap();
    direct(&mut port, true, 1, 0x1000e, 0x28).unwrap();
    assert_eq!(port.clock_control(), 0x28);
    let saved = port.checkpoint().unwrap();
    for (word, write) in [(0x353a_0001, true), (0x353a_0011, false)] {
        let mut bytes = version();
        assert!(
            port.complete(
                word,
                cmd53(write, 2, false, false, FIFO, 32),
                32,
                1,
                &mut bytes,
                0
            )
            .is_err()
        );
        assert_eq!(bytes, version());
    }
    port.poll(9).unwrap();
    assert_eq!(port.next_poll_ms(), None);
    assert!(!port.irq());
    let mut fresh = unassociated();
    fresh.restore_checkpoint(&saved).unwrap();
    assert_eq!(fresh.checkpoint().unwrap(), saved);
    let mut associated = selected_port();
    let other = associated.checkpoint().unwrap();
    assert!(port.restore_checkpoint(&other).is_err());
    assert!(associated.restore_checkpoint(&saved).is_err());
    assert_eq!(associated.checkpoint().unwrap(), other);
    assert_eq!(port.checkpoint().unwrap(), saved);
    assert_eq!(port.into_inner().dropped(), 0);
}

#[test]
fn sdh30_in_band_interrupt_follows_the_fifo_across_masks_and_restore() {
    use fujimod_emulator_devices::{Cx, Device, test_host::recording::RecordingHost};
    use fujimod_emulator_ip::sdhci::sdh30::{Config, Sdh30};

    let mut port = selected_port();
    direct(&mut port, true, 0, 2, 6).unwrap();
    direct(&mut port, true, 0, 4, 3).unwrap();
    let config = Config {
        irq: 42,
        ticks_per_ms: 1000,
        clock_ticks: 1,
        transfer_ticks: 20,
        base_mhz: 50,
        ahb_reset: 0,
        esd_reset: 0,
    };
    let mut host = Sdh30::new(0, config, port).unwrap();
    let mut bus = RecordingHost {
        ram: version(),
        ..Default::default()
    };
    bus.ram.resize(64, 0);
    let mut cx = Cx::new(&mut bus, 0, 0, 0);
    host.write(&mut cx, 0x29, 1, 15);
    host.write(&mut cx, 0x2c, 2, 1);
    assert_eq!(cx.refusal(), None);
    bus.now = 1;
    let mut cx = Cx::new(&mut bus, 0, 0, 0);
    host.write(&mut cx, 0x2c, 2, 7);
    host.write(&mut cx, 0x34, 4, 0x100);
    host.write(&mut cx, 0x38, 4, 0x100);
    host.write(&mut cx, 4, 2, 32);
    host.write(&mut cx, 6, 2, 1);
    host.write(&mut cx, 8, 4, cmd53(true, 2, false, false, FIFO, 32).into());
    host.write(&mut cx, 12, 4, 0x353a0001);
    assert_eq!(cx.refusal(), None);
    assert!(!bus.irq);
    bus.now = 21;
    let mut cx = Cx::new(&mut bus, 0, 0, 0);
    host.event(&mut cx, 1);
    assert_eq!(cx.refusal(), None);
    assert_eq!(host.read(&mut cx, 0x30, 4), 0x100);
    assert_eq!(host.read(&mut cx, 0x24, 4) & (1 << 21), 0);
    host.write(&mut cx, 0x30, 4, 0x100);
    assert_eq!(host.read(&mut cx, 0x30, 4), 0x100);
    host.write(&mut cx, 0x34, 4, 0);
    assert_eq!(host.read(&mut cx, 0x30, 4), 0);
    assert_eq!(bus.irqs, [(42, true), (42, false)]);
    let saved = host.checkpoint().unwrap();
    host.restore_checkpoint(&saved).unwrap();
    let mut cx = Cx::new(&mut bus, 0, 0, 0);
    host.write(&mut cx, 0x34, 4, 0x100);
    host.write(
        &mut cx,
        8,
        4,
        cmd53(false, 2, false, false, FIFO, 32).into(),
    );
    host.write(&mut cx, 12, 4, 0x353a0011);
    assert_eq!(cx.refusal(), None);
    assert!(bus.irq);
    bus.now = 41;
    let mut cx = Cx::new(&mut bus, 0, 0, 0);
    host.event(&mut cx, 1);
    assert_eq!(cx.refusal(), None);
    assert_eq!(host.read(&mut cx, 0x30, 4), 0);
    assert_ne!(host.read(&mut cx, 0x24, 4) & (1 << 21), 0);
    assert!(!bus.irq);
    assert_eq!(&bus.ram[60..64], &[2, 0, 0, 0]);
}

// All identity, layout, electrical and timeout values below are synthetic
// test inputs. The two limits on the CIS area exercise both address edges.
fn full_speed() -> FullSpeed {
    FullSpeed {
        manufacturer: 0x1234,
        product: 0xabcd,
        voltage: 0x20_0000,
        cis_addresses: [0x1000, 0x1011, 0x18000 - 55],
        functions: [
            Function {
                operating_current_ma: [10, 20, 80],
                enable_timeout_10ms: 0,
            },
            Function {
                operating_current_ma: [5, 25, 120],
                enable_timeout_10ms: 0x123,
            },
        ],
    }
}

#[test]
fn full_speed_enumeration_walks_each_cis_over_cmd52() {
    let profile = full_speed();
    let sdio = Sdio::unassociated(
        Backplane::new(0x12348000, 0x10000).unwrap(),
        FIFO,
        profile.read_only().unwrap(),
    )
    .unwrap();
    let mut port = CommandPort::new(sdio, profile.voltage, 0x1234).unwrap();
    select(&mut port);
    let mut read = |address| direct(&mut port, false, 0, address, 0).unwrap() as u8;
    for (address, expected) in [
        (0, 0x32),
        (1, 2),
        (8, 2),
        (0x12, 0),
        (0x13, 0),
        (0x100, 0),
        (0x200, 0),
    ] {
        assert_eq!(read(address), expected);
    }
    for (index, base) in [0, 0x100, 0x200].into_iter().enumerate() {
        let mut ptr = u32::from_le_bytes([read(base + 9), read(base + 10), read(base + 11), 0]);
        assert_eq!(ptr, profile.cis_addresses[index]);
        let mut tuples = Vec::new();
        loop {
            let code = read(ptr);
            ptr += 1;
            if code == 0xff {
                break;
            }
            let len = u32::from(read(ptr));
            ptr += 1;
            let body = (ptr..ptr + len).map(&mut read).collect::<Vec<_>>();
            tuples.push((code, body));
            ptr += len;
        }
        assert_eq!(tuples.len(), 3);
        assert_eq!(tuples[0], (0x20, vec![0x34, 0x12, 0xcd, 0xab]));
        assert_eq!(tuples[1], (0x21, vec![0x0c, 0]));
        let (code, body) = &tuples[2];
        assert_eq!(*code, 0x22);
        if index == 0 {
            assert_eq!(body, &[0, 32, 0, 0x32]);
        } else {
            let function = profile.functions[index - 1];
            assert_eq!(body.len(), 42);
            assert_eq!(body[0], 1);
            assert_eq!(
                u16::from_le_bytes([body[12], body[13]]),
                [64, 512][index - 1]
            );
            assert_eq!(body[14..18], profile.voltage.to_le_bytes());
            assert_eq!(body[18..21], function.operating_current_ma);
            assert_eq!(body[28..30], function.enable_timeout_10ms.to_le_bytes());
            assert_eq!(
                body[30..34],
                [
                    function.operating_current_ma[1],
                    0,
                    function.operating_current_ma[2],
                    0
                ]
            );
        }
    }
    for address in [0, 8, 0x109, 0x1000, 0x17fff] {
        assert!(direct(&mut port, true, 0, address, 0xff).is_err());
    }
    assert!(direct(&mut port, false, 0, 0x18000, 0).is_err());
}

#[test]
fn full_speed_rejects_reserved_ranges_overlap_and_invalid_supply() {
    let profile = full_speed();
    for (index, address) in [
        (0, 2),
        (1, 0x211),
        (0, 0xfff),
        (1, 0x1010),
        (2, 0x1011),
        (2, 0x18000 - 54),
        (0, 0x18000),
        (1, u32::MAX),
    ] {
        let mut bad = profile;
        bad.cis_addresses[index] = address;
        assert!(bad.read_only().is_err());
    }
    for voltage in [0, 1 << 14, 3 << 20, 1 << 24] {
        assert!(FullSpeed { voltage, ..profile }.read_only().is_err());
    }
    for current in [[0, 0, 0], [10, 9, 12], [10, 21, 20], [1, 2, 81]] {
        let mut bad = profile;
        bad.functions[0].operating_current_ma = current;
        assert!(bad.read_only().is_err());
    }
}

fn timed_port(alp_ms: u64, ht_ms: u64) -> CommandPort {
    let mut port = unassociated().with_clock_latency(alp_ms, ht_ms).unwrap();
    select(&mut port);
    direct(&mut port, true, 0, 2, 2).unwrap();
    port
}

fn clock_access(port: &mut CommandPort, time: u64, write: Option<u8>) -> Result<u32, String> {
    let mut arg = cmd52(write.is_some(), 1, 0x1000e, write.unwrap_or(0));
    if write.is_some() {
        arg |= 1 << 27; // Read-after-write observes status at completion.
    }
    port.complete(0x341a_0000, arg, 0, 0, &mut [], time)?
        .ok_or_else(|| "missing CHIPCLKCSR response".into())
}

#[test]
fn timed_clocks_follow_linux_request_force_and_release() {
    // Synthetic virtual profile delays, in guest milliseconds.
    let mut port = timed_port(3, 5);
    assert_eq!(clock_access(&mut port, 11, Some(0x28)).unwrap(), 0x28);
    assert_eq!(clock_access(&mut port, 12, Some(0xe8)).unwrap(), 0x28);
    assert_eq!(port.next_poll_ms(), Some(14));
    port.poll(13).unwrap();
    assert_eq!(clock_access(&mut port, 13, None).unwrap(), 0x28);
    port.poll(14).unwrap();
    assert_eq!(port.next_poll_ms(), None);
    assert_eq!(clock_access(&mut port, 14, None).unwrap(), 0x68);
    assert_eq!(clock_access(&mut port, 15, Some(0x21)).unwrap(), 0x61);
    assert_eq!(clock_access(&mut port, 16, Some(0x10)).unwrap(), 0x50);
    assert_eq!(port.next_poll_ms(), Some(21));
    assert_eq!(clock_access(&mut port, 20, Some(2)).unwrap(), 0x42);
    // Command completion coincides with the poll deadline.
    assert_eq!(clock_access(&mut port, 21, None).unwrap(), 0xc2);
    assert_eq!(port.next_poll_ms(), None);
    assert_eq!(clock_access(&mut port, 22, Some(8)).unwrap(), 0x48);
    assert_eq!(clock_access(&mut port, 23, Some(0)).unwrap(), 0);
    assert!(!port.irq());
}

#[test]
fn cold_ht_deadlines_survive_restore_late_poll_and_cancellation() {
    let mut port = timed_port(3, 5);
    assert_eq!(clock_access(&mut port, 7, Some(0x10)).unwrap(), 0x10);
    let cold = port.checkpoint().unwrap();
    assert_eq!(port.next_poll_ms(), Some(10));
    port.poll(10).unwrap();
    assert_eq!(clock_access(&mut port, 10, None).unwrap(), 0x50);
    assert_eq!(port.next_poll_ms(), Some(15));
    let warm = port.checkpoint().unwrap();
    for (saved, next) in [(&cold, 10), (&warm, 15)] {
        let mut restored = timed_port(3, 5);
        restored.restore_checkpoint(saved).unwrap();
        assert_eq!(restored.next_poll_ms(), Some(next));
        restored.poll(100).unwrap();
        assert_eq!(restored.next_poll_ms(), None);
        assert_eq!(clock_access(&mut restored, 100, None).unwrap(), 0xd0);
    }
    assert_eq!(clock_access(&mut port, 11, Some(0)).unwrap(), 0);
    assert_eq!(port.next_poll_ms(), None);
    port.poll(15).unwrap();
    assert_eq!(clock_access(&mut port, 15, None).unwrap(), 0);
    assert_eq!(clock_access(&mut port, 16, Some(1)).unwrap(), 1);
    assert_eq!(clock_access(&mut port, 17, Some(2)).unwrap(), 2);
    assert_eq!(port.next_poll_ms(), Some(19));
    port.poll(23).unwrap();
    assert_eq!(port.next_poll_ms(), Some(24));
    assert_eq!(clock_access(&mut port, 24, None).unwrap(), 0xc2);
}

#[test]
fn invalid_clock_profiles_and_time_changes_are_atomic() {
    for (alp, ht) in [(0, 1), (1, 0), (u64::MAX, 1)] {
        assert!(unassociated().with_clock_latency(alp, ht).is_err());
    }
    let mut port = timed_port(3, 5);
    port.poll(10).unwrap();
    let before = port.checkpoint().unwrap();
    assert!(port.set_clock_available(true, false).is_err());
    assert!(clock_access(&mut port, 9, Some(8)).is_err());
    assert!(port.poll(9).is_err());
    assert!(clock_access(&mut port, u64::MAX - 4, Some(0x10)).is_err());
    assert!(clock_access(&mut port, u64::MAX, Some(8)).is_err());
    assert_eq!(port.checkpoint().unwrap(), before);
    for mut other in [unassociated(), timed_port(4, 5), timed_port(3, 6)] {
        let saved = other.checkpoint().unwrap();
        assert!(port.restore_checkpoint(&saved).is_err());
        assert!(other.restore_checkpoint(&before).is_err());
        assert_eq!(port.checkpoint().unwrap(), before);
        assert_eq!(other.checkpoint().unwrap(), saved);
    }
}

fn discovery_port(erom: u32) -> CommandPort {
    let backplane = Backplane::new(0x198000, 0xc8000)
        .unwrap()
        .with_4345_rev6_discovery(erom)
        .unwrap();
    let sdio = Sdio::unassociated(backplane, FIFO, BTreeMap::new()).unwrap();
    let mut port = CommandPort::new(sdio, 0x20_0000, 0x1234).unwrap();
    select(&mut port);
    direct(&mut port, true, 0, 2, 2).unwrap();
    port
}

fn window_address(port: &mut CommandPort, address: u32) -> u32 {
    let window = (address & !0x7fff).to_le_bytes();
    for (i, byte) in window[1..].iter().enumerate() {
        direct(port, true, 1, 0x1000a + i as u32, *byte).unwrap();
    }
    0x8000 | (address & 0x7fff)
}

fn write_backplane_word(port: &mut CommandPort, address: u32, value: u32) {
    let arg = cmd53(true, 1, true, false, window_address(port, address), 4);
    assert_eq!(
        port.complete(0x353a_0001, arg, 4, 1, &mut value.to_le_bytes(), 0)
            .unwrap(),
        Some(0)
    );
}

fn backplane_word(port: &mut CommandPort, address: u32) -> u32 {
    let mut bytes = [0; 4];
    let arg = cmd53(false, 1, true, false, window_address(port, address), 4);
    assert_eq!(
        port.complete(0x353a_0011, arg, 4, 1, &mut bytes, 0)
            .unwrap(),
        Some(0)
    );
    u32::from_le_bytes(bytes)
}

#[test]
fn counted_single_host_block_reads_the_chip_id_in_byte_mode() {
    let mut port = discovery_port(0x1810_b000);
    let arg = cmd53(
        false,
        1,
        true,
        false,
        window_address(&mut port, 0x1800_0000),
        4,
    );
    let mut bytes = [0; 4];
    assert_eq!(
        port.complete(0x353a_0033, arg, 4, 1, &mut bytes, 0)
            .unwrap(),
        Some(0)
    );
    assert_eq!(u32::from_le_bytes(bytes), 0x1526_4345);
}

#[test]
fn chipcommon_enumeration_via_window_and_flagged_cmd53_words() {
    // Deliberately place the virtual ROM away from the window boundary.
    let mut port = discovery_port(0x1810_b000);
    assert_eq!(backplane_word(&mut port, 0x1800_0000), 0x1526_4345);
    let mut ptr = backplane_word(&mut port, 0x1800_00fc);
    assert_eq!(ptr, 0x1810_b000);
    let mut cores = Vec::new();
    loop {
        let a = backplane_word(&mut port, ptr);
        if a == 0xf {
            break;
        }
        assert_eq!(a & 0xfff0_00ff, 0x4bf0_00e1);
        let b = backplane_word(&mut port, ptr + 4);
        assert_eq!(b & 0x00ff_ffff, 0x080201);
        let core = backplane_word(&mut port, ptr + 8);
        let wrapper = backplane_word(&mut port, ptr + 12);
        assert_eq!(core & 0xfff, 5);
        assert_eq!(wrapper & 0xfff, 0x85);
        cores.push(((a >> 8) & 0xfff, b >> 24, core & !0xfff, wrapper & !0xfff));
        ptr += 16;
    }
    assert_eq!(
        cores,
        [
            (0x800, 51, 0x18000000, 0x18100000),
            (0x812, 54, 0x18001000, 0x18101000),
            (0x83e, 9, 0x18002000, 0x18102000),
            (0x83c, 14, 0x18003000, 0x18103000),
            (0x829, 21, 0x18004000, 0x18104000),
        ]
    );
}

#[test]
fn discovery_is_read_only_and_checkpoint_bound() {
    let mut port = discovery_port(0x1810_8000);
    backplane_word(&mut port, 0x1800_0000);
    let saved = port.checkpoint().unwrap();
    for (address, size) in [(0, 4), (0x8000, 1), (0x8002, 4), (0x8008, 4), (0x8000, 8)] {
        let mut bytes = [0xaa; 8];
        let arg = cmd53(false, 1, true, false, address, size);
        assert!(
            port.complete(
                0x353a_0011,
                arg,
                size as u16,
                1,
                &mut bytes[..size as usize],
                0
            )
            .is_err()
        );
        assert_eq!(bytes, [0xaa; 8]);
    }
    let write = cmd53(true, 1, true, false, 0x8000, 4);
    assert!(
        port.complete(0x353a_0001, write, 4, 1, &mut [0; 4], 0)
            .is_err()
    );
    assert!(direct(&mut port, false, 1, 0x8000, 0).is_err());
    assert_eq!(port.checkpoint().unwrap(), saved);
    let mut other = discovery_port(0x1810_9000);
    assert!(other.restore_checkpoint(&saved).is_err());
    let mut restored = discovery_port(0x1810_8000);
    restored.restore_checkpoint(&saved).unwrap();
    assert_eq!(restored.checkpoint().unwrap(), saved);
}

#[test]
fn discovery_rejects_aliases_and_bad_page_geometry() {
    let ram = Backplane::new(0x198123, 1024).unwrap();
    for page in [0, 0x198000, 0x18000000, 0x18004000, 0x18102000, 0x18108001] {
        assert!(ram.clone().with_4345_rev6_discovery(page).is_err());
    }
    for start in [0x17ff_ffff, 0x1800_4fff, 0x1810_0000, 0xffff_ffff] {
        let ram = Backplane::new(start, if start == u32::MAX { 1 } else { 2 }).unwrap();
        assert!(ram.with_4345_rev6_discovery(0xffff_f000).is_err());
    }
    let configured = ram.clone().with_4345_rev6_discovery(0xffff_f000).unwrap();
    assert!(
        ram.validate_checkpoint(&configured.checkpoint().unwrap())
            .is_err()
    );
    assert!(configured.with_4345_rev6_discovery(0x18108000).is_err());
}

#[test]
fn brcmfmac_halts_cr4_and_holds_d11_in_reset_across_restore() {
    const CR4: u32 = 0x1810_2000;
    const D11: u32 = 0x1810_1000;
    const IOCTL: u32 = 0x408;
    const RESET: u32 = 0x800;
    let mut port = discovery_port(0x1810_8000);
    write_backplane_word(&mut port, 0x198000, 0xdead_beef);

    // brcmf_chip_disable_arm: force the clocks, reset, set CPUHALT
    // during reset and retain it when releasing the forced clock.
    assert_eq!(backplane_word(&mut port, CR4 + IOCTL), 1);
    assert_eq!(backplane_word(&mut port, CR4 + RESET), 0);
    write_backplane_word(&mut port, CR4 + IOCTL, 3);
    assert_eq!(backplane_word(&mut port, CR4 + IOCTL), 3);
    write_backplane_word(&mut port, CR4 + RESET, 1);
    assert_eq!(backplane_word(&mut port, CR4 + RESET), 1);
    write_backplane_word(&mut port, CR4 + IOCTL, 0x23);
    assert_eq!(backplane_word(&mut port, CR4 + IOCTL), 0x23);
    write_backplane_word(&mut port, CR4 + RESET, 0);
    assert_eq!(backplane_word(&mut port, CR4 + RESET), 0);
    write_backplane_word(&mut port, CR4 + IOCTL, 0x21);

    // brcmf_chip_cr4_set_passive leaves the D11 core in reset.
    write_backplane_word(&mut port, D11 + IOCTL, 0x0f);
    assert_eq!(backplane_word(&mut port, D11 + IOCTL), 0x0f);
    write_backplane_word(&mut port, D11 + RESET, 1);
    write_backplane_word(&mut port, D11 + IOCTL, 7);
    let passive = port.checkpoint().unwrap();
    let mut restored = discovery_port(0x1810_8000);
    restored.restore_checkpoint(&passive).unwrap();
    for p in [&mut port, &mut restored] {
        assert_eq!(backplane_word(p, D11 + IOCTL), 7);
        assert_eq!(backplane_word(p, D11 + RESET), 1);
        assert_eq!(backplane_word(p, D11 + 0x804), 0);
        assert_eq!(backplane_word(p, CR4 + IOCTL), 0x21);
        assert_eq!(backplane_word(p, CR4 + RESET), 0);
        assert_eq!(backplane_word(p, 0x198000), 0xdead_beef);
        // The CR4 reset portion of brcmf_chip_cr4_set_active.
        write_backplane_word(p, CR4 + IOCTL, 0x23);
        write_backplane_word(p, CR4 + RESET, 1);
        write_backplane_word(p, CR4 + IOCTL, 3);
        write_backplane_word(p, CR4 + RESET, 0);
        write_backplane_word(p, CR4 + IOCTL, 1);
        assert_eq!(backplane_word(p, CR4 + IOCTL), 1);
        assert_eq!(backplane_word(p, D11 + RESET), 1);
        assert!(!p.irq());
    }
    assert_eq!(port.checkpoint().unwrap(), restored.checkpoint().unwrap());
}

#[test]
fn chipcommon_identifies_sdio_and_an_integrated_pmu_only_while_enabled() {
    let mut port = discovery_port(0x1810_8000);
    for (offset, value) in [(0x04, 1 << 28), (0x2c, 1), (0xac, 0), (0x604, 0x39d0_5f1b)] {
        let address = window_address(&mut port, 0x1800_0000 + offset);
        let read = cmd53(false, 1, true, false, address, 4);
        assert_eq!(read, 0x1500_0004 | (offset << 9));
        let mut data = [0xaa; 4];
        port.complete(0x353a0033, read, 4, 1, &mut data, 0).unwrap();
        assert_eq!(u32::from_le_bytes(data), value);
        assert!(
            port.complete(0x353a0023, read | (1 << 31), 4, 1, &mut [0xff; 4], 0)
                .is_err()
        );
        assert_eq!(backplane_word(&mut port, 0x1800_0000 + offset), value);
        write_backplane_word(&mut port, 0x1810_0800, 1);
        window_address(&mut port, 0x1800_0000 + offset);
        data.fill(0xaa);
        assert!(port.complete(0x353a0033, read, 4, 1, &mut data, 0).is_err());
        assert_eq!(data, [0xaa; 4]);
        write_backplane_word(&mut port, 0x1810_0800, 0);
    }
}

#[test]
fn chipcommon_requires_an_enabled_core_but_its_wrapper_remains_accessible() {
    let mut port = discovery_port(0x1810_8000);
    for (control, reset) in [(0, 0), (3, 0), (1, 1)] {
        write_backplane_word(&mut port, 0x18100408, control);
        write_backplane_word(&mut port, 0x18100800, reset);
        let address = window_address(&mut port, 0x18000000);
        let mut bytes = [0xaa; 4];
        let arg = cmd53(false, 1, true, false, address, 4);
        assert!(port.complete(0x353a0011, arg, 4, 1, &mut bytes, 0).is_err());
        assert_eq!(bytes, [0xaa; 4]);
        assert_eq!(backplane_word(&mut port, 0x18100408), control);
        assert_eq!(backplane_word(&mut port, 0x18100800), reset);
    }
    write_backplane_word(&mut port, 0x18100408, 3);
    write_backplane_word(&mut port, 0x18100800, 0);
    write_backplane_word(&mut port, 0x18100408, 1);
    assert_eq!(backplane_word(&mut port, 0x18000000), 0x15264345);
}

#[test]
fn invalid_ai_writes_leave_all_wrappers_intact() {
    let mut port = discovery_port(0x1810_8000);
    window_address(&mut port, 0x18100000);
    let before = port.checkpoint().unwrap();
    for (address, size, value) in [
        (0xa408, 4, 0x04u32), // PHY bits on CR4
        (0x9408, 4, 0x20),    // CPUHALT on D11
        (0xb408, 4, 0x20),    // CPUHALT on PCIe
        (0xc408, 4, 0x8000),  // unsupported BIST
        (0xa800, 4, 2),
        (0xa804, 4, 1), // read-only
        (0xa408, 2, 1),
        (0xa409, 4, 1),
        (0x2408, 4, 1), // absent width flag
    ] {
        let arg = cmd53(true, 1, true, false, address, size);
        let mut bytes = value.to_le_bytes();
        assert!(
            port.complete(
                0x353a0001,
                arg,
                size as u16,
                1,
                &mut bytes[..size as usize],
                0
            )
            .is_err()
        );
    }
    assert!(direct(&mut port, true, 1, 0xa408, 1).is_err());
    assert_eq!(port.checkpoint().unwrap(), before);
}

#[test]
fn halted_cr4_reports_the_download_region_via_indexed_banks() {
    // Follow the bank walk in brcmf_chip_tcm_ramsize, including the final
    // short bank. No camera program or host driver runs in this test.
    const CAP: u32 = 0x18002004;
    const BANKIDX: u32 = 0x18002040;
    const BANKINFO: u32 = 0x18002044;
    const RESET: u32 = 0x18102800;
    let mut port = discovery_port(0x18108000);
    write_backplane_word(&mut port, 0x18102408, 0x21);
    let cap = backplane_word(&mut port, CAP);
    let count = (cap & 15) + ((cap >> 4) & 15);
    let mut bytes = 0;
    for bank in 0..count {
        write_backplane_word(&mut port, BANKIDX, bank);
        let info = backplane_word(&mut port, BANKINFO);
        let unit = if info & 0x200 == 0 { 8192 } else { 1024 };
        bytes += ((info & 0x7f) + 1) * unit;
    }
    assert_eq!(bytes, 819_200);
    let last = 0x198000 + bytes - 4;
    write_backplane_word(&mut port, last, 0x12345678);
    let mut restored = discovery_port(0x18108000);
    restored
        .restore_checkpoint(&port.checkpoint().unwrap())
        .unwrap();
    assert_eq!(backplane_word(&mut restored, BANKINFO), 3);
    for (addr, value) in [(BANKIDX, count), (CAP, 0), (BANKINFO, 0)] {
        let arg = cmd53(true, 1, true, false, window_address(&mut restored, addr), 4);
        let saved = restored.checkpoint().unwrap();
        assert!(
            restored
                .complete(0x353a0001, arg, 4, 1, &mut value.to_le_bytes(), 0)
                .is_err()
        );
        assert_eq!(restored.checkpoint().unwrap(), saved);
    }
    write_backplane_word(&mut restored, RESET, 1);
    let mut unchanged = [0xad; 4];
    let arg = cmd53(false, 1, true, false, window_address(&mut restored, CAP), 4);
    assert!(
        restored
            .complete(0x353a0011, arg, 4, 1, &mut unchanged, 0)
            .is_err()
    );
    assert_eq!(unchanged, [0xad; 4]);
    write_backplane_word(&mut restored, RESET, 0);
    assert_eq!(backplane_word(&mut restored, BANKINFO), 15);
    assert_eq!(backplane_word(&mut restored, last), 0x12345678);
}

#[test]
fn sdio_reset_reaches_the_backplane_only_when_routed_by_corecontrol() {
    const CONTROL: u32 = 0x1800_4000;
    const D11_RESET: u32 = 0x1810_1800;
    const TCM: u32 = 0x198000;
    let mut port = discovery_port(0x1810_8000);
    write_backplane_word(&mut port, TCM, 0xfeed_beef);
    write_backplane_word(&mut port, D11_RESET, 1);
    let ready = backplane_word(&mut port, CONTROL);
    assert_eq!(ready, 5);
    for route in [false, true] {
        if route {
            write_backplane_word(&mut port, CONTROL, ready | 2);
            let saved = port.checkpoint().unwrap();
            port = discovery_port(0x1810_8000);
            port.restore_checkpoint(&saved).unwrap();
            assert_eq!(backplane_word(&mut port, CONTROL), 7);
        }
        direct(&mut port, true, 0, 6, 8).unwrap();
        select(&mut port);
        direct(&mut port, true, 0, 2, 2).unwrap();
        assert_eq!(backplane_word(&mut port, D11_RESET), u32::from(!route));
        assert_eq!(backplane_word(&mut port, CONTROL), ready);
        assert_eq!(backplane_word(&mut port, TCM), 0xfeed_beef);
    }
}

#[test]
fn sdiod_reset_clears_the_route_and_gates_corecontrol() {
    let mut port = discovery_port(0x1810_8000);
    write_backplane_word(&mut port, 0x1800_4000, 7);
    let address = window_address(&mut port, 0x1800_4000);
    let write = cmd53(true, 1, true, false, address, 4);
    for value in [0u32, 1, 4, 0x25] {
        assert!(
            port.complete(0x353a0001, write, 4, 1, &mut value.to_le_bytes(), 0)
                .is_err()
        );
        assert_eq!(backplane_word(&mut port, 0x1800_4000), 7);
    }
    write_backplane_word(&mut port, 0x1810_4800, 1);
    window_address(&mut port, 0x1800_4000);
    let mut data = 7u32.to_le_bytes();
    assert!(
        port.complete(0x353a0001, write, 4, 1, &mut data, 0)
            .is_err()
    );
    assert!(
        port.complete(0x353a0011, write & !(1 << 31), 4, 1, &mut data, 0)
            .is_err()
    );
    assert_eq!(u32::from_le_bytes(data), 7);
    write_backplane_word(&mut port, 0x1810_4800, 0);
    assert_eq!(backplane_word(&mut port, 0x1800_4000), 5);
}

#[test]
fn dhd_keep_sdio_on_preserves_read_only_device_power() {
    let mut port = discovery_port(0x1810_8000);
    let csr = 0x1001f;
    let read = cmd52(false, 1, csr, 0);
    assert_eq!(read, 0x12003e00);
    let status = port
        .complete(0x341a0033, read, 0, 0, &mut [], 0)
        .unwrap()
        .unwrap() as u8;
    assert_eq!(status, 2);
    direct(&mut port, true, 1, csr, status | 1).unwrap();
    let saved = port.checkpoint().unwrap();
    let mut restored = discovery_port(0x1810_8000);
    restored.restore_checkpoint(&saved).unwrap();
    for p in [&mut port, &mut restored] {
        assert!(direct(p, true, 1, csr, 4).is_err());
        assert_eq!(direct(p, false, 1, csr, 0).unwrap(), 3);
        let raw = cmd52(true, 1, csr, 0) | (1 << 27);
        assert_eq!(
            p.complete(0x341a0000, raw, 0, 0, &mut [], 0).unwrap(),
            Some(2)
        );
        assert_eq!(direct(p, true, 1, csr, 1).unwrap(), 1);
        assert_eq!(direct(p, false, 1, csr, 0).unwrap(), 3);
        direct(p, true, 0, 2, 0).unwrap();
        assert!(direct(p, false, 1, csr, 0).is_err());
    }
}

#[test]
fn dhd_tunes_independent_fifo_thresholds_for_512_byte_blocks() {
    let mut port = discovery_port(0x1810_8000);
    let settings = [(0x10008, 96u8), (0x10009, 0x10), (0x1001d, 80 | 0x80)];
    assert_eq!(cmd52(true, 1, 0x10008, 96), 0x92001060);
    for (address, value) in settings {
        let initial = direct(&mut port, false, 1, address, 0).unwrap();
        assert_eq!(initial, 0);
        let arg = cmd52(true, 1, address, value);
        assert_eq!(
            port.complete(0x341a0023, arg, 0, 0, &mut [], 0).unwrap(),
            Some(u32::from(value))
        );
    }
    for (address, unsupported) in [(0x10008, 0x80), (0x10009, 0x08), (0x10009, 0x12)] {
        assert!(direct(&mut port, true, 1, address, unsupported).is_err());
    }
    let mut restored = discovery_port(0x1810_8000);
    restored
        .restore_checkpoint(&port.checkpoint().unwrap())
        .unwrap();
    for (address, value) in settings {
        assert_eq!(
            direct(&mut restored, false, 1, address, 0).unwrap(),
            u32::from(value)
        );
    }
}

#[test]
fn cr4_reset_instruction_is_a_single_word_outside_tcm() {
    let mut port = discovery_port(0x1810_8000);
    let mut bytes = [0xaa; 4];
    for address in [0, 4] {
        let read = cmd53(false, 1, true, false, window_address(&mut port, address), 4);
        assert!(
            port.complete(0x353a0011, read, 4, 1, &mut bytes, 0)
                .is_err()
        );
    }
    assert_eq!(bytes, [0xaa; 4]);
    write_backplane_word(&mut port, 0x198000, 0x1234);
    write_backplane_word(&mut port, 0, 0x87654321);
    write_backplane_word(&mut port, 0x18102800, 1);
    write_backplane_word(&mut port, 0x18102800, 0);
    let mut restored = discovery_port(0x1810_8000);
    restored
        .restore_checkpoint(&port.checkpoint().unwrap())
        .unwrap();
    assert_eq!(backplane_word(&mut restored, 0), 0x87654321);
    assert_eq!(backplane_word(&mut restored, 0x198000), 0x1234);
}

#[test]
fn sdiod_latches_frame_indication_until_host_acknowledgment() {
    const STATUS: u32 = 0x18004020;
    const MASK: u32 = 0x18004024;
    const DATA: u32 = 0x18004048;
    let mut port = CommandPort::new(
        Sdio::new(
            Backplane::new(0x198000, 0xc8000)
                .unwrap()
                .with_4345_rev6_discovery(0x18108000)
                .unwrap(),
            Station::associated(MAC, ap()).unwrap(),
            FIFO,
            BTreeMap::new(),
        )
        .unwrap(),
        0x20_0000,
        0x1234,
    )
    .unwrap();
    select(&mut port);
    direct(&mut port, true, 0, 2, 6).unwrap();
    direct(&mut port, true, 0, 4, 3).unwrap();
    write_backplane_word(&mut port, STATUS, u32::MAX);
    write_backplane_word(&mut port, DATA, 4 << 16);
    assert_eq!(backplane_word(&mut port, DATA), 4 << 16);
    assert_eq!(backplane_word(&mut port, STATUS), 0);
    let send = cmd53(true, 2, false, false, FIFO, 32);
    port.complete(0x353a0001, send, 32, 1, &mut version(), 0)
        .unwrap();
    assert!(!port.irq());
    assert_eq!(backplane_word(&mut port, STATUS), 0x40);
    write_backplane_word(&mut port, MASK, 0x200000f0);
    assert!(port.irq());
    let saved = port.checkpoint().unwrap();
    write_backplane_word(&mut port, STATUS, u32::MAX);
    assert!(!port.irq());
    port.restore_checkpoint(&saved).unwrap();
    write_backplane_word(&mut port, STATUS, 0x80);
    assert!(port.irq());
    write_backplane_word(&mut port, STATUS, 0x40);
    assert!(!port.irq());
    // The host can acknowledge the interrupt before draining the FIFO.
    // A second arrival must raise a new interrupt even with data queued.
    let mut next = version();
    next[4] = 1;
    port.complete(0x353a0001, send, 32, 1, &mut next, 0)
        .unwrap();
    assert!(port.irq());
    write_backplane_word(&mut port, STATUS, 0x40);
    assert!(!port.irq());
    let read = cmd53(false, 2, false, false, FIFO, 32);
    port.complete(0x353a0011, read, 32, 1, &mut [0; 32], 0)
        .unwrap();
}

fn fullmac_port(page: u32, mac: [u8; 6]) -> CommandPort {
    let tcm = Backplane::new(0x198000, 0xc8000)
        .unwrap()
        .with_4345_rev6_discovery(0x1810_8000)
        .unwrap();
    let sdio = Sdio::virtual_fullmac(tcm, FIFO, BTreeMap::new(), mac, page).unwrap();
    let mut port = CommandPort::new(sdio, 0x20_0000, 0x1234).unwrap();
    select(&mut port);
    direct(&mut port, true, 0, 2, 6).unwrap();
    direct(&mut port, true, 0, 4, 3).unwrap();
    port
}

#[path = "sdio/access_point.rs"]
mod access_point;
#[path = "sdio/regulatory.rs"]
mod regulatory;
#[path = "sdio/scan.rs"]
mod scan;

fn control_exchange(
    port: &mut CommandPort,
    sequence: u8,
    command: u32,
    input: &[u8],
    status: i32,
    expected: &[u8],
) {
    control_exchange_at(port, sequence, command, input, status, expected, 0);
}

fn control_exchange_at(
    port: &mut CommandPort,
    sequence: u8,
    command: u32,
    input: &[u8],
    status: i32,
    expected: &[u8],
    now_ms: u64,
) {
    let set = matches!(
        command,
        2 | 3 | 20 | 26 | 38 | 76 | 78 | 86 | 106 | 118 | 185 | 187 | 258 | 263
    );
    let flags = (u32::from(sequence) << 16) | (u32::from(set) << 1);
    let mut request: Vec<_> = [command, input.len() as u32, flags, 0]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    request.extend_from_slice(input);
    let mut packet = [0; 256];
    let used = wire::encode_sdpcm(
        SdpcmHeader {
            sequence,
            channel: Channel::Control,
            next_length_units: 0,
            flow_control: 0,
            transmit_window: 0,
        },
        &[],
        &request,
        &mut packet,
    )
    .unwrap();
    let send = cmd53(true, 2, false, false, FIFO, used as u32);
    port.complete(
        0x353a0001,
        send,
        used as u16,
        1,
        &mut packet[..used],
        now_ms,
    )
    .unwrap();
    let read = cmd53(false, 2, false, false, FIFO, 128);
    port.complete(0x353a0011, read, 128, 1, &mut packet[..128], now_ms)
        .unwrap();
    let (reply, _) = wire::decode_sdpcm(&packet).unwrap().unwrap();
    let mut bytes: Vec<_> = [
        command,
        expected.len() as u32,
        flags | u32::from(status != 0),
        status as u32,
    ]
    .into_iter()
    .flat_map(u32::to_le_bytes)
    .collect();
    bytes.extend_from_slice(expected);
    assert_eq!(reply.payload, bytes);
}

fn prepare_fullmac(port: &mut CommandPort) {
    const LAST: u32 = 0x25fffc;
    const CLOCK: u32 = 0x18102408;
    const RESET: u32 = 0x18102800;
    write_backplane_word(port, CLOCK, 0x21);
    write_backplane_word(port, 0x198000, 0x01020304);
    write_backplane_word(port, LAST - 4, 0x1234);
    write_backplane_word(port, LAST, 0xfffe0001);
    write_backplane_word(port, 0, 0x01020304);
    write_backplane_word(port, RESET, 1);
    write_backplane_word(port, CLOCK, 3);
    write_backplane_word(port, RESET, 0);
}

#[test]
fn fullmac_waits_for_release_and_acknowledges_the_ready_mailbox() {
    const SHARED: u32 = 0x248000;
    const LAST: u32 = 0x25fffc;
    const CLOCK: u32 = 0x18102408;
    const RESET: u32 = 0x18102800;
    const STATUS: u32 = 0x18004020;
    const MASK: u32 = 0x18004024;
    let mut port = fullmac_port(SHARED, MAC);
    assert_eq!(direct(&mut port, false, 0, 2, 0).unwrap(), 6);
    assert_eq!(direct(&mut port, false, 0, 3, 0).unwrap(), 2);
    let send = cmd53(true, 2, false, false, FIFO, 32);
    assert!(
        port.complete(0x353a0001, send, 32, 1, &mut version(), 0)
            .is_err()
    );
    prepare_fullmac(&mut port);
    assert_eq!(backplane_word(&mut port, LAST), 0xfffe0001);
    assert_eq!(backplane_word(&mut port, STATUS), 0);
    let saved = port.checkpoint().unwrap();
    assert!(
        fullmac_port(SHARED + 4096, MAC)
            .restore_checkpoint(&saved)
            .is_err()
    );
    assert!(
        fullmac_port(SHARED, [2, 0, 0, 0, 1, 2])
            .restore_checkpoint(&saved)
            .is_err()
    );
    port = fullmac_port(SHARED, MAC);
    port.restore_checkpoint(&saved).unwrap();
    write_backplane_word(&mut port, CLOCK, 1);
    use fujimod_emulator_ip::sdhci::sdh30::Endpoint;
    let before = port.checkpoint().unwrap();
    let registers = port.diagnostic_registers();
    assert!(registers.contains(&("fullmac_running", 1)));
    assert!(registers.contains(&("sdiod_status", 0x80)));
    assert_eq!(port.checkpoint().unwrap(), before);
    assert_eq!(backplane_word(&mut port, LAST), SHARED);
    assert_eq!(backplane_word(&mut port, LAST - 4), 0x1234);
    assert_eq!(backplane_word(&mut port, SHARED), 3);
    assert_eq!(direct(&mut port, false, 0, 3, 0).unwrap(), 6);
    assert_eq!(backplane_word(&mut port, STATUS), 0x80);
    assert!(!port.irq());
    write_backplane_word(&mut port, MASK, 0x200000f0);
    assert!(port.irq());
    write_backplane_word(&mut port, STATUS, 0x80);
    assert_eq!(backplane_word(&mut port, 0x1800404c), 0x40008);
    write_backplane_word(&mut port, 0x18004040, 2);
    assert!(!port.irq());
    assert_eq!(backplane_word(&mut port, 0x1800404c), 0);
    assert!(
        port.complete(0x353a0001, send, 32, 1, &mut version(), 0)
            .is_err()
    );
    let mut first = version();
    first[4] = u8::MAX;
    port.complete(0x353a0001, send, 32, 1, &mut first, 0)
        .unwrap();
    assert!(
        port.complete(0x353a0001, send, 32, 1, &mut version(), 0)
            .is_err()
    );
    assert_eq!(backplane_word(&mut port, STATUS), 0x40);
    let saved = port.checkpoint().unwrap();
    let mut restored = fullmac_port(SHARED, MAC);
    restored.restore_checkpoint(&saved).unwrap();
    let read = cmd53(false, 2, false, false, FIFO, 32);
    let mut answer = [0; 32];
    restored
        .complete(0x353a0011, read, 32, 1, &mut answer, 0)
        .unwrap();
    assert_eq!(&answer[28..], &2u32.to_le_bytes());
    restored
        .complete(0x353a0001, send, 32, 1, &mut version(), 0)
        .unwrap();
    write_backplane_word(&mut restored, RESET, 1);
    assert_eq!(direct(&mut restored, false, 0, 3, 0).unwrap(), 2);
    assert!(!restored.irq());
}

#[test]
fn chip_active_filter_holds_frames_and_wakes_once_per_ht_transition() {
    const STATUS: u32 = 0x18004020;
    let tcm = Backplane::new(0x198000, 0xc8000)
        .unwrap()
        .with_4345_rev6_discovery(0x18108000)
        .unwrap();
    let sdio = Sdio::new(
        tcm,
        Station::associated(MAC, ap()).unwrap(),
        FIFO,
        BTreeMap::new(),
    )
    .unwrap();
    let mut port = CommandPort::new(sdio, 0x20_0000, 0x1234)
        .unwrap()
        .with_clock_latency(3, 5)
        .unwrap();
    select(&mut port);
    direct(&mut port, true, 0, 2, 6).unwrap();
    direct(&mut port, true, 0, 4, 3).unwrap();
    write_backplane_word(&mut port, 0x18004024, 0x200000f0);
    direct(&mut port, true, 1, 0x10009, 0x14).unwrap();
    let send = cmd53(true, 2, false, false, FIFO, 32);
    port.complete(0x353a0001, send, 32, 1, &mut version(), 0)
        .unwrap();
    assert!(!port.irq());
    assert_eq!(backplane_word(&mut port, STATUS), 0x40);
    clock_access(&mut port, 1, Some(0x10)).unwrap();
    port.poll(8).unwrap();
    assert!(!port.irq());
    let saved = port.checkpoint().unwrap();
    for from_poll in [false, true] {
        port.restore_checkpoint(&saved).unwrap();
        if from_poll {
            port.poll(9).unwrap();
        } else {
            assert_eq!(clock_access(&mut port, 9, None).unwrap(), 0xd0);
        }
        assert!(port.irq());
        assert_eq!(backplane_word(&mut port, STATUS), 0x20000040);
        write_backplane_word(&mut port, STATUS, 1 << 29);
        port.poll(10).unwrap();
        assert!(!port.irq());
        direct(&mut port, true, 1, 0x10009, 0x10).unwrap();
        assert!(port.irq());
        assert_eq!(backplane_word(&mut port, STATUS), 0x40);
    }
}

#[test]
fn virtual_fullmac_declines_incomplete_downloads_without_signaling_ready() {
    let mut port = fullmac_port(0x248000, MAC);
    write_backplane_word(&mut port, 0x18102408, 0x21);
    write_backplane_word(&mut port, 0, 1);
    for address in [0x248000, 0x18102408] {
        let write = cmd53(true, 1, true, false, window_address(&mut port, address), 4);
        let before = port.checkpoint().unwrap();
        assert!(
            port.complete(0x353a0001, write, 4, 1, &mut 1u32.to_le_bytes(), 0)
                .is_err()
        );
        assert_eq!(port.checkpoint().unwrap(), before);
    }
    write_backplane_word(&mut port, 0x198000, 1);
    let release = cmd53(
        true,
        1,
        true,
        false,
        window_address(&mut port, 0x18102408),
        4,
    );
    assert!(
        port.complete(0x353a0001, release, 4, 1, &mut 1u32.to_le_bytes(), 0)
            .is_err()
    );
    assert_eq!(backplane_word(&mut port, 0x18102408), 0x21);
    assert_eq!(direct(&mut port, false, 0, 3, 0).unwrap(), 2);
    assert_eq!(backplane_word(&mut port, 0x18004020), 0);
}

#[test]
fn chipcontrol_indirect_read_checks_index_core_and_restore() {
    const SELECT: u32 = 0x18000650;
    const DATA: u32 = SELECT + 4;
    let mut port = discovery_port(0x1810_8000);
    assert_eq!(backplane_word(&mut port, 0x18000604) >> 27, 7);
    write_backplane_word(&mut port, SELECT, 3);
    let saved = port.checkpoint().unwrap();
    let select = cmd53(true, 1, true, false, 0x8650, 4);
    assert_eq!(select, 0x950ca004);
    assert!(
        port.complete(0x353a0023, select, 4, 1, &mut 7u32.to_le_bytes(), 0)
            .is_err()
    );
    assert_eq!(backplane_word(&mut port, SELECT), 3);
    assert_eq!(backplane_word(&mut port, DATA), 0);
    let read = cmd53(false, 1, true, false, 0x8654, 4);
    let mut bytes = [0xff; 4];
    assert!(
        port.complete(0x353a0023, read | (1 << 31), 4, 1, &mut bytes, 0)
            .is_err()
    );
    write_backplane_word(&mut port, SELECT, 6);
    assert!(
        port.complete(0x353a0033, read, 4, 1, &mut bytes, 0)
            .is_err()
    );
    assert_eq!(bytes, [0xff; 4]);
    port.restore_checkpoint(&saved).unwrap();
    assert_eq!(backplane_word(&mut port, DATA), 0);
    write_backplane_word(&mut port, 0x18100800, 1);
    write_backplane_word(&mut port, 0x18100800, 0);
    assert_eq!(backplane_word(&mut port, SELECT), 0);
}

#[test]
fn function_one_gpio_latches_are_independent_of_interrupt_routing() {
    let mut port = discovery_port(0x18108000);
    for (reg, value) in [(0x10005, 2), (0x10006, 0x80), (0x10007, 0x82)] {
        let write = cmd52(true, 1, reg, value);
        assert_eq!(
            port.complete(0x341a0033, write, 0, 0, &mut [], 0).unwrap(),
            Some(u32::from(value))
        );
    }
    let mut restored = discovery_port(0x18108000);
    restored
        .restore_checkpoint(&port.checkpoint().unwrap())
        .unwrap();
    assert_eq!(direct(&mut restored, false, 1, 0x10005, 0).unwrap(), 2);
    assert_eq!(direct(&mut restored, false, 1, 0x10006, 0).unwrap(), 0x80);
    assert_eq!(direct(&mut restored, false, 1, 0x10007, 0).unwrap(), 0x82);
    assert!(!restored.irq());
    assert!(direct(&mut restored, false, 1, 0x10004, 0).is_err());
}

#[test]
fn linux_incrementing_write_feeds_one_function_two_frame() {
    let mut port = selected_port();
    direct(&mut port, true, 0, 2, 6).unwrap();
    let mut packet = version();
    let tx = cmd53(true, 2, true, false, FIFO, 32);
    port.complete(0x353a0023, tx, 32, 1, &mut packet, 0)
        .unwrap();
    let mut reply = [0; 32];
    let rx = cmd53(false, 2, false, false, FIFO, 32);
    assert!(
        port.complete(0x353a0033, rx | (1 << 26), 32, 1, &mut reply, 0)
            .is_err()
    );
    port.complete(0x353a0033, rx, 32, 1, &mut reply, 0).unwrap();
    assert_eq!(&reply[28..], &2u32.to_le_bytes());
}

#[test]
fn control_report_groups_failures_without_saving_inputs_or_affecting_restore() {
    use fujimod_emulator_ip::sdhci::sdh30::Endpoint;
    let mut port = fullmac_port(0x248000, MAC);
    prepare_fullmac(&mut port);
    write_backplane_word(&mut port, 0x18102408, 1);
    control_exchange(&mut port, 255, 2, &[], 0, &[]);
    control_exchange(&mut port, 0, 263, b"private-value\0secret", -23, &[]);
    control_exchange(&mut port, 1, 263, b"other\0credential", -23, &[]);
    let saved = port.checkpoint().unwrap();
    let report = port.protocol_diagnostics().unwrap();
    assert_eq!(report["successful"], 1);
    assert_eq!(report["failed"], 2);
    assert_eq!(report["failures"][0]["count"], 2);
    assert_eq!(report["failures"][0]["iovar"], "unknown");
    for text in ["private-value", "secret", "other", "credential"] {
        assert!(!report.to_string().contains(text));
    }
    assert_eq!(port.checkpoint().unwrap(), saved);
    port.restore_checkpoint(&saved).unwrap();
    assert_eq!(port.protocol_diagnostics().unwrap()["failed"], 0);
    assert_eq!(port.checkpoint().unwrap(), saved);
    control_exchange(&mut port, 2, 162, &[0; 4], 0, &[1, 0, 0, 0]);
}
