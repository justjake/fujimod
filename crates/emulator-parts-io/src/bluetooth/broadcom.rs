//! Bounded Broadcom patch RAM transport. The controller stores writes in
//! order and records the launch request. Patch code stays inert.
use serde::{Deserialize, Serialize};

const INITIAL_BAUD: u32 = 115_200;
const MAX_WRITES: usize = 4096;
const MAX_BYTES: usize = 512 * 1024;
const MAX_WRITE_BYTES: usize = 251;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Write {
    address: u32,
    #[serde(with = "fujimod_emulator_devices::checkpoint::bytes")]
    data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Broadcom {
    baud: u32,
    downloading: bool,
    launched: bool,
    writes: Vec<Write>,
}
impl Default for Broadcom {
    fn default() -> Self {
        Self {
            baud: INITIAL_BAUD,
            downloading: false,
            launched: false,
            writes: Vec::new(),
        }
    }
}
impl Broadcom {
    pub(super) fn valid(&self) -> bool {
        matches!(self.baud, INITIAL_BAUD | 1_500_000)
            && !(self.downloading && self.launched)
            && (self.downloading || self.launched || self.writes.is_empty())
            && (!self.launched || !self.writes.is_empty())
            && self.writes.len() <= MAX_WRITES
            && self.writes.iter().all(|w| {
                !w.data.is_empty()
                    && w.data.len() <= MAX_WRITE_BYTES
                    && u64::from(w.address) + w.data.len() as u64 <= 1u64 << 32
            })
            && self
                .writes
                .iter()
                .try_fold(0usize, |n, w| n.checked_add(w.data.len()))
                .is_some_and(|n| n <= MAX_BYTES)
    }

    /// Validate the entire command before changing state. Repeated writes are
    /// retained in order, allowing overlapping RAM updates without inventing a
    /// chip address map. A new download explicitly replaces the previous image.
    pub(super) fn command(&mut self, opcode: u16, args: &[u8]) -> Result<(), String> {
        if !self.valid() {
            return Err("invalid Broadcom controller state".into());
        }
        match opcode {
            0xfc18 => {
                if args.len() != 6 || args[..2] != [0, 0] {
                    return Err("invalid Broadcom baud parameters".into());
                }
                let baud = u32::from_le_bytes(args[2..].try_into().unwrap());
                if !matches!(baud, INITIAL_BAUD | 1_500_000) {
                    return Err("unsupported Broadcom baud rate".into());
                }
                self.baud = baud;
            }
            0xfc2e => {
                if !args.is_empty() {
                    return Err("invalid Broadcom download parameters".into());
                }
                self.writes.clear();
                self.downloading = true;
                self.launched = false;
            }
            0xfc4c => {
                if !self.downloading || !(5..=255).contains(&args.len()) {
                    return Err("invalid Broadcom RAM write".into());
                }
                let address = u32::from_le_bytes(args[..4].try_into().unwrap());
                let data = &args[4..];
                if u64::from(address) + data.len() as u64 > 1u64 << 32 {
                    return Err("Broadcom RAM write address overflow".into());
                }
                let bytes: usize = self.writes.iter().map(|w| w.data.len()).sum();
                if self.writes.len() >= MAX_WRITES || bytes + data.len() > MAX_BYTES {
                    return Err("Broadcom patch storage limit".into());
                }
                self.writes.push(Write {
                    address,
                    data: data.to_vec(),
                });
            }
            0xfc4e => {
                if args != [255; 4] || !self.downloading || self.writes.is_empty() {
                    return Err("unsupported Broadcom launch".into());
                }
                self.downloading = false;
                self.launched = true;
                self.baud = INITIAL_BAUD;
            }
            _ => return Err(format!("unsupported Broadcom command {opcode:#06x}")),
        }
        Ok(())
    }
    pub(super) fn diagnostic_state(&self) -> serde_json::Value {
        serde_json::json!({
            "baud": self.baud,
            "downloading": self.downloading,
            "launched": self.launched,
            "writes": self.writes.len(),
            "bytes": self.writes.iter().map(|w|w.data.len()).sum::<usize>()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn write(address: u32, data: &[u8]) -> Vec<u8> {
        let mut b = address.to_le_bytes().to_vec();
        b.extend(data);
        b
    }
    fn rejected(c: &mut Broadcom, op: u16, args: &[u8]) {
        let before = c.clone();
        assert!(c.command(op, args).is_err());
        assert_eq!(*c, before);
    }
    #[test]
    fn download_launch_and_new_download() {
        let mut c = Broadcom::default();
        assert!(c.valid());
        assert_eq!(c.diagnostic_state()["baud"], 115200);
        c.command(0xfc18, &[0, 0, 0x60, 0xe3, 0x16, 0]).unwrap();
        c.command(0xfc2e, &[]).unwrap();
        c.command(0xfc4c, &write(0x100, &[1, 2, 3])).unwrap();
        c.command(0xfc4c, &write(0x101, &[9])).unwrap();
        assert_eq!(c.writes[0].data, [1, 2, 3]);
        assert_eq!(c.writes[1].data, [9]);
        c.command(0xfc4e, &[255; 4]).unwrap();
        assert!(c.valid());
        assert_eq!(
            c.diagnostic_state(),
            serde_json::json!({"baud":115200,"downloading":false,"launched":true,"writes":2,"bytes":4})
        );
        rejected(&mut c, 0xfc4c, &write(0, &[1]));
        c.command(0xfc2e, &[]).unwrap();
        assert!(c.writes.is_empty());
        assert!(!c.launched);
    }
    #[test]
    fn malformed_unsupported_and_out_of_order_commands_are_atomic() {
        let mut c = Broadcom::default();
        for (op, args) in [
            (0xfc27, vec![]),
            (0x0c03, vec![]),
            (0xfc18, vec![0; 5]),
            (0xfc18, vec![0; 6]),
            (0xfc2e, vec![1]),
            (0xfc4c, write(0, &[1])),
            (0xfc4e, vec![255; 4]),
        ] {
            rejected(&mut c, op, &args);
        }
        c.command(0xfc2e, &[]).unwrap();
        rejected(&mut c, 0xfc4c, &[0; 4]);
        rejected(&mut c, 0xfc4c, &write(u32::MAX, &[1, 2]));
        rejected(&mut c, 0xfc4c, &write(0, &[0; 252]));
        rejected(&mut c, 0xfc4e, &[255; 4]);
        c.command(0xfc4c, &write(u32::MAX, &[1])).unwrap();
        rejected(&mut c, 0xfc4e, &[0; 4]);
        assert!(c.valid());
    }
    #[test]
    fn byte_budget_is_independent_of_write_count() {
        let mut c = Broadcom {
            downloading: true,
            ..Broadcom::default()
        };
        c.writes = (0..MAX_BYTES / MAX_WRITE_BYTES)
            .map(|_| Write {
                address: 0,
                data: vec![0; MAX_WRITE_BYTES],
            })
            .collect();
        let remaining = MAX_BYTES % MAX_WRITE_BYTES;
        c.command(0xfc4c, &write(0, &vec![0; remaining])).unwrap();
        assert!(c.valid());
        assert!(c.writes.len() < MAX_WRITES);
        rejected(&mut c, 0xfc4c, &write(0, &[1]));
        c.writes.push(Write {
            address: 0,
            data: vec![1],
        });
        assert!(!c.valid());
    }
    #[test]
    fn bounded_storage_and_checkpoint_validation() {
        let mut c = Broadcom::default();
        c.command(0xfc2e, &[]).unwrap();
        c.writes = (0..MAX_WRITES)
            .map(|_| Write {
                address: 0,
                data: vec![0],
            })
            .collect();
        assert!(c.valid());
        rejected(&mut c, 0xfc4c, &write(0, &[1]));
        let checkpoint =
            fujimod_emulator_devices::checkpoint::Checkpoint::encode("bcm", &c).unwrap();
        let round: Broadcom = checkpoint.decode("bcm").unwrap();
        assert_eq!(c, round);
        assert!(round.valid());
        c.writes.push(Write {
            address: 0,
            data: vec![1],
        });
        assert!(!c.valid());
        let mut c = Broadcom {
            launched: true,
            ..Broadcom::default()
        };
        assert!(!c.valid());
        c.launched = false;
        c.baud = 0;
        assert!(!c.valid());
        let mut c = Broadcom {
            downloading: true,
            ..Broadcom::default()
        };
        c.writes.push(Write {
            address: 0,
            data: vec![],
        });
        assert!(!c.valid());
        let mut json = serde_json::to_value(Broadcom::default()).unwrap();
        json["unknown"] = true.into();
        assert!(serde_json::from_value::<Broadcom>(json).is_err());
    }
}
