use super::*;
use fujimod_emulator_devices::Host;
#[derive(Default)]
struct TestHost {
    now: u64,
    levels: Vec<(u32, bool)>,
    records: Vec<Record>,
    raised: Vec<(usize, u32)>,
}
impl Host for TestHost {
    fn now(&self) -> u64 {
        self.now
    }
    fn schedule(&mut self, _: usize, _: u64, _: u64) {
        panic!("deadline-driven device")
    }
    fn set_irq(&mut self, l: u32, h: bool) {
        self.levels.push((l, h));
    }
    fn raise_irq(&mut self, cpu: usize, line: u32) -> Result<(), String> {
        self.raised.push((cpu, line));
        Ok(())
    }
    fn ram_read(&self, _: u64, _: &mut [u8]) -> Result<(), String> {
        panic!("no DMA")
    }
    fn ram_write(&mut self, _: u64, _: &[u8]) -> Result<(), String> {
        panic!("no DMA")
    }
    fn record(&mut self, r: Record) {
        self.records.push(r);
    }
}
const BASE: u64 = 0x1000;
fn model(peer: Peer) -> ByteI2c {
    ByteI2c::new(
        BASE,
        17,
        Profile {
            reset: VirtualIdleReset {
                ccr: 0,
                adr: 0,
                csr: 0,
                fsr: 0,
            },
            byte_ticks: 7,
            stop_ticks: None,
        },
        peer,
    )
    .unwrap()
}
fn peer() -> Peer {
    Peer::Register(RegisterPeer {
        address: 0x30,
        address_bytes: AddressBytes::One,
        registers: BTreeMap::from([(0x10, 0xa5), (0x11, 0xb6)]),
    })
}
fn write(m: &mut ByteI2c, h: &mut TestHost, o: u64, v: u64) {
    let mut cx = Cx::new(h, 3, 0xabcdef, 4);
    m.write(&mut cx, BASE + o, 1, v);
    assert!(cx.refusal().is_none(), "{:?}", cx.refusal());
}
fn read(m: &mut ByteI2c, h: &mut TestHost, o: u64) -> u64 {
    let mut cx = Cx::new(h, 2, 0x8888, 4);
    let v = m.read(&mut cx, BASE + o, 1);
    assert!(cx.refusal().is_none());
    v
}
fn advance(m: &mut ByteI2c, h: &mut TestHost, at: u64) {
    h.now = at;
    m.advance(&mut Cx::new(h, usize::MAX, 0, 4));
}
fn init(m: &mut ByteI2c, h: &mut TestHost) {
    for (o, v) in [(24, 3), (20, 8), (8, 0x2c), (4, 0x42)] {
        write(m, h, o, v);
    }
}
fn complete(m: &mut ByteI2c, h: &mut TestHost) {
    let at = m.state.pending.as_ref().unwrap().deadline;
    advance(m, h, at);
}
#[test]
fn empty_address_nack_is_timed_not_poll_driven() {
    let mut m = model(Peer::Empty);
    let mut h = TestHost::default();
    init(&mut m, &mut h);
    write(&mut m, &mut h, 16, 0x60);
    write(&mut m, &mut h, 4, 0x52);
    let saved = m.save();
    for _ in 0..100 {
        assert_eq!(read(&mut m, &mut h, 0), 0x80);
    }
    assert_eq!(m.save(), saved);
    advance(&mut m, &mut h, 6);
    assert_eq!(m.save(), saved);
    advance(&mut m, &mut h, 30);
    assert_eq!(read(&mut m, &mut h, 0), 0x99);
    assert_eq!(read(&mut m, &mut h, 4), 0x53);
    assert_eq!(h.levels.last(), Some(&(17, true)));
    let count = h.records.len();
    advance(&mut m, &mut h, 100);
    assert_eq!(h.records.len(), count);
    write(&mut m, &mut h, 4, 0x42);
    assert_eq!(h.levels.last(), Some(&(17, false)));
    assert_eq!(read(&mut m, &mut h, 0) & 0x80, 0x80);
    complete(&mut m, &mut h);
    assert_eq!(read(&mut m, &mut h, 0), 0);
}
#[test]
fn register_peer_write_repeated_start_read_ack_last_nack_stop() {
    let mut m = model(peer());
    let mut h = TestHost::default();
    init(&mut m, &mut h);
    for b in [0x60, 0x10, 0x44] {
        write(&mut m, &mut h, 16, b);
        write(&mut m, &mut h, 4, 0x52);
        complete(&mut m, &mut h);
    }
    assert_eq!(
        m.state.transport.peer,
        Peer::Register(RegisterPeer {
            address: 0x30,
            address_bytes: AddressBytes::One,
            registers: BTreeMap::from([(0x10, 0x44), (0x11, 0xb6)])
        })
    );
    // Readdressing a write transaction selects a pointer again.
    write(&mut m, &mut h, 16, 0x60);
    write(&mut m, &mut h, 4, 0x72);
    complete(&mut m, &mut h);
    write(&mut m, &mut h, 16, 0x10);
    write(&mut m, &mut h, 4, 0x52);
    complete(&mut m, &mut h);
    write(&mut m, &mut h, 16, 0x61);
    write(&mut m, &mut h, 4, 0x72);
    complete(&mut m, &mut h);
    assert_eq!(read(&mut m, &mut h, 0), 0x81); // address event, no data yet
    write(&mut m, &mut h, 4, 0x5a);
    complete(&mut m, &mut h);
    assert_eq!(read(&mut m, &mut h, 16), 0x44);
    assert_eq!(read(&mut m, &mut h, 0), 0x80);
    write(&mut m, &mut h, 4, 0x52);
    complete(&mut m, &mut h);
    assert_eq!(read(&mut m, &mut h, 16), 0xb6);
    assert_eq!(read(&mut m, &mut h, 0), 0x90);
    write(&mut m, &mut h, 4, 0x42);
    complete(&mut m, &mut h);
    assert_eq!(m.state.phase, Phase::Idle);
}
#[test]
fn restating_held_configuration_during_a_transfer_is_not_reconfiguration() {
    let mut m = model(Peer::Empty);
    let mut h = TestHost::default();
    init(&mut m, &mut h);
    write(&mut m, &mut h, 16, 0x60);
    write(&mut m, &mut h, 4, 0x52);
    let held = m.save();
    for (o, v) in [(24, 3), (20, 8), (8, 0x2c), (12, 0)] {
        write(&mut m, &mut h, o, v);
    }
    assert_eq!(m.save(), held);
    let mut cx = Cx::new(&mut h, 0, 0, 4);
    m.write(&mut cx, BASE + 20, 1, 2);
    assert!(cx.refusal().is_some());
    let mut cx = Cx::new(&mut h, 0, 0, 4);
    m.write(&mut cx, BASE + 8, 1, 0x24);
    assert!(cx.refusal().is_some());
    assert_eq!(m.save(), held);
}
#[test]
fn restating_control_during_a_pending_stop_keeps_the_stop() {
    let mut m = model(Peer::Empty);
    let mut h = TestHost::default();
    init(&mut m, &mut h);
    write(&mut m, &mut h, 16, 0x60);
    write(&mut m, &mut h, 4, 0x52);
    complete(&mut m, &mut h);
    write(&mut m, &mut h, 4, 0x42);
    let stopping = m.save();
    write(&mut m, &mut h, 4, 0x42);
    assert_eq!(m.save(), stopping);
    let mut cx = Cx::new(&mut h, 0, 0, 4);
    m.write(&mut cx, BASE + 4, 1, 0x4a);
    assert!(cx.refusal().is_some());
    complete(&mut m, &mut h);
    assert_eq!(read(&mut m, &mut h, 0), 0);
}
#[test]
fn rejected_accesses_do_not_change_state_irq_or_events() {
    let mut m = model(Peer::Empty);
    let mut h = TestHost::default();
    init(&mut m, &mut h);
    for (o, size, v) in [
        (24, 4, 3),
        (1, 1, 0),
        (24, 1, 256),
        (0, 1, 0),
        (12, 1, 1),
        (4, 1, 0x46),
    ] {
        let old = m.save();
        let effects = (h.levels.len(), h.records.len());
        let mut cx = Cx::new(&mut h, 0, 0, 4);
        m.write(&mut cx, BASE + o, size, v);
        assert!(cx.refusal().is_some());
        assert_eq!(m.save(), old);
        assert_eq!((h.levels.len(), h.records.len()), effects);
    }
    write(&mut m, &mut h, 16, 0x60);
    write(&mut m, &mut h, 4, 0x52);
    let old = m.save();
    let mut cx = Cx::new(&mut h, 0, 0, 4);
    m.write(&mut cx, BASE + 20, 1, 2);
    assert!(cx.refusal().is_some());
    assert_eq!(m.save(), old);
}
#[test]
fn recovery_lines_are_explicit_idle_virtual_levels() {
    let mut m = model(Peer::Empty);
    let mut h = TestHost::default();
    for (v, expected) in [(0, 0x30), (1, 0x21), (2, 0x12), (3, 3), (0, 0x30)] {
        write(&mut m, &mut h, 28, v);
        assert_eq!(read(&mut m, &mut h, 28), expected);
    }
    init(&mut m, &mut h);
    write(&mut m, &mut h, 16, 0x60);
    write(&mut m, &mut h, 4, 0x52);
    let saved = m.save();
    let mut cx = Cx::new(&mut h, 0, 0, 4);
    m.write(&mut cx, BASE + 28, 1, 1);
    assert!(cx.refusal().is_some());
    assert_eq!(m.save(), saved);
}
#[test]
fn checkpoints_bind_factory_are_atomic_and_resynchronize_levels() {
    let mut m = model(peer());
    let mut h = TestHost::default();
    init(&mut m, &mut h);
    write(&mut m, &mut h, 16, 0x60);
    write(&mut m, &mut h, 4, 0x52);
    let pending = m.save();
    let mut restored = model(peer());
    restored.restore(&pending).unwrap();
    assert_eq!(restored.next_deadline(2), Some(2));
    advance(&mut restored, &mut h, 2);
    assert_eq!(h.levels.last(), Some(&(17, false)));
    assert_eq!(restored.next_deadline(2), Some(7));
    complete(&mut restored, &mut h);
    let event = restored.save();
    restored.restore(&event).unwrap();
    advance(&mut restored, &mut h, 8);
    assert_eq!(h.levels.last(), Some(&(17, true)));
    let mut corruptions = Vec::new();
    let mut bad = event.clone();
    bad["state"]["pending"] =
        serde_json::json!({"submitted":0,"deadline":8,"operation":{"Write":1}});
    corruptions.push(bad);
    let mut bad = event.clone();
    bad["state"]["transport"]["selected"] = false.into();
    corruptions.push(bad);
    let mut bad = event.clone();
    bad["state"]["bsr"] = 0.into();
    corruptions.push(bad);
    let mut bad = event.clone();
    bad["state"]["transport"]["peer"]["Register"]["registers"]["12"] = 1.into();
    corruptions.push(bad);
    let mut bad = pending.clone();
    bad["state"]["pending"]["deadline"] = 8.into();
    corruptions.push(bad);
    for bad in corruptions {
        let old = restored.save();
        assert!(restored.restore(&bad).is_err());
        assert_eq!(restored.save(), old);
    }
    let mut changed = event.clone();
    changed["profile"]["byte_ticks"] = 8.into();
    assert!(restored.restore(&changed).is_err());
    assert!(model(Peer::Empty).restore(&event).is_err());
    // Disable cancels old deadline; advancing cannot commit the abandoned byte.
    write(&mut restored, &mut h, 16, 0x10);
    write(&mut restored, &mut h, 4, 0x52);
    write(&mut restored, &mut h, 8, 0x0c);
    advance(&mut restored, &mut h, 100);
    assert_eq!(restored.state.phase, Phase::Idle);
    assert_eq!(restored.next_deadline(100), None);
}
#[test]
fn unknown_synthetic_cell_refuses_before_submission_and_context_is_irrelevant() {
    let mut a = model(peer());
    let mut b = model(peer());
    let mut ha = TestHost::default();
    let mut hb = TestHost::default();
    for (o, v) in [
        (24, 3),
        (20, 8),
        (8, 0x2c),
        (4, 0x42),
        (16, 0x60),
        (4, 0x52),
    ] {
        let mut ca = Cx::new(&mut ha, 0, 1, 4);
        a.write(&mut ca, BASE + o, 1, v);
        assert!(ca.refusal().is_none());
        let mut cb = Cx::new(&mut hb, 3, 0xdeadbeef, 4);
        b.write(&mut cb, BASE + o, 1, v);
        assert!(cb.refusal().is_none());
    }
    advance(&mut a, &mut ha, 7);
    advance(&mut b, &mut hb, 7);
    assert_eq!(a.save(), b.save());
    assert_eq!(ha.levels, hb.levels);
    write(&mut a, &mut ha, 16, 0x99);
    let old = a.save();
    let mut cx = Cx::new(&mut ha, 0, 0, 4);
    a.write(&mut cx, BASE + 4, 1, 0x52);
    assert!(cx.refusal().is_some());
    assert_eq!(a.save(), old);
}

