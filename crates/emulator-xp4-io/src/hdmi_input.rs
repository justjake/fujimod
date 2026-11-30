//! Explicit external HDMI input word; no physical default is inferred.
use fujimod_emulator_devices::{Cx, Device, checkpoint::Checkpoint};
pub const ADDRESS: u64 = 0xfff4a200;
pub struct HdmiInput(pub u32);
impl Device for HdmiInput {
    fn name(&self) -> &'static str { "xp4-hdmi-input" }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        if address == ADDRESS && size == 4 { return self.0.into(); }
        cx.unmodeled(); 0
    }
    fn write(&mut self, cx: &mut Cx<'_>, _: u64, _: u8, _: u64) { cx.unmodeled(); }
    fn checkpoint(&self) -> Result<Checkpoint, String> { Checkpoint::encode(self.name(), &self.0) }
    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        if saved.decode::<u32>(self.name())? != self.0 { return Err("HDMI input differs".into()); }
        Ok(())
    }
    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> { self.validate_checkpoint(saved) }
}
#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::TestHost;
    #[test]
    fn explicit_word_is_read_only_and_checkpoints_retain_input_identity() {
        for value in [0, 1, 0x8000_0000] {
            let mut input = HdmiInput(value);
            let mut host = TestHost::new();
            let mut cx = host.cx();
            assert_eq!(input.read(&mut cx, ADDRESS, 4), u64::from(value));
            assert!(!cx.is_unmodeled());
            let mut cx = host.cx(); input.read(&mut cx, ADDRESS, 1); assert!(cx.is_unmodeled());
            let mut cx = host.cx(); input.read(&mut cx, ADDRESS + 4, 4); assert!(cx.is_unmodeled());
            let mut cx = host.cx(); input.write(&mut cx, ADDRESS, 4, 0); assert!(cx.is_unmodeled());
            let saved = input.checkpoint().unwrap();
            assert!(HdmiInput(value).restore_checkpoint(&saved).is_ok());
            assert!(HdmiInput(value ^ 1).restore_checkpoint(&saved).is_err());
        }
    }
}
