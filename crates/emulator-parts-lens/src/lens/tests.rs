use super::*;
use fujimod_emulator_devices::bus::InterruptLine;
use fujimod_emulator_devices::exr2::pulse::{
    Options as PulseOptions, PulseUnit, Wiring as PulseWiring,
};
use fujimod_emulator_devices::parts::pins::{Pin, Pins};
use fujimod_emulator_devices::test_host::TestHost;
use fujimod_emulator_parts_io::spi::{Endpoint, Shift};

struct TestPins;

impl Pins for TestPins {
    fn output_level(&self, _: Pin) -> Result<Option<bool>, String> {
        Ok(Some(false))
    }

    fn input(&mut self, _: &mut Cx<'_>, _: Pin, _: bool) -> Result<(), String> {
        Ok(())
    }
}

fn motor() -> MotorOptions {
    MotorOptions {
        initial_position: 0,
        travel_limits: [-100, 100],
        boundary: TravelBoundary::Refuse,
        ticks_per_step: 1_000,
        settle_ticks: 4_000,
        home: None,
        counters: Vec::new(),
    }
}

fn unit() -> LensUnit {
    let pulse = PulseUnit::new(
        PulseOptions {
            counter_channels: Vec::new(),
            timer_channels: Vec::new(),
            one_shot_channels: Vec::new(),
            counter_readback_channels: vec![],
            free_running_channels: vec![],
            mirrored_irqs: vec![],
            quadrature: false,
            initial_phase: 0,
            capture_channel: None,
            counts_per_tick: 1,
        },
        PulseWiring { irqs: [None; 12] },
    )
    .unwrap();
    LensUnit::new(
        Options {
            protocol: Protocol::Banked {
                positive_direction_high: true,
                stop_response: StopResponse::Silent,
                clock: [BankedClock::Fixed; 2],
            },
            motors: [motor(), motor()],
            encoder: None,
            zoom: None,
        },
        Wiring {
            pulses: pulse.pins(),
            gpio: Box::new(TestPins),
            completion: [
                InterruptLine::Core { core: 0, line: 14 },
                InterruptLine::Core { core: 0, line: 12 },
            ],
            position: None,
        },
    )
    .unwrap()
}

fn transmit(unit: &mut LensUnit, host: &mut TestHost, word: u16, at: u64) {
    host.now = at;
    let mut cx = host.cx();
    let reply = unit
        .transfer(
            &mut cx,
            Shift {
                word,
                bits: 16,
                receive: false,
            },
            at,
        )
        .unwrap();
    assert_eq!(reply, 0);
    assert_eq!(cx.refusal(), None);
}

#[test]
fn repeated_iris_homing_does_not_shift_later_apertures() {
    let mut unit = unit();
    unit.mechanics.motors[1].options.travel_limits = [0, 78];
    unit.mechanics.motors[1].options.boundary = TravelBoundary::EndStop;
    let aperture = std::sync::Arc::new(std::sync::Mutex::new(0.));
    unit.attach_aperture(aperture.clone(), vec![(6, 16.), (78, 2.8)])
        .unwrap();
    let mut host = TestHost::new();
    let mut drive = |steps: u16, opening: bool| {
        let at = host.now;
        let quantity = steps * 32;
        transmit(&mut unit, &mut host, 0x4400 | quantity & 0x3ff, at);
        transmit(&mut unit, &mut host, 0x4800 | quantity >> 10, at);
        transmit(
            &mut unit,
            &mut host,
            if opening { 0x7e40 } else { 0x7e00 },
            at,
        );
        while let Some(due) = unit.next_deadline(host.now) {
            host.now = due;
            unit.advance(&mut host.cx(), due).unwrap();
        }
        (unit.position(1).unwrap(), *aperture.lock().unwrap())
    };
    assert_eq!(drive(96, true), (78, 2.8 * 2.8));
    assert_eq!(drive(96, true), (78, 2.8 * 2.8));
    assert_eq!(drive(72, false), (6, 256.));
    assert_eq!(host.irqs, [(0, 12); 3]);
}

#[test]
fn zero_quantity_completes_at_frame_end_before_a_later_focus_move() {
    let mut unit = unit();
    let mut host = TestHost::new();

    transmit(&mut unit, &mut host, 0x3e40, 0);
    assert_eq!(unit.position(0), Some(0));
    assert_eq!(unit.next_deadline(0), None);
    assert_eq!(host.irqs, [(0, 14)]);

    transmit(&mut unit, &mut host, 0x04e0, 1_691);
    transmit(&mut unit, &mut host, 0x0800, 1_691);
    transmit(&mut unit, &mut host, 0x3e80, 1_691);
    assert_eq!(unit.position(0), Some(0));
    assert_eq!(unit.next_deadline(1_691), Some(2_691));
    assert_eq!(host.irqs, [(0, 14)]);
}

#[test]
fn nd_filter_coil_pulses_scale_aperture_and_transmission() {
    use std::sync::{Arc, Mutex};
    let mut lens = unit();
    let aperture = Arc::new(Mutex::new(4.0));
    let transmission = Arc::new(Mutex::new(1.0));
    let options = NdOptions {
        register: 0xd400,
        insert_mask: 0x80,
        remove_mask: 0x100,
        factor: 8.0,
    };
    assert!(
        lens.attach_nd(
            NdOptions {
                remove_mask: 0x80,
                ..options
            },
            aperture.clone(),
            transmission.clone()
        )
        .is_err()
    );
    lens.attach_nd(options, aperture.clone(), transmission.clone())
        .unwrap();
    let state = || (*aperture.lock().unwrap(), *transmission.lock().unwrap());
    lens.nd_write(0xd400, 0x054).unwrap(); // idle
    assert_eq!(state(), (4.0, 1.0));
    lens.nd_write(0xd200, 0x0d4).unwrap(); // other register
    assert_eq!(state(), (4.0, 1.0));
    lens.nd_write(0xd400, 0x0d4).unwrap(); // insert coil
    assert_eq!(state(), (32.0, 8.0));
    lens.nd_write(0xd400, 0x0d4).unwrap(); // already in
    lens.nd_write(0xd400, 0x1d4).unwrap(); // both coils: no move
    assert_eq!(state(), (32.0, 8.0));
    lens.nd_write(0xd400, 0x154).unwrap(); // remove coil
    assert_eq!(state(), (4.0, 1.0));
}