#[test]
fn reachable_checkpoints_and_interrupt_mask_preserve_event() {
    let mut m = model(peer());
    let mut h = TestHost::default();
    init(&mut m, &mut h);
    for (o, v) in [(16, 0x60), (4, 0x52)] {
        write(&mut m, &mut h, o, v);
        model(peer()).restore(&m.save()).unwrap();
    }
    complete(&mut m, &mut h);
    // Retaining INT while disabling INTE changes only the level, no new byte.
    write(&mut m, &mut h, 4, 0x51);
    assert_eq!(h.levels.last(), Some(&(17, false)));
    assert!(m.state.pending.is_none());
    assert_eq!(m.state.bcr & INT, INT);
    write(&mut m, &mut h, 4, 0x53);
    assert_eq!(h.levels.last(), Some(&(17, true)));
    for (o, v) in [(16, 0x10), (4, 0x52)] {
        write(&mut m, &mut h, o, v);
        model(peer()).restore(&m.save()).unwrap();
    }
    complete(&mut m, &mut h);
    for (o, v) in [(16, 0x61), (4, 0x72)] {
        write(&mut m, &mut h, o, v);
        model(peer()).restore(&m.save()).unwrap();
    }
    complete(&mut m, &mut h);
    model(peer()).restore(&m.save()).unwrap();
    write(&mut m, &mut h, 4, 0x52);
    model(peer()).restore(&m.save()).unwrap();
    complete(&mut m, &mut h);
    model(peer()).restore(&m.save()).unwrap();
    assert_eq!(read(&mut m, &mut h, 16), 0xa5);
    model(peer()).restore(&m.save()).unwrap();
    write(&mut m, &mut h, 4, 0x42);
    model(peer()).restore(&m.save()).unwrap();
    complete(&mut m, &mut h);
    model(peer()).restore(&m.save()).unwrap();
}

