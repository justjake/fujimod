//! Declared XP4 channel-1 output transport hypothesis. It consumes a DMA buffer;
//! it does not render a display or inject a firmware callback.
use fujimod_emulator_devices::{Cx, Device, Record, Value as Field};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
pub const FIFO: u64 = 0xfff30024;
pub type Shared = Arc<Mutex<State>>;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Number of bytes in each DMA transfer (four-byte aligned, up to 16 MiB).
    pub transfer_bytes: u32,
    pub delay_ticks: u64,
    #[serde(default)]
    pub never_complete: bool,
    #[serde(default)]
    pub force_error: bool,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    config: Config,
    mask: [u32; 2],
    status: u32,
    pub armed: bool,
    pub armed_at: u64,
    generation: u64,
    pending: Option<(u64, u64)>,
    source: Option<u64>,
    bytes: usize,
    sha256: Option<String>,
}
impl State {
    pub fn new(config: Config) -> Result<Self, String> {
        if config.transfer_bytes == 0
            || config.transfer_bytes > 16 * 1024 * 1024
            || config.transfer_bytes % 4 != 0
        {
            return Err("Invalid dot-LCD transfer length".into());
        }
        if !(1..=54_000_000).contains(&config.delay_ticks) {
            return Err("Invalid dot-LCD completion delay".into());
        }
        Ok(Self {
            config,
            mask: [0; 2],
            status: 0,
            armed: false,
            armed_at: 0,
            generation: 0,
            pending: None,
            source: None,
            bytes: 0,
            sha256: None,
        })
    }
    pub fn transfer_bytes(&self) -> usize {
        self.config.transfer_bytes as usize
    }
    pub fn accept(&mut self, data: &[u8], source: u64, at: u64) -> Result<(), String> {
        if !self.armed
            || self.status != 0
            || self.pending.is_some()
            || data.len() != self.transfer_bytes()
            || at < self.armed_at
        {
            return Err("Dot-LCD DMA request is not armed or count differs".into());
        }
        let g = self
            .generation
            .checked_add(1)
            .filter(|g| *g < u64::MAX)
            .ok_or("Dot-LCD generation overflow")?;
        let deadline = at
            .checked_add(self.config.delay_ticks)
            .ok_or("Dot-LCD deadline overflow")?;
        self.armed = false;
        self.generation = g;
        self.pending = Some((g, deadline));
        self.source = Some(source);
        self.bytes = data.len();
        self.sha256 = Some(format!("{:x}", Sha256::digest(data)));
        Ok(())
    }
    pub fn cancel(&mut self, was_submitted: bool) -> Result<(), String> {
        if (was_submitted && self.armed) || self.pending.is_some() {
            let g = self
                .generation
                .checked_add(1)
                .filter(|g| *g < u64::MAX)
                .ok_or("Dot-LCD generation overflow")?;
            self.armed = false;
            self.pending = None;
            self.generation = g;
        }
        Ok(())
    }
    fn valid(&self, other: &Self) -> bool {
        self.config == other.config
            && other.generation < u64::MAX
            && (other.status == 0
                || other.status == if other.config.force_error { 0x10000 } else { 1 })
            && other.bytes <= self.transfer_bytes()
            && ((other.bytes == 0 && other.source.is_none() && other.sha256.is_none())
                || (other.bytes == self.transfer_bytes()
                    && other.source.is_some()
                    && other.sha256.as_ref().is_some_and(|s| {
                        s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
                    })))
            && (other.bytes == 0 || other.generation > 0)
            && other.pending.is_none_or(|(g, at)| {
                g > 0
                    && g == other.generation
                    && !other.armed
                    && other.bytes == self.transfer_bytes()
                    && other.status == 0
                    && other
                        .armed_at
                        .checked_add(other.config.delay_ticks)
                        .is_some_and(|min| at >= min)
            })
            && (other.status == 0
                || (other.generation > 0
                    && other.bytes == self.transfer_bytes()
                    && !other.armed
                    && other.pending.is_none()))
            && !(other.config.never_complete && other.status != 0)
    }
}
pub struct DotLcd {
    pub shared: Shared,
}
impl DotLcd {
    pub fn new(config: Config) -> Result<Self, String> {
        Ok(Self {
            shared: Arc::new(Mutex::new(State::new(config)?)),
        })
    }
}
impl Device for DotLcd {
    fn name(&self) -> &'static str {
        "xp4-dotlcd"
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        if size != 4 || address & 3 != 0 {
            cx.unmodeled();
            return 0;
        }
        let s = self.shared.lock().unwrap();
        match address {
            0xfff300a0 => s.mask[0] as u64,
            0xfff310a0 => s.mask[1] as u64,
            0xfff3002c => s.status as u64,
            0xfff3000c | 0xfff3004c | 0xfff3006c | 0xfff3008c => 0,
            _ => {
                cx.unmodeled();
                0
            }
        }
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        if size != 4 || address & 3 != 0 || value > u32::MAX as u64 {
            cx.unmodeled();
            return;
        }
        let mut s = self.shared.lock().unwrap();
        match address {
            0xfff300a0 | 0xfff310a0 => {
                let i = usize::from(address == 0xfff310a0);
                s.mask[i] = value as u32;
                cx.set_irq(90, s.status != 0 && s.mask[0] & 64 != 0);
            }
            0xfff30020 if value == 0 => {
                if s.armed || s.pending.is_some() || s.status != 0 {
                    cx.fail("Dot-LCD request already active");
                    return;
                }
                s.armed = true;
                s.armed_at = cx.now();
            }
            0xfff3002c if value & !0x10001 == 0 => {
                s.status &= !(value as u32);
                cx.set_irq(90, s.status != 0 && s.mask[0] & 64 != 0);
            }
            0xfff3000c | 0xfff3004c | 0xfff3006c | 0xfff3008c if value == 0 => {}
            _ => cx.unmodeled(),
        }
    }
    fn next_deadline(&self, now: u64) -> Option<u64> {
        let s = self.shared.lock().unwrap();
        if s.config.never_complete {
            None
        } else {
            s.pending.map(|(_, at)| at.max(now))
        }
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        let s = self.shared.lock().unwrap();
        if !s.config.never_complete {
            if let Some((g, at)) = s.pending {
                cx.schedule(at, g)
            }
        }
    }
    fn event(&mut self, cx: &mut Cx<'_>, token: u64) {
        let mut s = self.shared.lock().unwrap();
        if !s.config.never_complete
            && s.pending
                .is_some_and(|(g, at)| g == token && at <= cx.now())
        {
            s.pending = None;
            s.status = if s.config.force_error { 0x10000 } else { 1 };
            cx.set_irq(90, s.mask[0] & 64 != 0);
            cx.record(Record::new(
                "XP4 dot-LCD transfer complete",
                [
                    ("source", Field::int(s.source.unwrap_or(0))),
                    ("bytes", Field::int(s.bytes as u64)),
                    ("tick", Field::int(cx.now())),
                ],
            ));
        }
    }
    fn save(&self) -> Value {
        json!(*self.shared.lock().unwrap())
    }
    fn restore(&mut self, v: &Value) -> Result<(), String> {
        let other: State = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
        let mut s = self.shared.lock().unwrap();
        if !s.valid(&other) {
            return Err("Invalid dot-LCD checkpoint".into());
        }
        *s = other;
        Ok(())
    }
    fn checkpoint(&self) -> Result<fujimod_emulator_devices::checkpoint::Checkpoint, String> {
        fujimod_emulator_devices::checkpoint::Checkpoint::encode(
            self.name(),
            &*self.shared.lock().unwrap(),
        )
    }
    fn validate_checkpoint(
        &self,
        value: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        let other: State = value.decode(self.name())?;
        if !self.shared.lock().unwrap().valid(&other) {
            return Err("Invalid dot-LCD checkpoint".into());
        }
        Ok(())
    }
    fn restore_checkpoint(
        &mut self,
        value: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        self.validate_checkpoint(value)?;
        *self.shared.lock().unwrap() = value.decode(self.name())?;
        Ok(())
    }
    fn fingerprint(&self) -> Result<Value, String> {
        Ok(self.save())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::Host;
    #[derive(Default)]
    struct H {
        now: u64,
        irq: Vec<(u32, bool)>,
    }
    impl Host for H {
        fn now(&self) -> u64 {
            self.now
        }
        fn schedule(&mut self, _: usize, _: u64, _: u64) {}
        fn set_irq(&mut self, n: u32, v: bool) {
            self.irq.push((n, v))
        }
        fn raise_irq(&mut self, _: usize, _: u32) -> Result<(), String> {
            panic!()
        }
        fn ram_read(&self, _: u64, _: &mut [u8]) -> Result<(), String> {
            panic!()
        }
        fn ram_write(&mut self, _: u64, _: &[u8]) -> Result<(), String> {
            panic!()
        }
        fn record(&mut self, _: Record) {}
    }
    fn w(d: &mut DotLcd, h: &mut H, a: u64, v: u64) -> Option<String> {
        let mut c = Cx::new(h, 0, 0, 0);
        d.write(&mut c, a, 4, v);
        c.refusal().map(str::to_owned)
    }
    #[test]
    fn stalled_mask_error_and_checkpoint_controls() {
        for (stuck, error, mask) in [(true, false, 64), (false, false, 0), (false, true, 64)] {
            let cfg = Config {
                transfer_bytes: 256,
                delay_ticks: 64,
                never_complete: stuck,
                force_error: error,
            };
            let mut d = DotLcd::new(cfg.clone()).unwrap();
            let mut h = H::default();
            assert!(w(&mut d, &mut h, 0xfff300a0, mask).is_none());
            assert!(w(&mut d, &mut h, 0xfff30020, 0).is_none());
            assert!(d.shared.lock().unwrap().accept(&[0; 4], 0x1000, 0).is_err());
            assert!(d.shared.lock().unwrap().armed);
            d.shared
                .lock()
                .unwrap()
                .accept(&vec![3; 256], 0x1000, 0)
                .unwrap();
            let saved = d.save();
            let mut restored = DotLcd::new(cfg).unwrap();
            restored.restore(&saved).unwrap();
            assert_eq!(restored.save(), saved);
            let checkpoint = d.checkpoint().unwrap();
            restored.validate_checkpoint(&checkpoint).unwrap();
            restored.restore_checkpoint(&checkpoint).unwrap();
            assert_eq!(restored.save(), saved);
            h.now = 64;
            restored.event(&mut Cx::new(&mut h, 0, 0, 0), 1);
            let s = restored.save();
            assert_eq!(
                s["status"],
                if stuck {
                    0
                } else if error {
                    0x10000
                } else {
                    1
                }
            );
            assert_eq!(h.irq.last().copied(), Some((90, !stuck && mask != 0)));
            let mut forged = saved.clone();
            forged["generation"] = 0.into();
            assert!(d.restore(&forged).is_err());
            let before = restored.save();
            assert!(w(&mut restored, &mut h, 0xfff30024, 1).is_some());
            assert_eq!(restored.save(), before);
        }
    }
    #[test]
    fn cancel_rejects_stale_completion_and_allows_next_transfer() {
        let mut d = DotLcd::new(Config {
            transfer_bytes: 256,
            delay_ticks: 64,
            never_complete: false,
            force_error: false,
        })
        .unwrap();
        let mut h = H::default();
        assert!(w(&mut d, &mut h, 0xfff300a0, 64).is_none());
        assert!(w(&mut d, &mut h, 0xfff30020, 0).is_none());
        d.shared.lock().unwrap().cancel(false).unwrap();
        assert!(d.shared.lock().unwrap().armed); // initial DMA configuration is not cancellation
        d.shared
            .lock()
            .unwrap()
            .accept(&vec![1; 256], 0x1000, 0)
            .unwrap();
        d.shared.lock().unwrap().cancel(false).unwrap();
        h.now = 64;
        d.event(&mut Cx::new(&mut h, 0, 0, 0), 1);
        assert_eq!(d.save()["status"], 0);
        assert!(w(&mut d, &mut h, 0xfff30020, 0).is_none());
        d.shared
            .lock()
            .unwrap()
            .accept(&vec![2; 256], 0x1000, 64)
            .unwrap();
        h.now = 128;
        d.event(&mut Cx::new(&mut h, 0, 0, 0), 3);
        assert_eq!(d.save()["status"], 1);
    }
}
#[cfg(test)]
mod configured_length_tests {
    use super::*;

    fn config(transfer_bytes: u32) -> Config {
        Config {
            transfer_bytes,
            delay_ticks: 64,
            never_complete: false,
            force_error: false,
        }
    }

    #[test]
    fn bounds_malformed_json_and_incompatible_checkpoint() {
        for bytes in [0, 1, 3, 257, 16 * 1024 * 1024 + 4, u32::MAX] {
            assert!(DotLcd::new(config(bytes)).is_err(), "{bytes}");
        }
        assert!(DotLcd::new(config(4)).is_ok());
        assert!(DotLcd::new(config(16 * 1024 * 1024)).is_ok());
        assert!(serde_json::from_value::<Config>(json!({"delay_ticks": 64})).is_err());
        assert!(
            serde_json::from_value::<Config>(
                json!({"delay_ticks": 64, "transfer_bytes": 4294967296u64})
            )
            .is_err()
        );
        let small = DotLcd::new(config(256)).unwrap();
        let mut large = DotLcd::new(config(512)).unwrap();
        assert!(
            large
                .validate_checkpoint(&small.checkpoint().unwrap())
                .is_err()
        );
        assert!(large.restore(&small.save()).is_err());
    }
}
