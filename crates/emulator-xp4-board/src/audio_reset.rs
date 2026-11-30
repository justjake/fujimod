//! Narrow serial-audio reset hypothesis. Timing is reconstructed; no FIFO,
//! codec, interrupt, DMA or audio-output behavior is modeled.
use fujimod_emulator_devices::{Cx, Device, checkpoint::Checkpoint};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
pub const ADDRESSES: [u64; 2] = [0xfff4f01c, 0xfff7801c];
const NAME: &str = "xp4-audio-reset";
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioResetConfig {
    pub delay_ticks: u64,
    #[serde(default)]
    pub never_complete: bool,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    generation: u64,
    deadline: Option<u64>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioReset {
    config: AudioResetConfig,
    generations: [u64; 2],
    pending: [Option<Pending>; 2],
}
impl AudioReset {
    pub fn new(config: AudioResetConfig) -> Result<Self, String> {
        if !(1..=54_000_000).contains(&config.delay_ticks) {
            return Err("Invalid XP4 audio reset delay".into());
        }
        Ok(Self {
            config,
            generations: [0; 2],
            pending: [None, None],
        })
    }
    fn index(cx: &mut Cx<'_>, address: u64, size: u8) -> Option<usize> {
        if size != 4 || address & 3 != 0 {
            cx.unsupported(format!(
                "XP4 audio reset unsupported width/alignment at {address:#x}"
            ));
            return None;
        }
        match ADDRESSES.iter().position(|&x| x == address) {
            Some(i) => Some(i),
            None => {
                cx.unsupported(format!("XP4 audio reset unknown address {address:#x}"));
                None
            }
        }
    }
    fn validate(&self, other: &Self) -> Result<(), String> {
        if self.config != other.config
            || other.pending.iter().enumerate().any(|(i, p)| {
                p.as_ref().is_some_and(|p| {
                    p.generation != other.generations[i]
                        || p.deadline.is_none() != other.config.never_complete
                })
            })
        {
            return Err("Invalid or mismatched XP4 audio reset checkpoint".into());
        }
        Ok(())
    }
}
impl Device for AudioReset {
    fn name(&self) -> &'static str {
        NAME
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        let Some(i) = Self::index(cx, address, size) else {
            return 0;
        };
        u64::from(self.pending[i].is_some())
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        let Some(i) = Self::index(cx, address, size) else {
            return;
        };
        if value != 1 {
            cx.unsupported(format!("XP4 audio reset unsupported command {value:#x}"));
            return;
        }
        let Some(g) = self.generations[i]
            .checked_add(1)
            .filter(|g| *g <= u64::MAX >> 1)
        else {
            cx.fail("XP4 audio reset generation overflow");
            return;
        };
        let deadline = if self.config.never_complete {
            None
        } else {
            match cx.now().checked_add(self.config.delay_ticks) {
                Some(t) => Some(t),
                None => {
                    cx.fail("XP4 audio reset deadline overflow");
                    return;
                }
            }
        };
        self.generations[i] = g;
        self.pending[i] = Some(Pending {
            generation: g,
            deadline,
        });
        if let Some(t) = deadline {
            cx.schedule(t, (g << 1) | i as u64);
        }
    }
    fn event(&mut self, cx: &mut Cx<'_>, token: u64) {
        let i = (token & 1) as usize;
        let g = token >> 1;
        if self.pending[i]
            .as_ref()
            .is_some_and(|p| p.generation == g && p.deadline.is_some_and(|at| at <= cx.now()))
        {
            self.pending[i] = None;
        }
    }
    fn save(&self) -> Value {
        json!(self)
    }
    fn restore(&mut self, v: &Value) -> Result<(), String> {
        let other: Self = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
        self.validate(&other)?;
        *self = other;
        Ok(())
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode(NAME, self)
    }
    fn validate_checkpoint(&self, c: &Checkpoint) -> Result<(), String> {
        self.validate(&c.decode(NAME)?)
    }
    fn restore_checkpoint(&mut self, c: &Checkpoint) -> Result<(), String> {
        self.validate_checkpoint(c)?;
        *self = c.decode(NAME)?;
        Ok(())
    }
    fn fingerprint(&self) -> Result<Value, String> {
        Ok(self.save())
    }
}