#[test]
fn stop_cancels_inflight_address_without_peer_or_irq_completion() {
    let mut m = model(peer());
    let mut h = TestHost::default();
    init(&mut m, &mut h);
    write(&mut m, &mut h, 16, 0x60);
    write(&mut m, &mut h, 4, 0x52);
    h.now = 2;
    write(&mut m, &mut h, 4, 0x42);
    model(peer()).restore(&m.save()).unwrap();
    advance(&mut m, &mut h, 7);
    assert!(!m.state.transport.selected);
    assert_eq!(m.state.bcr & INT, 0);
    advance(&mut m, &mut h, 9);
    assert_eq!(m.state.phase, Phase::Idle);
    assert_eq!(m.state.bsr, 0);
    assert_eq!(m.state.transport.pointer, None);
    assert_eq!(h.levels.last(), Some(&(17, false)));
}

#[test]
fn completed_event_and_address_data_corruptions_are_atomic() {
    let mut m = model(peer());
    let mut h = TestHost::default();
    init(&mut m, &mut h);
    write(&mut m, &mut h, 16, 0x60);
    write(&mut m, &mut h, 4, 0x52);
    complete(&mut m, &mut h);
    let write_event = m.save();
    assert_eq!(write_event["state"]["bsr"], 0x89);
    let mut bad = write_event.clone();
    bad["state"]["bcr"] = 0x52.into();
    let effects = (h.records.len(), h.levels.len());
    assert!(m.restore(&bad).is_err());
    assert_eq!(m.save(), write_event);
    assert_eq!((h.records.len(), h.levels.len()), effects);
    write(&mut m, &mut h, 16, 0x10);
    write(&mut m, &mut h, 4, 0x52);
    complete(&mut m, &mut h);
    write(&mut m, &mut h, 16, 0x61);
    write(&mut m, &mut h, 4, 0x72);
    complete(&mut m, &mut h);
    let read_address = m.save();
    assert_eq!(read_address["state"]["bsr"], 0x81);
    let mut bad = read_address.clone();
    bad["state"]["rx_ready"] = true.into();
    assert!(m.restore(&bad).is_err());
    assert_eq!(m.save(), read_address);
    let mut bad = read_address.clone();
    bad["state"]["bcr"] = 0x52.into();
    assert!(m.restore(&bad).is_err());
    assert_eq!(m.save(), read_address);
}
fn field<'a>(r: &'a Record, key: &str) -> Option<&'a Field> {
    r.fields.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}
