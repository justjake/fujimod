use super::*;
use fujimod_emulator_devices::Host;
use fujimod_emulator_devices::test_host::recording::RecordingHost;

const IRQ: u32 = 145;
const TICKS: u64 = 30;
const RAM: u64 = 0x1000_0000;

/// A recording host that can pause guest execution and keeps the records.
#[derive(Default)]
struct TestHost {
    inner: RecordingHost,
    pauses: usize,
    records: Vec<Record>,
}

impl Host for TestHost {
    fn now(&self) -> u64 {
        self.inner.now
    }
    fn request_pause(&mut self) -> Result<(), String> {
        self.pauses += 1;
        Ok(())
    }
    fn schedule(&mut self, device: usize, at: u64, token: u64) {
        self.inner.schedule(device, at, token);
    }
    fn set_irq(&mut self, line: u32, level: bool) {
        self.inner.set_irq(line, level);
    }
    fn raise_irq(&mut self, cpu: usize, line: u32) -> Result<(), String> {
        self.inner.raise_irq(cpu, line)
    }
    fn ram_read(&self, address: u64, out: &mut [u8]) -> Result<(), String> {
        self.inner.ram_read(address, out)
    }
    fn ram_write(&mut self, address: u64, bytes: &[u8]) -> Result<(), String> {
        self.inner.ram_write(address, bytes)
    }
    fn record(&mut self, record: Record) {
        self.records.push(record);
    }
}

fn host() -> TestHost {
    let mut host = TestHost::default();
    host.inner.ram = vec![0; 0x1000];
    host.inner.ram_base = RAM;
    host
}

/// One access that must not refuse; reads return the value.
fn access(d: &mut Dsp, h: &mut TestHost, a: u64, size: u8, v: Option<u64>) -> u64 {
    let mut cx = Cx::new(h, 0, 0, 0);
    let r = match v {
        Some(v) => {
            d.write(&mut cx, a, size, v);
            0
        }
        None => d.read(&mut cx, a, size),
    };
    assert!(cx.refusal().is_none(), "{a:#x}: {:?}", cx.refusal());
    r
}

fn write(d: &mut Dsp, h: &mut TestHost, a: u64, v: u32) {
    access(d, h, a, 4, Some(v.into()));
}

fn read(d: &mut Dsp, h: &mut TestHost, a: u64) -> u32 {
    access(d, h, a, 4, None) as u32
}

/// The refusal an access makes, if any.
fn refusal(d: &mut Dsp, h: &mut TestHost, a: u64, size: u8, v: Option<u64>) -> Option<String> {
    let mut cx = Cx::new(h, 0, 0, 0);
    match v {
        Some(v) => d.write(&mut cx, a, size, v),
        None => {
            d.read(&mut cx, a, size);
        }
    }
    cx.take_refusal()
}

fn advance(d: &mut Dsp, h: &mut TestHost, now: u64) {
    h.inner.now = now;
    let mut cx = Cx::new(h, 0, 0, 0);
    d.advance(&mut cx);
    assert!(cx.refusal().is_none(), "{:?}", cx.refusal());
}

fn halt(d: &mut Dsp, h: &mut TestHost) {
    let system = read(d, h, SYSTEM);
    write(d, h, SYSTEM, system | HALT);
    write(d, h, SYSTEM, system & !HALT);
}

/// The driver's load: power-up words, the row registers, the reset pulse.
fn load(d: &mut Dsp, h: &mut TestHost) {
    write(d, h, GATES, 0xffff_0000);
    write(d, h, SYSTEM, 1);
    write(d, h, SYSTEM, 1 | 4);
    write(d, h, SYSTEM, 1 | 4 | CORE_RESET);
    for a in CLOCK {
        let v = read(d, h, a);
        write(d, h, a, v | 0x20);
    }
    write(d, h, PROGRAM, 0x0040_1400);
    write(d, h, CONTROL + 0x10, 0x0040_1400);
    write(d, h, MEMORY_TYPE, 0);
    write(d, h, CONTROL, 0);
    write(d, h, CONTROL + 0x14, 0x0040_8000);
    write(d, h, CONTROL + 0x18, 0);
    write(d, h, CONTROL + 0x08, 0x030c_000c);
    write(d, h, SYSTEM, 1);
    assert_eq!(read(d, h, STATUS) & 2, 0);
    write(d, h, SYSTEM, 0);
}

