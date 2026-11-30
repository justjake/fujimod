//! GFX100S 2.13 table destinations from the selected 20-descriptor-table batch
//! and three frontend upload helpers at 0x011C4480, 0x011C508C and 0x011C516C.
//! Last writes are host observations. Physical effects and reads are unknown.
use fujimod_emulator_devices::{Cx, Device, checkpoint::Checkpoint};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const WINDOWS: [(u64, u64); 14] = [
    (0xfff68000, 0xfff68014),
    (0xfff68108, 0xfff6811c),
    (0xfff68200, 0xfff68270),
    (0xfff68300, 0xfff68318),
    (0xfff68400, 0xfff684d4),
    (0xfff68500, 0xfff6851c),
    (0xfff68534, 0xfff6856c),
    (0xfff68600, 0xfff68670),
    (0xfff68700, 0xfff68724),
    (0xfff68800, 0xfff6885c),
    (0xfff68900, 0xfff68954),
    (0xfff68a00, 0xfff68af0),
    (0xfff68c00, 0xfff68ca4),
    (0xfff68d00, 0xfff68d04),
];

pub const FRONTEND_WINDOWS: [(u64, u64); 3] = [
    (0xfff59000, 0xfff59900),
    (0xfff5a000, 0xfff5ac00),
    (0xfff5b000, 0xfff5bc00),
];
pub type TableUpload = TableWords<false>;
pub type FrontendTables = TableWords<true>;

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableWords<const FRONTEND: bool> {
    last_writes: BTreeMap<u64, u32>,
}

impl<const FRONTEND: bool> TableWords<FRONTEND> {
    fn supported(address: u64) -> bool {
        let windows = if FRONTEND {
            &FRONTEND_WINDOWS[..]
        } else {
            &WINDOWS[..]
        };
        address % 4 == 0
            && windows
                .iter()
                .any(|&(start, end)| start <= address && address < end)
    }

    fn supported_word(address: u64, value: u32) -> bool {
        // The last plane in each of the two larger transfers uses LDRB with stride four.
        // Only low-byte values have a source-backed write at those destinations.
        !FRONTEND
            || !matches!(address, 0xfff5a800..0xfff5ac00 | 0xfff5b800..0xfff5bc00)
            || value <= 0xff
    }

    fn checked(self) -> Result<Self, String> {
        if self.last_writes.iter().any(|(&address, &word)| {
            !Self::supported(address) || !Self::supported_word(address, word)
        }) {
            return Err("Out-of-range GFX100S table upload checkpoint".into());
        }
        Ok(self)
    }
}