#[test]
fn late_phase_records_identify_bus_inputs_and_declared_completion_time() {
    let mut m = model(Peer::Empty);
    let mut h = TestHost::default();
    init(&mut m, &mut h);
    write(&mut m, &mut h, 16, 0x61);
    write(&mut m, &mut h, 4, 0x52);
    advance(&mut m, &mut h, 100);
    let r = h.records.last().unwrap();
    for (key, value) in [
        ("operation", Field::constant("address")),
        ("address7", Field::int(0x30)),
        ("direction", Field::constant("read")),
        ("peer_ack", Field::Bool(false)),
        ("deadline", Field::int(7)),
        ("tick", Field::int(7)),
    ] {
        assert_eq!(field(r, key), Some(&value));
    }
    let mut m = model(peer());
    let mut h = TestHost::default();
    init(&mut m, &mut h);
    for b in [0x60, 0x10] {
        write(&mut m, &mut h, 16, b);
        write(&mut m, &mut h, 4, 0x52);
        complete(&mut m, &mut h);
    }
    let r = h.records.last().unwrap();
    assert_eq!(field(r, "data"), Some(&Field::int(0x10)));
    assert_eq!(field(r, "peer_ack"), Some(&Field::Bool(true)));
    write(&mut m, &mut h, 16, 0x61);
    write(&mut m, &mut h, 4, 0x72);
    complete(&mut m, &mut h);
    write(&mut m, &mut h, 4, 0x52);
    complete(&mut m, &mut h);
    let r = h.records.last().unwrap();
    assert_eq!(field(r, "master_ack"), Some(&Field::Bool(false)));
    assert_eq!(field(r, "data"), Some(&Field::int(0xa5)));
    assert_eq!(field(r, "address7"), Some(&Field::int(0x30)));
    read(&mut m, &mut h, 16);
    write(&mut m, &mut h, 4, 0x42);
    complete(&mut m, &mut h);
    let stop = h.records.last().unwrap();
    assert_eq!(field(stop, "operation"), Some(&Field::constant("stop")));
    assert_eq!(field(stop, "base"), Some(&Field::int(BASE)));
    assert_eq!(field(stop, "deadline"), Some(&Field::int(h.now)));
    assert_eq!(field(stop, "direction"), None);
}
fn wide_peer() -> Peer {
    Peer::Register(RegisterPeer {
        address: 0x55,
        address_bytes: AddressBytes::Two,
        registers: BTreeMap::from([
            (0x0000, 0x09),
            (0x0001, 0x11),
            (0x1c06, 0xa5),
            (0x1c07, 0xb6),
            (0xffff, 0x77),
        ]),
    })
}
/// One byte on the wire: stage it, issue the command and let the byte complete.
fn byte(m: &mut ByteI2c, h: &mut TestHost, data: u8, control: u64) {
    write(m, h, 16, data.into());
    write(m, h, 4, control);
    complete(m, h);
}
fn wide_pointer(m: &mut ByteI2c, h: &mut TestHost, register: u16) {
    byte(m, h, 0xaa, 0x52);
    byte(m, h, (register >> 8) as u8, 0x12);
    byte(m, h, register as u8, 0x12);
}
#[test]
fn two_byte_register_address_selects_a_cell_and_increments_across_reads() {
    let mut m = model(wide_peer());
    let mut h = TestHost::default();
    init(&mut m, &mut h);
    write(&mut m, &mut h, 16, 0xaa);
    write(&mut m, &mut h, 4, 0x52);
    complete(&mut m, &mut h);
    byte(&mut m, &mut h, 0x1c, 0x12);
    assert_eq!(m.state.transport.pointer, None);
    assert!(m.state.transport.expect_pointer);
    byte(&mut m, &mut h, 0x06, 0x12);
    assert_eq!(m.state.transport.pointer, Some(0x1c06));
    assert!(!m.state.transport.expect_pointer);
    // Repeated start in the read direction.
    byte(&mut m, &mut h, 0xab, 0x72);
    write(&mut m, &mut h, 4, 0x5a);
    complete(&mut m, &mut h);
    assert_eq!(read(&mut m, &mut h, 16), 0xa5);
    write(&mut m, &mut h, 4, 0x52);
    complete(&mut m, &mut h);
    assert_eq!(read(&mut m, &mut h, 16), 0xb6);
    assert_eq!(m.state.transport.pointer, Some(0x1c08));
    let saved = m.save();
    let mut restored = model(wide_peer());
    restored.restore(&saved).unwrap();
    assert_eq!(restored.save(), saved);
}
#[test]
fn two_byte_register_write_stores_data_and_wraps_at_sixteen_bits() {
    let mut m = model(wide_peer());
    let mut h = TestHost::default();
    init(&mut m, &mut h);
    wide_pointer(&mut m, &mut h, 0xffff);
    byte(&mut m, &mut h, 0x12, 0x12);
    let Peer::Register(p) = &m.state.transport.peer else {
        panic!()
    };
    assert_eq!(p.registers[&0xffff], 0x12);
    assert_eq!(m.state.transport.pointer, Some(0));
    byte(&mut m, &mut h, 0x34, 0x12);
    let Peer::Register(p) = &m.state.transport.peer else {
        panic!()
    };
    assert_eq!(p.registers[&0], 0x34);
    // The high address byte alone does not select register 0x00xx.
    assert_eq!(p.registers.get(&0x1c06), Some(&0xa5));
}
#[test]
fn two_byte_register_address_refuses_undeclared_cells_without_effects() {
    let mut m = model(wide_peer());
    let mut h = TestHost::default();
    init(&mut m, &mut h);
    byte(&mut m, &mut h, 0xaa, 0x52);
    byte(&mut m, &mut h, 0x1c, 0x12);
    // 0x1c08 is not declared.
    write(&mut m, &mut h, 16, 0x08);
    let old = m.save();
    let mut cx = Cx::new(&mut h, 0, 0, 4);
    m.write(&mut cx, BASE + 4, 1, 0x12);
    assert!(cx.refusal().is_some());
    assert_eq!(m.save(), old);
}
#[test]
fn stop_discards_a_partial_two_byte_register_address() {
    let mut m = model(wide_peer());
    let mut h = TestHost::default();
    init(&mut m, &mut h);
    byte(&mut m, &mut h, 0xaa, 0x52);
    byte(&mut m, &mut h, 0x1c, 0x12);
    assert_eq!(m.state.transport.pointer_high, Some(0x1c));
    write(&mut m, &mut h, 4, 0x02);
    complete(&mut m, &mut h);
    assert_eq!(m.state.transport.pointer_high, None);
    assert_eq!(m.state.phase, Phase::Idle);
    // A new write transaction starts its address afresh.
    byte(&mut m, &mut h, 0xaa, 0x52);
    byte(&mut m, &mut h, 0x00, 0x12);
    byte(&mut m, &mut h, 0x01, 0x12);
    assert_eq!(m.state.transport.pointer, Some(1));
}
#[test]
fn register_address_width_is_validated_and_one_byte_peers_keep_their_form() {
    let single = |address_bytes, key| {
        Peer::Register(RegisterPeer {
            address: 0x55,
            address_bytes,
            registers: BTreeMap::from([(key, 1)]),
        })
    };
    let build = |peer| {
        ByteI2c::new(
            BASE,
            17,
            Profile {
                reset: VirtualIdleReset {
                    ccr: 0,
                    adr: 0,
                    csr: 0,
                    fsr: 0,
                },
                byte_ticks: 7,
                stop_ticks: None,
            },
            peer,
        )
    };
    assert!(build(single(AddressBytes::One, 0x100)).is_err());
    assert!(build(single(AddressBytes::One, 0xff)).is_ok());
    assert!(build(single(AddressBytes::Two, 0x100)).is_ok());
    let one = serde_json::to_value(peer()).unwrap();
    assert!(one["Register"].get("address_bytes").is_none());
    assert_eq!(serde_json::from_value::<Peer>(one).unwrap(), peer());
    let two = serde_json::to_value(wide_peer()).unwrap();
    assert_eq!(two["Register"]["address_bytes"], "Two");
    // A checkpoint cannot change the address width of its factory.
    let m = model(wide_peer());
    let mut narrow = model(single(AddressBytes::One, 0x1c));
    assert!(narrow.restore(&m.save()).is_err());
}