/// The driver's submit: banks, command words, job pointer, ready poll, go.
fn submit(d: &mut Dsp, h: &mut TestHost) {
    write(d, h, BANKS[0], 1);
    write(d, h, BANKS[1], 3);
    access(d, h, CONTROL + 0x40, 4, Some(0x1234_5678));
    write(d, h, CONTROL + 0x1c, 0x40);
    let control = read(d, h, CONTROL);
    assert_eq!(control & READY, READY);
    write(d, h, CONTROL, control | RUN);
}

/// A host result in the documented layout.
fn result(outcome: u8, ticks: u64, local: &[(u32, &[u8])], dram: &[(u64, &[u8])]) -> Vec<u8> {
    let mut out = vec![outcome];
    out.extend(ticks.to_le_bytes());
    out.extend((local.len() as u32).to_le_bytes());
    for (offset, bytes) in local {
        out.extend(offset.to_le_bytes());
        out.extend((bytes.len() as u32).to_le_bytes());
        out.extend(*bytes);
    }
    out.extend((dram.len() as u32).to_le_bytes());
    for (address, bytes) in dram {
        out.extend(address.to_le_bytes());
        out.extend((bytes.len() as u32).to_le_bytes());
        out.extend(*bytes);
    }
    out
}

fn complete(d: &mut Dsp, h: &mut TestHost, id: u64, bytes: &[u8]) -> Result<(), String> {
    let mut cx = Cx::new(h, usize::MAX, 0, 0);
    d.complete_host_request(&mut cx, id, bytes)
}

fn names(h: &TestHost) -> Vec<&str> {
    h.records.iter().map(|r| r.name.as_ref()).collect()
}

#[test]
fn a_stand_in_command_finishes_after_its_ticks_and_holds_its_interrupt_until_halted() {
    let mut d = Dsp::new(IRQ, TICKS, Core::StandIn).unwrap();
    let mut h = host();
    assert_eq!(d.test_intervention(), None);
    load(&mut d, &mut h);
    submit(&mut d, &mut h);
    assert_eq!(read(&mut d, &mut h, CONTROL) & RUN, RUN);
    assert_eq!(d.next_deadline(0), Some(TICKS));
    assert!(!d.has_host_request() && d.take_host_request().is_none());
    assert_eq!(h.pauses, 0);
    // Not yet due.
    advance(&mut d, &mut h, TICKS - 1);
    assert!(h.inner.irqs.is_empty());
    advance(&mut d, &mut h, TICKS);
    assert_eq!(h.inner.irqs.last(), Some(&(IRQ, true)));
    assert_eq!(d.next_deadline(TICKS), None);
    // Bit 0 reads set until the halt; the halt drops the line.
    assert_eq!(read(&mut d, &mut h, CONTROL) & RUN, 0);
    let system = read(&mut d, &mut h, SYSTEM);
    write(&mut d, &mut h, SYSTEM, system | HALT);
    assert_eq!(h.inner.irqs.last(), Some(&(IRQ, false)));
    write(&mut d, &mut h, SYSTEM, system & !HALT);
    assert_eq!(names(&h), ["XP4 DSP job started", "XP4 DSP job completed"]);
    // A second job after the halt.
    submit(&mut d, &mut h);
    advance(&mut d, &mut h, 2 * TICKS);
    assert_eq!(d.save()["commands"], 2);
    assert_eq!(d.save()["core"], "stand-in");
}