impl<const FRONTEND: bool> Device for TableWords<FRONTEND> {
    fn name(&self) -> &'static str {
        if FRONTEND {
            "gfx100s-frontend-tables"
        } else {
            "gfx100s-table-upload"
        }
    }

    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        cx.unsupported(format!(
            "Unsupported GFX100S table read {address:#x}/{size}"
        ));
        0
    }

    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        if size == 4 && Self::supported(address) {
            if let Ok(word) = u32::try_from(value)
                && Self::supported_word(address, word)
            {
                self.last_writes.insert(address, word);
                return;
            }
        }
        cx.unsupported(format!(
            "Unsupported GFX100S table write {address:#x}/{size}={value:#x}"
        ));
    }

    fn save(&self) -> Value {
        serde_json::json!(self)
    }
    fn restore(&mut self, v: &Value) -> Result<(), String> {
        *self = serde_json::from_value::<Self>(v.clone())
            .map_err(|e| e.to_string())?
            .checked()?;
        Ok(())
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode(self.name(), self)
    }
    fn validate_checkpoint(&self, c: &Checkpoint) -> Result<(), String> {
        c.decode::<Self>(self.name())?.checked().map(|_| ())
    }
    fn restore_checkpoint(&mut self, c: &Checkpoint) -> Result<(), String> {
        *self = c.decode::<Self>(self.name())?.checked()?;
        Ok(())
    }
    fn fingerprint(&self) -> Result<Value, String> {
        Ok(self.save())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::recording::RecordingHost;

    #[test]
    fn all_selected_writes_and_repeated_words_are_observed() {
        let mut d = TableUpload::default();
        let mut h = RecordingHost::default();
        assert!(d.last_writes.is_empty());
        for (start, end) in WINDOWS {
            for a in (start..end).step_by(4) {
                let mut cx = Cx::new(&mut h, 1, 0x5af98, 0);
                d.write(&mut cx, a, 4, a);
                assert!(cx.refusal().is_none());
            }
        }
        assert_eq!(d.last_writes.len(), 301);
        for a in (0xfff68a00..0xfff68a30).step_by(4) {
            let mut cx = Cx::new(&mut h, 1, 0x5af98, 0);
            d.write(&mut cx, a, 4, 0xffffffff);
            assert!(cx.refusal().is_none());
            assert_eq!(d.last_writes[&a], u32::MAX);
        }
        assert_eq!(d.last_writes.len(), 301);
        assert!(h.events.is_empty() && h.irqs.is_empty() && h.core_irqs.is_empty());
        assert!(d.next_deadline(0).is_none());
    }

    #[test]
    fn each_edge_all_reads_and_wrong_widths_refuse_without_mutation() {
        let mut d = TableUpload::default();
        let mut h = RecordingHost::default();
        for (start, end) in WINDOWS {
            for a in [start - 4, start + 1, end - 1, end] {
                let mut cx = Cx::new(&mut h, 1, 0, 0);
                d.write(&mut cx, a, 4, 1);
                assert!(cx.refusal().is_some());
            }
            for a in (start..end).step_by(4) {
                let mut cx = Cx::new(&mut h, 1, 0, 0);
                d.read(&mut cx, a, 4);
                assert!(cx.refusal().is_some());
            }
            for width in [1, 2, 3, 8] {
                let mut cx = Cx::new(&mut h, 1, 0, 0);
                d.write(&mut cx, start, width, 1);
                assert!(cx.refusal().is_some());
            }
            let mut cx = Cx::new(&mut h, 1, 0, 0);
            d.write(&mut cx, start, 4, 1 << 32);
            assert!(cx.refusal().is_some());
        }
        assert!(d.last_writes.is_empty());
    }

    #[test]
    fn partial_checkpoint_rejects_unknown_words_atomically() {
        let mut d = TableUpload::default();
        let mut h = RecordingHost::default();
        d.write(&mut Cx::new(&mut h, 1, 0, 0), WINDOWS[0].0, 4, 1);
        let cp = d.checkpoint().unwrap();
        let mut restored = TableUpload::default();
        restored.restore_checkpoint(&cp).unwrap();
        assert_eq!(d.save(), restored.save());
        let mut bad = d.save();
        bad["last_writes"][WINDOWS[0].1.to_string()] = serde_json::json!(2);
        assert!(restored.restore(&bad).is_err());
        assert_eq!(d.save(), restored.save());
    }

    #[test]
    fn frontend_words_accept_full_range_and_keep_distinct_checkpoint_identity() {
        let mut device = FrontendTables::default();
        let mut host = RecordingHost::default();
        let start = FRONTEND_WINDOWS[0].0;
        for (low, high) in FRONTEND_WINDOWS {
            for address in (low..high).step_by(4) {
                let mut cx = Cx::new(&mut host, 1, 0x5af98, 0);
                let value = if matches!(address,0xfff5a800..0xfff5ac00|0xfff5b800..0xfff5bc00) {
                    255
                } else {
                    address ^ 0x55555555
                };
                device.write(&mut cx, address, 4, value);
                assert!(cx.refusal().is_none());
            }
        }
        assert_eq!(device.last_writes.len(), 2112);
        let mut cx = Cx::new(&mut host, 1, 0x5af98, 0);
        device.write(&mut cx, start, 4, u32::MAX.into());
        assert_eq!(device.last_writes[&start], u32::MAX);
        assert!(cx.refusal().is_none());
        let saved = device.checkpoint().unwrap();
        let mut resumed = FrontendTables::default();
        resumed.restore_checkpoint(&saved).unwrap();
        assert_eq!(device.save(), resumed.save());
        assert!(TableUpload::default().validate_checkpoint(&saved).is_err());
        assert!(
            device
                .validate_checkpoint(&TableUpload::default().checkpoint().unwrap())
                .is_err()
        );
        assert!(host.events.is_empty() && host.irqs.is_empty() && host.core_irqs.is_empty());
        assert!(device.next_deadline(0).is_none());
    }

    #[test]
    fn frontend_rejects_reads_neighbours_wrong_widths_and_foreign_state() {
        let mut device = FrontendTables::default();
        let mut host = RecordingHost::default();
        let (start, end) = FRONTEND_WINDOWS[0];
        for address in FRONTEND_WINDOWS
            .iter()
            .flat_map(|&(a, b)| (a..b).step_by(4))
        {
            let mut cx = Cx::new(&mut host, 1, 0, 0);
            device.read(&mut cx, address, 4);
            assert!(cx.refusal().is_some());
        }
        for (address, width) in [
            (start - 4, 4),
            (end, 4),
            (end - 1, 4),
            (start + 1, 4),
            (start, 1),
            (start, 2),
            (start, 8),
            (0xfff5ac00, 4),
            (0xfff5bc00, 4),
            (WINDOWS[0].0, 4),
        ] {
            let mut cx = Cx::new(&mut host, 1, 0, 0);
            device.write(&mut cx, address, width, 1);
            assert!(cx.refusal().is_some());
        }
        for a in [0xfff5a800, 0xfff5abfc, 0xfff5b800, 0xfff5bbfc] {
            let mut cx = Cx::new(&mut host, 1, 0, 0);
            device.write(&mut cx, a, 4, 0x100);
            assert!(cx.refusal().is_some());
            let mut state = device.save();
            state["last_writes"][a.to_string()] = 256.into();
            assert!(device.restore(&state).is_err());
        }
        let mut state = device.save();
        state["last_writes"][end.to_string()] = 1.into();
        assert!(device.restore(&state).is_err());
        assert!(device.last_writes.is_empty());
    }
}