fn touch_profile() -> TouchProfile {
    TouchProfile {
        address: 0x55,
        report_register: 0,
        heartbeat_register: 0x1c06,
        mode_register: 0x1c00,
        restart_register: 0x1c09,
        restart_value: 0xc1,
        writable_registers: vec![0x1c00, 0x1c02, 0x1c09],
        contact_ids: [1, 2],
        input_ready_irq: 153,
        ticks_per_second: 1000,
    }
}
fn touch(m: &mut ByteI2c) -> &mut TouchChip {
    m.state.transport.touch.as_mut().unwrap()
}
/// Write one register of the touch chip through the bus, ending with STOP.
fn touch_write(m: &mut ByteI2c, h: &mut TestHost, register: u16, value: u8) {
    byte(m, h, 0xaa, 0x52);
    byte(m, h, (register >> 8) as u8, 0x12);
    byte(m, h, register as u8, 0x12);
    byte(m, h, value, 0x12);
    write(m, h, 4, 0x02);
    complete(m, h);
}
#[test]
fn touch_chip_report_is_read_through_a_full_bus_transaction() {
    let mut m = model(Peer::Touch(touch_profile()));
    let mut h = TestHost::default();
    init(&mut m, &mut h);
    touch_write(&mut m, &mut h, 0x1c00, 2);
    assert_eq!(touch(&mut m).register(0x1c00), Some(2));
    let now = h.now + 50;
    touch(&mut m).press(now, 0x123, 0x456).unwrap();
    advance(&mut m, &mut h, now);
    // Pointer write to register 0, then a repeated start in the read direction.
    byte(&mut m, &mut h, 0xaa, 0x52);
    byte(&mut m, &mut h, 0, 0x12);
    byte(&mut m, &mut h, 0, 0x12);
    byte(&mut m, &mut h, 0xab, 0x72);
    let mut report = Vec::new();
    for index in 0..11 {
        write(&mut m, &mut h, 4, if index == 10 { 0x52 } else { 0x5a });
        complete(&mut m, &mut h);
        report.push(read(&mut m, &mut h, 16) as u8);
    }
    assert_eq!(report, [1, 2, 1, 0x23, 0x56, 0x41, 128, 0, 0, 0, 0]);
    write(&mut m, &mut h, 4, 0x02);
    complete(&mut m, &mut h);
    assert_eq!(m.state.phase, Phase::Idle);
    // The chip reads its own pointer back: a register outside any range refuses.
    byte(&mut m, &mut h, 0xaa, 0x52);
    byte(&mut m, &mut h, 0x1c, 0x12);
    byte(&mut m, &mut h, 0x02, 0x12);
    byte(&mut m, &mut h, 0xab, 0x72);
    let old = m.save();
    let mut cx = Cx::new(&mut h, 0, 0, 4);
    m.write(&mut cx, BASE + 4, 1, 0x5a);
    assert!(cx.refusal().is_some());
    assert_eq!(m.save(), old);
}
#[test]
fn touch_chip_input_ready_interrupt_is_raised_at_the_deadline() {
    let mut m = model(Peer::Touch(touch_profile()));
    let mut h = TestHost::default();
    // Power-up edge, due at once.
    assert_eq!(m.next_deadline(0), Some(0));
    advance(&mut m, &mut h, 0);
    assert_eq!(h.raised, [(0, 153)]);
    // Further edges wait for reporting to be enabled and for an input.
    init(&mut m, &mut h);
    touch_write(&mut m, &mut h, 0x1c00, 2);
    assert_eq!(h.raised.len(), 1);
    let base = h.now;
    touch(&mut m).press(base + 500, 5, 6).unwrap();
    assert_eq!(m.next_deadline(base), Some(base + 500));
    advance(&mut m, &mut h, base + 499);
    assert_eq!(h.raised.len(), 1);
    advance(&mut m, &mut h, base + 500);
    assert_eq!(h.raised, [(0, 153), (0, 153)]);
    assert_ne!(m.next_deadline(base + 500), Some(base + 500));
}
#[test]
fn touch_chip_state_survives_a_checkpoint_and_binds_to_its_profile() {
    let mut m = model(Peer::Touch(touch_profile()));
    let mut h = TestHost::default();
    init(&mut m, &mut h);
    touch_write(&mut m, &mut h, 0x1c00, 2);
    byte(&mut m, &mut h, 0xaa, 0x52);
    byte(&mut m, &mut h, 0x1c, 0x12);
    let saved = m.save();
    let mut restored = model(Peer::Touch(touch_profile()));
    restored.restore(&saved).unwrap();
    assert_eq!(restored.save(), saved);
    assert_eq!(restored.next_deadline(0), Some(0));
    let mut other = touch_profile();
    other.input_ready_irq = 154;
    assert!(model(Peer::Touch(other)).restore(&saved).is_err());
    assert!(model(peer()).restore(&saved).is_err());
    let mut bad = touch_profile();
    bad.input_ready_irq = 5;
    assert!(
        ByteI2c::new(
            BASE,
            17,
            Profile {
                reset: VirtualIdleReset {
                    ccr: 0,
                    adr: 0,
                    csr: 0,
                    fsr: 0
                },
                byte_ticks: 7,
                stop_ticks: None
            },
            Peer::Touch(bad)
        )
        .is_err()
    );
}
#[test]
fn exact_checkpoint_restores_a_pending_read_mid_transfer() {
    let mut m = model(peer());
    let mut h = TestHost::default();
    init(&mut m, &mut h);
    // Change a declared register so the peer's mutable cell must travel too.
    for b in [0x60, 0x10, 0x44] {
        write(&mut m, &mut h, 16, b);
        write(&mut m, &mut h, 4, 0x52);
        complete(&mut m, &mut h);
    }
    // Readdress, point at 0x10, then readdress in the read direction.
    write(&mut m, &mut h, 16, 0x60);
    write(&mut m, &mut h, 4, 0x72);
    complete(&mut m, &mut h);
    write(&mut m, &mut h, 16, 0x10);
    write(&mut m, &mut h, 4, 0x52);
    complete(&mut m, &mut h);
    write(&mut m, &mut h, 16, 0x61);
    write(&mut m, &mut h, 4, 0x72);
    complete(&mut m, &mut h);
    // Arm the first data byte and checkpoint before it completes.
    write(&mut m, &mut h, 4, 0x5a);
    let saved = m.checkpoint().unwrap();
    assert_eq!(saved.kind(), "byte-i2c");
    let mut restored = model(peer());
    restored.restore_checkpoint(&saved).unwrap();
    assert_eq!(restored.checkpoint().unwrap(), saved);
    assert_eq!(restored.next_deadline(h.now), m.next_deadline(h.now));
    complete(&mut restored, &mut h);
    assert_eq!(read(&mut restored, &mut h, 16), 0x44);
    complete(&mut m, &mut h);
    assert_eq!(read(&mut m, &mut h, 16), 0x44);
}
#[test]
fn exact_checkpoint_preserves_the_pending_irq_resynchronization() {
    // A fresh controller has not published its idle level yet.
    let saved = model(Peer::Empty).checkpoint().unwrap();
    let mut h = TestHost::default();
    h.levels.push((17, true));
    let mut restored = model(Peer::Empty);
    restored.restore_checkpoint(&saved).unwrap();
    assert!(restored.irq_dirty);
    assert_eq!(restored.next_deadline(5), Some(5));
    advance(&mut restored, &mut h, 5);
    assert_eq!(h.levels.last(), Some(&(17, false)));
    // Once synchronized, an exact restore keeps the flag clear.
    let synced = restored.checkpoint().unwrap();
    let mut again = model(Peer::Empty);
    again.restore_checkpoint(&synced).unwrap();
    assert!(!again.irq_dirty);
    assert_eq!(again.next_deadline(5), None);
}
#[test]
fn exact_checkpoint_validation_refuses_changed_bindings_and_bad_state() {
    let mut m = model(peer());
    let mut h = TestHost::default();
    init(&mut m, &mut h);
    let saved = m.checkpoint().unwrap();
    let before = m.checkpoint().unwrap();

    // Another peer, interrupt line or profile is a different device.
    assert!(model(Peer::Empty).validate_checkpoint(&saved).is_err());
    let wrong_irq = ByteI2c::new(BASE, 18, m.profile.clone(), peer()).unwrap();
    assert!(wrong_irq.validate_checkpoint(&saved).is_err());
    let mut wrong_profile = model(peer());
    wrong_profile.profile.byte_ticks = 8;
    assert!(wrong_profile.validate_checkpoint(&saved).is_err());

    // A different kind tag is refused before its payload is decoded.
    let wrong_kind = Checkpoint::encode("not-byte-i2c", &saved).unwrap();
    assert!(m.validate_checkpoint(&wrong_kind).is_err());

    // The version and register-level state are validated, not trusted.
    let mut bad = CheckpointState {
        version: 2,
        base: m.base,
        irq: m.irq,
        profile: m.profile.clone(),
        factory: m.factory.clone(),
        irq_dirty: m.irq_dirty,
        state: m.state.clone(),
    };
    assert!(
        m.validate_checkpoint(&Checkpoint::encode(m.name(), &bad).unwrap())
            .is_err()
    );
    bad.version = 1;
    bad.state.bcr |= BER;
    assert!(
        m.validate_checkpoint(&Checkpoint::encode(m.name(), &bad).unwrap())
            .is_err()
    );

    // A refused restore leaves the controller exactly as it was.
    assert!(m.restore_checkpoint(&wrong_kind).is_err());
    assert_eq!(m.checkpoint().unwrap(), before);
}
#[test]
fn exact_checkpoint_restores_the_touch_peer_mid_report() {
    let mut m = model(Peer::Touch(touch_profile()));
    let mut h = TestHost::default();
    init(&mut m, &mut h);
    touch_write(&mut m, &mut h, 0x1c00, 2);
    let now = h.now + 50;
    touch(&mut m).press(now, 0x123, 0x456).unwrap();
    advance(&mut m, &mut h, now);
    // Open a report read: point at register 0, then a repeated start.
    byte(&mut m, &mut h, 0xaa, 0x52);
    byte(&mut m, &mut h, 0, 0x12);
    byte(&mut m, &mut h, 0, 0x12);
    byte(&mut m, &mut h, 0xab, 0x72);
    let saved = m.checkpoint().unwrap();
    let mut restored = model(Peer::Touch(touch_profile()));
    restored.restore_checkpoint(&saved).unwrap();
    assert_eq!(restored.checkpoint().unwrap(), saved);
    assert_eq!(touch(&mut restored).register(0x1c00), Some(2));
    assert_eq!(restored.next_deadline(h.now), m.next_deadline(h.now));
    let mut report = Vec::new();
    for index in 0..11 {
        write(
            &mut restored,
            &mut h,
            4,
            if index == 10 { 0x52 } else { 0x5a },
        );
        complete(&mut restored, &mut h);
        report.push(read(&mut restored, &mut h, 16) as u8);
    }
    assert_eq!(report, [1, 2, 1, 0x23, 0x56, 0x41, 128, 0, 0, 0, 0]);
    // The touch profile binds the checkpoint, including its interrupt line.
    let mut other = touch_profile();
    other.input_ready_irq = 154;
    assert!(
        model(Peer::Touch(other))
            .restore_checkpoint(&saved)
            .is_err()
    );
    assert!(model(peer()).restore_checkpoint(&saved).is_err());
}

