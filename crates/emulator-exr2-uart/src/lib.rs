//! EXR II loader UART at FFF46080: retained control, W1C transmit status.
//! Direct writes and all receiver data remain unresolved; only the DMA
//! transport of opaque DMA-addressed bytes is modeled.
pub mod peripheral_dma;
use fujimod_emulator_devices::WordMap;
use fujimod_emulator_devices::record::{Result, Unsupported};
pub const BASE: u32 = 0xfff46080;
pub fn read(offset: u32, value: u32) -> Result<u32> {
    if offset == 4 {
        Err(Unsupported::from("Boot serial receiver is not modeled"))
    } else {
        Ok(value)
    }
}
pub fn write(offset: u32, value: u32, registers: &mut WordMap) -> Result<()> {
    if offset == 0xc {
        registers.insert(BASE + offset, registers.get_or_zero(BASE + offset) & !value);
        return Ok(());
    }
    // Retain the value before refusing unsupported direct transmit writes.
    registers.insert(BASE + offset, value);
    if offset == 4 {
        Err(Unsupported::from(
            "Boot serial direct writes are not modeled",
        ))
    } else {
        Ok(())
    }
}

/// The UART at FFF46080 as a DMA transmit peer: each byte the DMA stores into
/// +4 shifts out for the declared byte time, and the shifter's completion sets
/// the W1C transmit status at +0xc; each new byte clears it. The transmit request is asserted while the
/// shifter is idle. Bytes are opaque; receive and direct CPU writes refuse.
pub mod transmitter {
    use fujimod_emulator_devices::dma::{Direction, Port, SharedPort};
    use fujimod_emulator_devices::{Cx, Device, checkpoint::Checkpoint};
    use serde::{Deserialize, Serialize};
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct State {
        control: [u32; 2],
        status: u32,
        /// Tick the shifter went idle; `None` while a byte shifts.
        idle_since: Option<u64>,
        shifting_until: Option<u64>,
        transmitted: u64,
    }
    impl State {
        fn settle(&mut self, now: u64) {
            if let Some(done) = self.shifting_until.filter(|done| *done <= now) {
                self.shifting_until = None;
                self.idle_since = Some(done);
                self.status |= 1;
            }
        }
    }
    struct Shared {
        byte_ticks: u64,
        state: State,
    }
    pub struct Transmitter {
        base: u64,
        shared: Arc<Mutex<Shared>>,
    }
    struct TransmitPort(Arc<Mutex<Shared>>);
    impl Port for TransmitPort {
        fn request(&self, direction: Direction, burst: bool) -> Option<u64> {
            let shared = self.0.lock().ok()?;
            if burst || direction != Direction::Transmit {
                return None;
            }
            shared.state.idle_since.or(shared.state.shifting_until)
        }
        fn receive(&mut self, _: u64, _: u8) -> Result<u64, String> {
            Err("EXR II UART receive DMA is unmodeled".into())
        }
        fn transmit(&mut self, now: u64, bytes: u8, value: u64) -> Result<(), String> {
            if bytes != 1 || value > 255 {
                return Err("EXR II UART transmit width/value is unmodeled".into());
            }
            let mut shared = self.0.lock().map_err(|_| "EXR II UART state poisoned")?;
            shared.state.settle(now);
            if shared.state.idle_since.is_none_or(|at| at > now) {
                return Err("EXR II UART transmit while its shifter is busy".into());
            }
            let done = now
                .checked_add(shared.byte_ticks)
                .ok_or("EXR II UART shift deadline overflow")?;
            // Transmit done reads clear while a byte shifts, so it is set
            // only once the shifter goes idle with no next byte.
            shared.state.status &= !1;
            shared.state.idle_since = None;
            shared.state.shifting_until = Some(done);
            shared.state.transmitted += 1;
            Ok(())
        }
    }
    impl Transmitter {
        pub fn new(base: u64, byte_ticks: u64) -> Result<Self, String> {
            if base & 0xf != 0 || byte_ticks == 0 {
                return Err("invalid EXR II UART wiring or declared byte time".into());
            }
            Ok(Self {
                base,
                shared: Arc::new(Mutex::new(Shared {
                    byte_ticks,
                    state: State {
                        idle_since: Some(0),
                        ..State::default()
                    },
                })),
            })
        }
        pub fn port(&self) -> SharedPort {
            Arc::new(Mutex::new(TransmitPort(self.shared.clone())))
        }
        pub fn data_address(&self) -> u64 {
            self.base + 4
        }
        pub fn window(&self) -> (u64, u64) {
            (self.base, self.base + 0x10)
        }
        fn access(&self, cx: &mut Cx<'_>, offset: u64, value: Option<u32>) -> Result<u32, String> {
            let mut shared = self
                .shared
                .lock()
                .map_err(|_| "EXR II UART state poisoned")?;
            shared.state.settle(cx.now());
            let state = &mut shared.state;
            match (offset, value) {
                (4, _) => Err("EXR II UART direct data access is unmodeled".into()),
                (0xc, None) => Ok(state.status),
                (0xc, Some(v)) => {
                    state.status &= !v;
                    Ok(0)
                }
                (0 | 8, None) => Ok(state.control[offset as usize / 8]),
                (0 | 8, Some(v)) => {
                    state.control[offset as usize / 8] = v;
                    Ok(0)
                }
                _ => Err("EXR II UART register is unmodeled".into()),
            }
        }
    }
    impl Device for Transmitter {
        fn name(&self) -> &'static str {
            "exr2-uart-transmitter"
        }
        fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
            if size != 4 {
                cx.unmodeled();
                return 0;
            }
            match self.access(cx, address - self.base, None) {
                Ok(value) => value.into(),
                Err(error) => {
                    cx.fail(error);
                    0
                }
            }
        }
        fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
            if size != 4 || value > u32::MAX as u64 {
                cx.unmodeled();
                return;
            }
            if let Err(error) = self.access(cx, address - self.base, Some(value as u32)) {
                cx.fail(error);
            }
        }
        fn checkpoint(&self) -> Result<Checkpoint, String> {
            let shared = self
                .shared
                .lock()
                .map_err(|_| "EXR II UART state poisoned")?;
            Checkpoint::encode(self.name(), &(self.base, shared.byte_ticks, &shared.state))
        }
        fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
            let (base, byte_ticks, state): (u64, u64, State) = saved.decode(self.name())?;
            let shared = self
                .shared
                .lock()
                .map_err(|_| "EXR II UART state poisoned")?;
            if base != self.base || byte_ticks != shared.byte_ticks {
                return Err("EXR II UART checkpoint wiring differs".into());
            }
            if state.idle_since.is_some() == state.shifting_until.is_some() {
                return Err("invalid EXR II UART checkpoint state".into());
            }
            Ok(())
        }
        fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
            self.validate_checkpoint(saved)?;
            let (_, _, state): (u64, u64, State) = saved.decode(self.name())?;
            self.shared
                .lock()
                .map_err(|_| "EXR II UART state poisoned")?
                .state = state;
            Ok(())
        }
        fn fingerprint(&self) -> Result<Value, String> {
            Ok(json!(
                self.shared
                    .lock()
                    .map_err(|_| "EXR II UART state poisoned")?
                    .state
            ))
        }
    }

    #[cfg(test)]
    #[test]
    fn transmit_done_is_set_only_once_the_last_byte_shifts_out() {
        let uart = Transmitter::new(0x1000, 10).unwrap();
        {
            let port = uart.port();
            let mut port = port.lock().unwrap();
            port.transmit(0, 1, 0x41).unwrap();
            port.transmit(10, 1, 0x42).unwrap();
        }
        let mut shared = uart.shared.lock().unwrap();
        assert_eq!(shared.state.status, 0);
        shared.state.settle(20);
        assert_eq!(shared.state.status, 1);
    }
}
