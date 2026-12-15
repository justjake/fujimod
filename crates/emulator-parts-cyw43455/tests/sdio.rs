//! Raw SDIO command arguments exercised without camera firmware or hardware.
mod common;
use common::{MAC, ap};
use fujimod_emulator_parts_cyw43455::{
    backplane::Backplane,
    sdio::Sdio,
    station::Station,
    wire::{self, Channel, SdpcmHeader},
};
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
        cmd53(true, 2, true, false, FIFO, 4),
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