#[test]
fn local_memory_takes_every_access_size_across_the_window() {
    let mut d = Dsp::new(IRQ, TICKS, Core::StandIn).unwrap();
    let mut h = host();
    for (offset, size, value) in [
        (0x40u64, 1u8, 0xa5u64),
        (0x41, 2, 0xbeef),
        (0x43, 4, 0x0123_4567),
        (0x58, 8, 0x0123_4567_89ab_cdef),
        (0x7ff8, 8, 0xfeed_f00d_cafe_d00d),
        (0x7fff, 1, 0x5a),
    ] {
        access(&mut d, &mut h, CONTROL + offset, size, Some(value));
        assert_eq!(access(&mut d, &mut h, CONTROL + offset, size, None), value);
    }
    // Little-endian bytes: the double word at 0x58 reads as two words.
    assert_eq!(read(&mut d, &mut h, CONTROL + 0x5c), 0x0123_4567);
    // The constant tables of the submits: 0xc00 bytes at 0x4f8 and 0xa00
    // bytes at 0x500, copied with word stores.
    for (start, length) in [(0x4f8u64, 0xc00u64), (0x500, 0xa00)] {
        for o in (0..length).step_by(4) {
            write(
                &mut d,
                &mut h,
                CONTROL + start + o,
                (o as u32) ^ 0x5a5a_0000,
            );
        }
        assert_eq!(
            read(&mut d, &mut h, CONTROL + start + length - 4),
            ((length - 4) as u32) ^ 0x5a5a_0000
        );
    }
    let buffer = d.diagnostic_buffer("local-memory").unwrap();
    assert_eq!(buffer.len(), 0x7fc0);
    assert_eq!(buffer[0], 0xa5);
    assert_eq!(buffer[0x7fff - 0x40], 0x5a);
}

#[test]
fn the_banks_and_memory_type_hold_their_two_bits() {
    let mut d = Dsp::new(IRQ, TICKS, Core::StandIn).unwrap();
    let mut h = host();
    for a in [MEMORY_TYPE, BANKS[0], BANKS[1]] {
        write(&mut d, &mut h, a, 3);
        assert_eq!(read(&mut d, &mut h, a), 3);
        let error = refusal(&mut d, &mut h, a, 4, Some(4)).unwrap();
        assert!(error.contains("outside 0x3"), "{error}");
    }
    let windows = d.windows();
    for a in [MEMORY_TYPE, BANKS[0], BANKS[1]] {
        assert!(windows.contains(&(a, a + 4)), "{a:#x}");
    }
    assert!(windows.contains(&(CONTROL, CONTROL + 0x8000)));
}

#[test]
fn undeclared_words_sizes_and_bits_refuse() {
    let mut d = Dsp::new(IRQ, TICKS, Core::StandIn).unwrap();
    let mut h = host();
    for (a, size, v) in [
        (CONTROL + 0x04, 4, 0),
        (CONTROL + 0x0c, 4, 0),
        (CONTROL + 0x20, 4, 0),
        (CONTROL + 0x3c, 4, 0),
        (CONTROL, 4, 2),
        (CONTROL + 0x10, 2, 0),
        (CLOCK[0], 4, 0x10000),
        (SYSTEM, 4, 0x10),
        (0xfff4_a764, 4, 0),
        // Past the end of local memory.
        (CONTROL + 0x7ffc, 8, 0),
        (CONTROL + 0x8000, 4, 0),
        // Wider than eight bytes.
        (CONTROL + 0x40, 16, 0),
    ] {
        assert!(
            refusal(&mut d, &mut h, a, size, Some(v)).is_some(),
            "{a:#x} {size} {v:#x}"
        );
    }
    assert!(refusal(&mut d, &mut h, CONTROL + 0x3c, 4, None).is_some());
    assert!(refusal(&mut d, &mut h, CONTROL + 0x7fff, 2, None).is_some());
}

#[test]
fn go_before_the_halt_or_while_core_reset_is_held_refuses() {
    let mut d = Dsp::new(IRQ, TICKS, Core::StandIn).unwrap();
    let mut h = host();
    submit(&mut d, &mut h);
    let error = refusal(&mut d, &mut h, CONTROL, 4, Some(1)).unwrap();
    assert!(error.contains("before the last one was halted"), "{error}");
    advance(&mut d, &mut h, TICKS);
    let error = refusal(&mut d, &mut h, CONTROL, 4, Some(1)).unwrap();
    assert!(error.contains("before the last one was halted"), "{error}");
    halt(&mut d, &mut h);
    write(&mut d, &mut h, SYSTEM, CORE_RESET);
    let error = refusal(&mut d, &mut h, CONTROL, 4, Some(1)).unwrap();
    assert!(error.contains("core reset"), "{error}");
}

