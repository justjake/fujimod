//! SPI2 (FFF84080) accepts a receive transport and returns the byte a
//! register-file endpoint drives when the addressed register is read.
use super::*;
use fujimod_emulator_devices::Cx;
use fujimod_emulator_devices::parts::pins::{Pin, Pins, Selection};
use fujimod_emulator_devices::test_host::{TestHost, advance, read, write};
use fujimod_emulator_parts_io::spi::{RegisterFile, RegisterOptions};

const BASE: u64 = 0xfff84080;

/// Port 4 pin 0 is the chip select of the attached part and is active low.
struct TestPins;

impl Pins for TestPins {
    fn output_level(&self, pin: Pin) -> Result<Option<bool>, String> {
        Ok(matches!(pin, Pin { port: 4, pin: 0 }).then_some(false))
    }

    fn input(&mut self, _: &mut Cx<'_>, _: Pin, _: bool) -> Result<(), String> {
        Ok(())
    }
}

fn channel() -> SerialChannel {
    SerialChannel::new(
        Options {
            base: BASE,
            transports: vec![Transport {
                control: 0xe0,
                configuration: 6,
                bits: 16,
                receive: true,
            }],
            selection: vec![Selection {
                pin: Pin { port: 4, pin: 0 },
                high: false,
            }],
            transfer_ticks: 4,
            queue: Queue::Single,
        },
        Wiring {
            pins: Box::new(TestPins),
            endpoint: Box::new(
                RegisterFile::new(RegisterOptions {
                    registers: vec![(0x60, 0x22)],
                    readable: true,
                    status_registers: vec![0x60],
                    clock: None,
                })
                .unwrap(),
            ),
        },
    )
    .unwrap()
}

#[test]
fn spi2_reads_a_register_through_a_receive_transport() {
    let mut device = channel();
    let mut host = TestHost::new();
    // The declared receive transport is control 0xE0 with configuration 6.
    write(&mut device, &mut host, BASE, 0xe0);
    write(&mut device, &mut host, BASE + 4, 6);
    // One 16-bit frame: write bit15 clear reads address 0x60.
    write(&mut device, &mut host, BASE + 0x1c, 0x6000);
    assert_eq!(device.next_deadline(host.now), Some(4));
    advance(&mut device, &mut host, 4);
    assert_eq!(device.next_deadline(host.now), None);
    // The reply lands in the channel RX register once the frame completes.
    assert_eq!(read(&mut device, &mut host, BASE + 0x18) & 0xff, 0x22);
}

#[test]
fn channels_sit_on_the_four_stride_0x40_bases() {
    let options = |base| Options {
        base,
        transports: vec![Transport {
            control: 0xe0,
            configuration: 0x30002,
            bits: 16,
            receive: false,
        }],
        selection: vec![Selection {
            pin: Pin { port: 2, pin: 6 },
            high: false,
        }],
        transfer_ticks: 4,
        queue: Queue::Single,
    };
    let wiring = || Wiring {
        pins: Box::new(TestPins),
        endpoint: Box::new(
            RegisterFile::new(RegisterOptions {
                registers: vec![],
                readable: false,
                status_registers: vec![],
                clock: None,
            })
            .unwrap(),
        ),
    };
    for base in [0xfff84000, 0xfff84040, 0xfff84080, 0xfff840c0] {
        assert!(SerialChannel::new(options(base), wiring()).is_ok());
    }
    for base in [0xfff84020, 0xfff84100] {
        assert!(SerialChannel::new(options(base), wiring()).is_err());
    }
}

fn word_channel() -> SerialChannel {
    use fujimod_emulator_parts_io::word_registers::{WordRegisterOptions, WordRegisters};
    let mut device = channel();
    device.wiring.endpoint = Box::new(
        WordRegisters::new(WordRegisterOptions {
            registers: vec![(1, 0), (2, 0)],
            ready_bits: vec![],
            command_bits: vec![],
        })
        .unwrap(),
    );
    device
}

fn frame(device: &mut SerialChannel, host: &mut TestHost, word: u32) -> u64 {
    write(device, host, BASE + 0x1c, word);
    advance(device, host, host.now + 4);
    read(device, host, BASE + 0x18) & 0xffff
}

#[test]
fn clearing_the_transfer_enable_ends_a_multi_frame_command() {
    let mut device = word_channel();
    let mut host = TestHost::new();
    write(&mut device, &mut host, BASE + 4, 6);
    write(&mut device, &mut host, BASE, 0xe0);
    for word in [0x8001, 0x0002, 0x0003, 0x0004, 0x0005] {
        frame(&mut device, &mut host, word);
    }
    write(&mut device, &mut host, BASE, 0x60);
    write(&mut device, &mut host, BASE, 0xe0);
    let replies: Vec<u64> = [0x0002, 0, 0]
        .into_iter()
        .map(|word| frame(&mut device, &mut host, word))
        .collect();
    assert_eq!(replies, [0, 4, 5]);
    write(&mut device, &mut host, BASE, 0x60);
}

#[test]
fn closing_inside_a_register_refuses() {
    let mut device = word_channel();
    let mut host = TestHost::new();
    write(&mut device, &mut host, BASE + 4, 6);
    write(&mut device, &mut host, BASE, 0xe0);
    for word in [0x8001, 0x0002] {
        frame(&mut device, &mut host, word);
    }
    let mut cx = host.cx();
    device.write(&mut cx, BASE, 4, 0x60);
    assert!(cx.refusal().is_some());
}