#[test]
fn level_candidate_uses_register_semantics_not_a_write_script() {
    let profile = LevelProfile {
        address: 0x1d,
        sample_counts: [-1024, 512, 1024],
    };
    let mut t = Transport {
        peer: Peer::Level(profile),
        selected: false,
        pointer: None,
        expect_pointer: false,
        pointer_high: None,
        touch: None,
        level: Some(LevelState::new()),
    };
    assert!(!t.address(0x38));
    assert!(t.address(0x3a));
    for (r, v) in [(0x31, 0), (0x11, 0x80), (0x0e, 0), (0x17, 0)] {
        t.check_write(r).unwrap();
        t.write(r).unwrap();
        t.check_write(v).unwrap();
        t.write(v).unwrap();
        t.stop();
        assert!(t.address(0x3a));
    }
    t.check_write(1).unwrap();
    t.write(1).unwrap();
    t.address(0x3b);
    assert!(t.read().is_err());
    t.stop();
    t.address(0x3a);
    t.check_write(0x2a).unwrap();
    t.write(0x2a).unwrap();
    t.check_write(1).unwrap();
    t.write(1).unwrap();
    t.stop();
    t.address(0x3a);
    t.check_write(1).unwrap();
    t.write(1).unwrap();
    t.address(0x3b);
    for expected in [0xc0, 0, 0x20, 0, 0x40, 0] {
        assert_eq!(t.read().unwrap(), expected);
        t.consume().unwrap();
    }
    t.stop();
    t.address(0x3a);
    assert!(t.check_write(0x0d).is_err());
    t.check_write(0x2a).unwrap();
    t.write(0x2a).unwrap();
    assert!(t.check_write(0x65).is_err());
    t.check_write(0).unwrap();
    t.write(0).unwrap();
    t.stop();
    t.address(0x3a);
    t.check_write(0x2a).unwrap();
    t.write(0x2a).unwrap();
    t.check_write(0x65).unwrap();
    t.write(0x65).unwrap();
    let saved = serde_json::to_value(&t).unwrap();
    let restored: Transport = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(serde_json::to_value(restored).unwrap(), saved);
}
