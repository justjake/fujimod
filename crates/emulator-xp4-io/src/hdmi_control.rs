//! GFX HDMI first control word only; its reset zero is an explicit input.
use fujimod_emulator_devices::{Cx, Device};
use serde::{Deserialize, Serialize};
use serde_json::Value;
pub const ADDRESS: u64 = 0xfff7b020;
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HdmiControl { initial: u32, word: u32 }
impl HdmiControl {
    pub fn new(initial: u32) -> Self { Self { initial, word: initial } }
    fn check(&self, state: &Self) -> Result<(), String> {
        if state.initial != self.initial || (state.word ^ self.initial) & !1 != 0 {
            return Err("Unreachable HDMI control word".into());
        }
        Ok(())
    }
}
impl Device for HdmiControl {
    fn name(&self) -> &'static str { "xp4-hdmi-control-bit0" }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        if address == ADDRESS && size == 4 { return self.word.into(); }
        cx.unmodeled(); 0
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        if address != ADDRESS || size != 4 || value > u32::MAX.into() || ((value as u32) ^ self.initial) & !1 != 0 {
            cx.unmodeled(); return;
        }
        self.word = value as u32;
    }
    fn save(&self) -> Value { serde_json::to_value(self).unwrap_or(Value::Null) }
    fn restore(&mut self, value: &Value) -> Result<(), String> {
        let next: Self = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        self.check(&next)?; *self = next; Ok(())
    }
    fn checkpoint(&self) -> Result<fujimod_emulator_devices::checkpoint::Checkpoint, String> {
        fujimod_emulator_devices::checkpoint::Checkpoint::encode(self.name(), self)
    }
    fn validate_checkpoint(&self, saved: &fujimod_emulator_devices::checkpoint::Checkpoint) -> Result<(), String> {
        self.check(&saved.decode::<Self>(self.name())?)
    }
    fn restore_checkpoint(&mut self, saved: &fujimod_emulator_devices::checkpoint::Checkpoint) -> Result<(), String> {
        self.validate_checkpoint(saved)?; *self = saved.decode(self.name())?; Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::TestHost;
    #[test]
    fn first_guest_read_modify_write_is_bounded() {
        let mut dev = HdmiControl::new(0);
        let mut host = TestHost::new();
        let mut cx = host.cx(); assert_eq!(dev.read(&mut cx, ADDRESS, 4), 0); assert!(!cx.is_unmodeled());
        let mut cx = host.cx(); dev.write(&mut cx, ADDRESS, 4, 1); assert!(!cx.is_unmodeled());
        let mut cx = host.cx(); assert_eq!(dev.read(&mut cx, ADDRESS, 4), 1);
        let saved = dev.checkpoint().unwrap();
        assert!(HdmiControl::new(0).restore_checkpoint(&saved).is_ok());
        assert!(HdmiControl::new(2).restore_checkpoint(&saved).is_err());
        let mut cx = host.cx(); dev.write(&mut cx, ADDRESS, 4, 2); assert!(cx.is_unmodeled());
        let mut cx = host.cx(); dev.read(&mut cx, ADDRESS + 4, 4); assert!(cx.is_unmodeled());
        let mut cx = host.cx(); dev.read(&mut cx, ADDRESS, 1); assert!(cx.is_unmodeled());
    }
}
