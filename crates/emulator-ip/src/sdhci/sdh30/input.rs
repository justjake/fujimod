//! External input to the device attached to the SDIO port, such as an
//! arriving radio frame. Advance the host and endpoint on the same clock as
//! CMD52/CMD53. Recompute DAT1 and its interrupt masks before returning.
use super::{Cx, Endpoint, Sdh30};

impl<P: Endpoint> Sdh30<P> {
    /// Call from the board's device input path. A command due at the same
    /// tick completes before the external event. No host command is issued.
    pub fn endpoint_input<T>(
        &mut self,
        cx: &mut Cx<'_>,
        input: impl FnOnce(&mut P) -> Result<T, String>,
    ) -> Result<T, String> {
        self.step(cx)?;
        let previous = self.poll_at();
        self.port.poll(cx.now() / self.state.config.ticks_per_ms)?;
        let result = input(&mut self.port);
        self.update_endpoint(cx, previous);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::super::{CARD_IRQ, Command, Config, ENABLE, SIGNAL};
    use super::*;
    use fujimod_emulator_devices::{
        Device, checkpoint::Checkpoint, test_host::recording::RecordingHost,
    };

    #[derive(Default)]
    struct Port {
        now_ms: u64,
        deadline: Option<u64>,
        irq: bool,
    }
    impl Endpoint for Port {
        fn complete(&mut self, _: Command, _: &mut [u8], _: u64) -> Result<Option<u32>, String> {
            panic!("radio input issued a host command")
        }
        fn irq(&self) -> bool {
            self.irq
        }
        fn poll(&mut self, now_ms: u64) -> Result<(), String> {
            self.now_ms = now_ms;
            if self.deadline.is_some_and(|d| d <= now_ms) {
                self.deadline = None;
                self.irq = false;
            }
            Ok(())
        }
        fn next_poll_ms(&self) -> Option<u64> {
            self.deadline
        }
        fn checkpoint(&self) -> Result<Checkpoint, String> {
            unreachable!()
        }
        fn validate_checkpoint(&self, _: &Checkpoint) -> Result<(), String> {
            unreachable!()
        }
        fn restore_checkpoint(&mut self, _: &Checkpoint) -> Result<(), String> {
            unreachable!()
        }
    }
    #[test]
    fn endpoint_input_uses_the_host_clock_and_signals_only_enabled_edges() {
        let mut host = Sdh30::new(
            0,
            Config {
                irq: 27,
                ticks_per_ms: 100,
                clock_ticks: 1,
                transfer_ticks: 1,
                base_mhz: 50,
                ahb_reset: 0,
                esd_reset: 0,
            },
            Port::default(),
        )
        .unwrap();
        let mut bus = RecordingHost {
            now: 599,
            ..Default::default()
        };
        fn cx(bus: &mut RecordingHost) -> Cx<'_> {
            Cx::new(bus, 0, 0, 0)
        }
        host.write(&mut cx(&mut bus), ENABLE as u64, 4, CARD_IRQ.into());
        let time = host
            .endpoint_input(&mut cx(&mut bus), |p| {
                p.irq = true;
                p.deadline = Some(p.now_ms + 2);
                Ok(p.now_ms)
            })
            .unwrap();
        assert_eq!(time, 5);
        assert!(bus.irqs.is_empty());
        assert_eq!(bus.events, [(0, 700, 2)]);
        host.write(&mut cx(&mut bus), SIGNAL as u64, 4, CARD_IRQ.into());
        assert_eq!(bus.irqs, [(27, true)]);
        bus.now = 700;
        host.endpoint_input(&mut cx(&mut bus), |p| {
            assert!(!p.irq);
            assert_eq!(p.now_ms, 7);
            Ok(())
        })
        .unwrap();
        host.event(&mut cx(&mut bus), 2);
        assert_eq!(bus.irqs, [(27, true), (27, false)]);
        assert_eq!(bus.events.len(), 1);
    }
}