#[test]
fn a_halt_while_running_has_no_effect() {
    let mut d = Dsp::new(IRQ, TICKS, Core::StandIn).unwrap();
    let mut h = host();
    submit(&mut d, &mut h);
    write(&mut d, &mut h, SYSTEM, HALT);
    assert_eq!(read(&mut d, &mut h, CONTROL) & RUN, RUN);
    assert!(h.inner.irqs.is_empty());
    // The job still completes; the halt still held then does not drop the
    // line until it is written again.
    advance(&mut d, &mut h, TICKS);
    assert_eq!(h.inner.irqs.last(), Some(&(IRQ, true)));
    write(&mut d, &mut h, SYSTEM, HALT);
    assert_eq!(h.inner.irqs.last(), Some(&(IRQ, false)));
}

#[test]
fn core_reset_aborts_a_running_job_and_drops_a_finished_one() {
    let mut d = Dsp::new(IRQ, TICKS, Core::StandIn).unwrap();
    let mut h = host();
    submit(&mut d, &mut h);
    h.inner.now = 10;
    write(&mut d, &mut h, SYSTEM, CORE_RESET);
    assert_eq!(read(&mut d, &mut h, CONTROL) & RUN, 0);
    assert_eq!(d.next_deadline(10), None);
    advance(&mut d, &mut h, TICKS);
    assert!(h.inner.irqs.is_empty(), "an aborted job never completes");
    assert_eq!(d.save()["aborted"], 1);
    assert_eq!(d.save()["commands"], 0);
    write(&mut d, &mut h, SYSTEM, 0);
    // A finished job's interrupt drops on reset, and the next go is accepted.
    submit(&mut d, &mut h);
    advance(&mut d, &mut h, 2 * TICKS);
    assert_eq!(h.inner.irqs.last(), Some(&(IRQ, true)));
    write(&mut d, &mut h, SYSTEM, CORE_RESET);
    assert_eq!(h.inner.irqs.last(), Some(&(IRQ, false)));
    write(&mut d, &mut h, SYSTEM, 0);
    submit(&mut d, &mut h);
    assert_eq!(
        names(&h),
        [
            "XP4 DSP job started",
            "XP4 DSP job aborted by core reset",
            "XP4 DSP job started",
            "XP4 DSP job completed",
            "XP4 DSP finished job reset before its halt",
            "XP4 DSP job started",
        ]
    );
}

