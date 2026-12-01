use super::*;
use fujimod_emulator_devices::bus::InterruptLine;
use fujimod_emulator_devices::{exr2::gpio, test_host::TestHost};
const MS: u64 = 12_000;
const P9: Pin = Pin { port: 0, pin: 9 };
const P6: Pin = Pin { port: 0, pin: 6 };
fn model() -> (ContactCam, gpio::Gpio, gpio::Pads, Level, TestHost) {
    let mut levels = [0; 16];
    levels[0] = (1 << 9) | (1 << 6);
    let gpio = gpio::Gpio::new(
        gpio::Options {
            input_levels: levels,
            output_levels: vec![],
            high_port_input_levels: None,
        },
        gpio::Wiring {
            irqs: vec![
                gpio::InputIrq {
                    pin: P9,
                    edge: gpio::Edge::Both,
                    outputs: vec![InterruptLine::Core { core: 0, line: 17 }],
                },
                gpio::InputIrq {
                    pin: P6,
                    edge: gpio::Edge::Falling,
                    outputs: vec![InterruptLine::Core { core: 0, line: 14 }],
                },
            ],
        },
    )
    .unwrap();
    let pads = gpio.pads();
    let release = Level::new(false);
    // The 12 MHz positions of the catalog part `xe2s-acquisition-contacts`.
    let position = |ms: f64, contacts| Position {
        run_ticks: (ms * MS as f64) as u64,
        contacts,
    };
    let model = ContactCam::new(
        Options {
            drive: [Pin { port: 1, pin: 1 }, Pin { port: 1, pin: 2 }],
            contacts: [P9, P6],
            run_drive: 1,
            hold_drives: vec![0, 3],
            release_drives: vec![0, 3],
            positions: vec![
                position(0., [false, false]),
                position(27.5, [false, true]),
                position(43.75, [true, true]),
                position(62.5, [false, true]),
            ],
            initial_run_ticks: 525_000,
            latch_overrun_ticks: 30_000,
            release_ticks: 75_000,
        },
        Wiring {
            pins: Box::new(pads.clone()),
            release: Some(release.clone()),
        },
    )
    .unwrap();
    (model, gpio, pads, release, TestHost::new())
}
fn drive(gpio: &mut gpio::Gpio, h: &mut TestHost, code: u32) {
    let mut cx = h.cx();
    gpio.write(
        &mut cx,
        gpio::BASE + 0x40,
        4,
        ((6 << 16) | (code << 1)).into(),
    );
    assert!(cx.take_refusal().is_none());
}
fn tick(model: &mut ContactCam, h: &mut TestHost) -> Result<(), String> {
    let mut cx = h.cx();
    model.advance(&mut cx);
    cx.take_refusal().map_or(Ok(()), Err)
}
/// Run the part to `at`, stopping at each of its deadlines on the way.
fn run_to(model: &mut ContactCam, h: &mut TestHost, at: u64) {
    while let Some(due) = model.next_deadline(h.now).filter(|&due| due <= at) {
        h.now = due;
        tick(model, h).unwrap();
    }
    h.now = at;
}
fn contacts(pads: &gpio::Pads) -> (bool, bool) {
    (pads.input_level(P9).unwrap(), pads.input_level(P6).unwrap())
}
/// X-E2S camera, 1/15 single and continuous stills sampled every 2.5 ms:
/// from charged, drive 1 opens pin 9 after 17.5-20 ms; pin 6 opens 5-7.5 ms
/// after comparator 0's output falls; from exposed, drive 1 closes pin 6 after
/// 27.5 ms and pin 9 after 42.5-45 ms. The firmware reacted within one sample
/// to pin 9 opening and closing (line 17) and to pin 6 opening (line 14).
/// Comparator 0's output rising under drive 3 left pin 6 closed.
#[test]
fn xe2s_card46_release_curtain_and_charge_cycle() {
    let (mut m, mut gpio, pads, release, mut h) = model();
    assert_eq!(m.next_deadline(0), None);
    assert_eq!(contacts(&pads), (true, true));
    drive(&mut gpio, &mut h, 1);
    run_to(&mut m, &mut h, 18 * MS);
    assert_eq!(contacts(&pads), (true, true));
    run_to(&mut m, &mut h, 19 * MS);
    assert_eq!(contacts(&pads), (false, true));
    assert_eq!(h.irqs.len(), 1);
    drive(&mut gpio, &mut h, 3);
    release.drive(true);
    run_to(&mut m, &mut h, 41 * MS);
    assert_eq!(contacts(&pads), (false, true));
    drive(&mut gpio, &mut h, 0);
    run_to(&mut m, &mut h, 100 * MS);
    assert_eq!(m.next_deadline(h.now), None);
    release.drive(false);
    run_to(&mut m, &mut h, 106 * MS);
    assert_eq!(contacts(&pads), (false, true));
    run_to(&mut m, &mut h, 107 * MS);
    assert_eq!(contacts(&pads), (false, false));
    assert_eq!(h.irqs.len(), 2);
    drive(&mut gpio, &mut h, 1);
    run_to(&mut m, &mut h, 134 * MS);
    assert_eq!(contacts(&pads), (false, false));
    run_to(&mut m, &mut h, 135 * MS);
    assert_eq!(contacts(&pads), (false, true));
    run_to(&mut m, &mut h, 150 * MS);
    assert_eq!(contacts(&pads), (false, true));
    run_to(&mut m, &mut h, 151 * MS);
    assert_eq!(contacts(&pads), (true, true));
    assert_eq!(h.irqs.len(), 3);
    drive(&mut gpio, &mut h, 3);
    run_to(&mut m, &mut h, 166 * MS);
    drive(&mut gpio, &mut h, 1);
    run_to(&mut m, &mut h, 184 * MS);
    assert_eq!(contacts(&pads), (true, true));
    run_to(&mut m, &mut h, 185 * MS);
    assert_eq!(contacts(&pads), (false, true));
    assert_eq!(m.save()["state"]["transitions"], 5);
}
#[test]
fn held_drive_stops_the_cam_and_keyframes_resume_mid_run() {
    let (mut m, mut gpio, pads, _, mut h) = model();
    drive(&mut gpio, &mut h, 1);
    run_to(&mut m, &mut h, 10 * MS);
    drive(&mut gpio, &mut h, 0);
    run_to(&mut m, &mut h, 500 * MS);
    let saved = m.checkpoint().unwrap();
    let before = m.fingerprint().unwrap();
    drive(&mut gpio, &mut h, 1);
    run_to(&mut m, &mut h, 509 * MS);
    assert_eq!(contacts(&pads), (false, true));
    m.restore_checkpoint(&saved).unwrap();
    assert_eq!(m.fingerprint().unwrap(), before);
    let invalid = fujimod_emulator_devices::checkpoint::Checkpoint::encode(
        m.name(),
        &(
            &m.options,
            State {
                run: u64::MAX,
                ..m.state.clone()
            },
        ),
    )
    .unwrap();
    assert!(m.restore_checkpoint(&invalid).is_err());
    assert_eq!(m.fingerprint().unwrap(), before);
}
#[test]
fn unobserved_motion_refuses() {
    let (mut m, mut gpio, _, _, mut h) = model();
    drive(&mut gpio, &mut h, 2);
    assert!(
        tick(&mut m, &mut h)
            .unwrap_err()
            .contains("no declared motion")
    );
    let (mut m, mut gpio, _, _, mut h) = model();
    drive(&mut gpio, &mut h, 1);
    tick(&mut m, &mut h).unwrap();
    h.now = 60 * MS;
    assert!(
        tick(&mut m, &mut h)
            .unwrap_err()
            .contains("past its release latch")
    );
}
#[test]
fn release_away_from_the_latch_leaves_the_cam_charged() {
    // X-E2S card 49: comparator 0's output rose 2.9 ms into the still-prep
    // frame under drive 0 with the cam charged (pins 9 and 6 closed); pin 6
    // stayed closed until the output fell at the latch.
    let (mut m, mut gpio, pads, release, mut h) = model();
    drive(&mut gpio, &mut h, 0);
    tick(&mut m, &mut h).unwrap();
    release.drive(true);
    run_to(&mut m, &mut h, 10 * MS);
    release.drive(false);
    run_to(&mut m, &mut h, 20 * MS);
    assert_eq!(contacts(&pads), (true, true));
    assert_eq!(m.next_deadline(h.now), None);
}
#[test]
fn xe2s_card49_rise_holds_and_fall_releases_under_drive_0_or_3() {
    // X-E2S card 49 (1/250, CL): comparator 0's output rose under drive 3,
    // the drive went to 0 30 ms later, and pin 6 stayed closed until the
    // output fell. In the single still the fall came under drive 3 and pin 6
    // opened 4.8-7.3 ms later, before drive 0.
    let (mut m, mut gpio, pads, release, mut h) = model();
    drive(&mut gpio, &mut h, 1);
    run_to(&mut m, &mut h, 20 * MS);
    assert_eq!(contacts(&pads), (false, true));
    drive(&mut gpio, &mut h, 3);
    tick(&mut m, &mut h).unwrap();
    release.drive(true);
    run_to(&mut m, &mut h, 50 * MS);
    drive(&mut gpio, &mut h, 0);
    run_to(&mut m, &mut h, 250 * MS);
    assert_eq!(contacts(&pads), (false, true));
    drive(&mut gpio, &mut h, 3);
    tick(&mut m, &mut h).unwrap();
    release.drive(false);
    run_to(&mut m, &mut h, 256 * MS);
    assert_eq!(contacts(&pads), (false, true));
    run_to(&mut m, &mut h, 257 * MS);
    assert_eq!(contacts(&pads), (false, false));
}