#[test]
fn a_reference_job_publishes_its_words_and_local_memory_and_applies_its_writes_at_the_deadline() {
    let mut d = Dsp::new(IRQ, TICKS, Core::Reference).unwrap();
    let mut h = host();
    assert_eq!(d.test_intervention(), Some(REFERENCE_INTERVENTION));
    assert_eq!(d.save()["test_intervention"], REFERENCE_INTERVENTION);
    load(&mut d, &mut h);
    access(&mut d, &mut h, CONTROL + 0x2700, 4, Some(0x0bad_cafe));
    h.inner.now = 100;
    submit(&mut d, &mut h);
    assert_eq!(h.pauses, 1);
    assert!(d.has_host_request());
    // Running while the host computes; no deadline until it answers.
    assert_eq!(read(&mut d, &mut h, CONTROL) & RUN, RUN);
    assert_eq!(d.next_deadline(100), None);
    let checkpoint = d.checkpoint().unwrap_err();
    assert!(checkpoint.contains("pending host request"), "{checkpoint}");

    let request = d.take_host_request().unwrap();
    assert!(d.take_host_request().is_none(), "published once");
    assert_eq!(request.kind, JOB_REQUEST);
    let p = &request.payload;
    assert_eq!(p.len(), 8 + 4 * 9 + 0x7fc0);
    assert_eq!(u64::from_le_bytes(p[0..8].try_into().unwrap()), 100);
    let words: Vec<u32> = p[8..44]
        .chunks(4)
        .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
        .collect();
    assert_eq!(
        words,
        [
            0x030c_000c,
            0x0040_1400,
            0x0040_8000,
            0,
            0x40,
            0x0040_1400,
            0,
            1,
            3
        ]
    );
    let local = &p[44..];
    assert_eq!(&local[0..4], &0x1234_5678u32.to_le_bytes(), "command words");
    assert_eq!(
        &local[0x2700 - 0x40..0x2704 - 0x40],
        &0x0bad_cafeu32.to_le_bytes()
    );

    // A wrong request id, and malformed results, refuse and keep the request.
    assert!(complete(&mut d, &mut h, request.id + 1, &result(0, 5, &[], &[])).is_err());
    for bad in [
        result(0, 0, &[], &[]),
        result(1, 5, &[], &[]),
        result(1, 0, &[(0x80, &[1][..])], &[]),
        result(2, 5, &[], &[]),
        result(0, 5, &[(0x3c, &[1, 2, 3, 4][..])], &[]),
        result(0, 5, &[(0x7ffe, &[1, 2, 3][..])], &[]),
        result(0, 5, &[(0x80, &[][..])], &[]),
        result(0, 5, &[], &[])[..10].to_vec(),
        [result(0, 5, &[], &[]), vec![0]].concat(),
    ] {
        assert!(
            complete(&mut d, &mut h, request.id, &bad).is_err(),
            "{bad:?}"
        );
    }
    assert!(d.has_host_request());

    let output = [0x11u8, 0x22, 0x33, 0x44];
    complete(
        &mut d,
        &mut h,
        request.id,
        &result(
            0,
            50,
            &[(0x80, &output[..])],
            &[(RAM + 0x100, &[9, 8, 7][..])],
        ),
    )
    .unwrap();
    assert!(!d.has_host_request());
    assert_eq!(d.next_deadline(100), Some(150));
    // Nothing is visible before the deadline.
    advance(&mut d, &mut h, 149);
    assert_eq!(read(&mut d, &mut h, CONTROL + 0x80), 0);
    assert_eq!(h.inner.bytes(RAM + 0x100, 3).unwrap(), [0, 0, 0]);
    assert!(h.inner.irqs.is_empty());
    // A checkpoint taken now restores the pending writes.
    let saved = d.checkpoint().unwrap();
    advance(&mut d, &mut h, 150);
    assert_eq!(read(&mut d, &mut h, CONTROL + 0x80), 0x4433_2211);
    assert_eq!(h.inner.bytes(RAM + 0x100, 3).unwrap(), [9, 8, 7]);
    assert_eq!(h.inner.irqs.last(), Some(&(IRQ, true)));
    halt(&mut d, &mut h);
    assert_eq!(h.inner.irqs.last(), Some(&(IRQ, false)));

    let mut other = Dsp::new(IRQ, TICKS, Core::Reference).unwrap();
    other.restore_checkpoint(&saved).unwrap();
    assert_eq!(other.next_deadline(149), Some(150));
    let mut h2 = host();
    assert_eq!(
        access(&mut other, &mut h2, CONTROL + 0x2700, 4, None),
        0x0bad_cafe
    );
    advance(&mut other, &mut h2, 150);
    assert_eq!(h2.inner.bytes(RAM + 0x100, 3).unwrap(), [9, 8, 7]);
    assert_eq!(read(&mut other, &mut h2, CONTROL + 0x80), 0x4433_2211);
    // The stand-in core cannot take a checkpoint with pending writes.
    let stand_in = Dsp::new(IRQ, TICKS, Core::StandIn).unwrap();
    assert!(stand_in.validate_checkpoint(&saved).is_err());

    assert_eq!(
        names(&h),
        [
            "XP4 DSP job started",
            "XP4 DSP reference job result",
            "XP4 DSP job completed",
        ]
    );
    let started = &h.records[0];
    assert!(
        started
            .fields
            .iter()
            .any(|(k, v)| k == "core" && *v == Field::constant("reference"))
    );
    assert!(
        started
            .fields
            .iter()
            .any(|(k, v)| k == "bank_1" && *v == Field::hex(3))
    );
}

#[test]
fn a_reference_job_that_never_completes_runs_until_core_reset() {
    let mut d = Dsp::new(IRQ, TICKS, Core::Reference).unwrap();
    let mut h = host();
    submit(&mut d, &mut h);
    let request = d.take_host_request().unwrap();
    complete(&mut d, &mut h, request.id, &result(1, 0, &[], &[])).unwrap();
    assert_eq!(d.next_deadline(0), None);
    // The handler's stop spins: the halt has no effect.
    write(&mut d, &mut h, SYSTEM, HALT);
    advance(&mut d, &mut h, 1_000_000);
    assert_eq!(read(&mut d, &mut h, CONTROL) & RUN, RUN);
    // The checkpoint of a job that never completes restores it.
    let saved = d.checkpoint().unwrap();
    let mut other = Dsp::new(IRQ, TICKS, Core::Reference).unwrap();
    other.restore_checkpoint(&saved).unwrap();
    assert_eq!(read(&mut other, &mut h, CONTROL) & RUN, RUN);
    // Core reset ends it; nothing completes later.
    write(&mut d, &mut h, SYSTEM, HALT | CORE_RESET);
    assert_eq!(read(&mut d, &mut h, CONTROL) & RUN, 0);
    assert!(h.inner.irqs.is_empty());
    assert_eq!(d.save()["aborted"], 1);
    write(&mut d, &mut h, SYSTEM, 0);
    // The next job publishes a new request.
    submit(&mut d, &mut h);
    assert_eq!(d.take_host_request().unwrap().id, request.id + 1);
}

#[test]
fn a_reference_completion_after_the_halt_raises_the_line_late() {
    // A long job: the driver's timeout passes first, and the late
    // completion still raises the line, which the next halt drops.
    let mut d = Dsp::new(IRQ, TICKS, Core::Reference).unwrap();
    let mut h = host();
    submit(&mut d, &mut h);
    let request = d.take_host_request().unwrap();
    complete(&mut d, &mut h, request.id, &result(0, 1_000, &[], &[])).unwrap();
    advance(&mut d, &mut h, 999);
    assert_eq!(read(&mut d, &mut h, CONTROL) & RUN, RUN);
    advance(&mut d, &mut h, 1_000);
    assert_eq!(h.inner.irqs.last(), Some(&(IRQ, true)));
    halt(&mut d, &mut h);
    assert_eq!(h.inner.irqs.last(), Some(&(IRQ, false)));
}

#[test]
fn a_reference_dram_write_outside_ram_refuses_at_completion() {
    let mut d = Dsp::new(IRQ, TICKS, Core::Reference).unwrap();
    let mut h = host();
    submit(&mut d, &mut h);
    let request = d.take_host_request().unwrap();
    complete(
        &mut d,
        &mut h,
        request.id,
        &result(0, 5, &[], &[(0x10, &[1][..])]),
    )
    .unwrap();
    h.inner.now = 5;
    let mut cx = Cx::new(&mut h, 0, 0, 0);
    d.advance(&mut cx);
    let error = cx.take_refusal().unwrap();
    assert!(error.contains("DRAM write"), "{error}");
}

#[test]
fn checkpoints_round_trip_local_memory_as_one_blob_and_validate_state() {
    let mut d = Dsp::new(IRQ, TICKS, Core::StandIn).unwrap();
    let mut h = host();
    access(
        &mut d,
        &mut h,
        CONTROL + 0x7ff0,
        8,
        Some(0x0102_0304_0506_0708),
    );
    write(&mut d, &mut h, PROGRAM, 0x0040_1400);
    submit(&mut d, &mut h);
    let saved = d.checkpoint().unwrap();
    assert_eq!(saved.blobs().len(), 1);
    assert_eq!(saved.blobs()[0].len(), 0x7fc0);
    let mut other = Dsp::new(IRQ, TICKS, Core::StandIn).unwrap();
    other.restore_checkpoint(&saved).unwrap();
    assert_eq!(other.fingerprint().unwrap(), d.fingerprint().unwrap());
    assert_eq!(
        access(&mut other, &mut h, CONTROL + 0x7ff0, 8, None),
        0x0102_0304_0506_0708
    );
    assert_eq!(read(&mut other, &mut h, PROGRAM), 0x0040_1400);
    assert_eq!(other.next_deadline(0), Some(TICKS));
    // A wrong blob length refuses.
    let short = saved.clone().with_blobs(vec![Arc::from(&[0u8; 16][..])]);
    assert!(other.validate_checkpoint(&short).is_err());
    // The diagnostic state reports local memory by its extent only.
    let state = d.save();
    assert_eq!(
        state["local_memory"],
        json!({"offset": 0x40, "bytes": 0x7fc0})
    );
    assert!(state.to_string().len() < 1024);
}
