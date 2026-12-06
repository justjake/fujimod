//! Addressed 32-bit register file behind 16-bit serial frames.
//!
//! A transfer opens with a command frame: bit 15 set writes, clear reads, and
//! bits 14:0 address the first register. Each register then moves as two
//! frames, high half first, and the address steps by one per register. The
//! controller closes the transfer, which ends the command. Command and write
//! frames reply 0; a read replies with the register's halves.
//!
//! Only declared registers exist. Two declared inputs stand in for operations
//! the part performs but this model does not: ready bits always read as set
//! (a lock or completion flag), and command bits read back clear once written
//! (the operation they start has finished).
use fujimod_emulator_devices::Cx;
use fujimod_emulator_parts_io::spi::{Endpoint, Shift};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WordRegisterOptions {
    /// Declared registers and their reset values.
    pub registers: Vec<(u16, u32)>,
    /// Bits that read as set whatever was written.
    #[serde(default)]
    pub ready_bits: Vec<(u16, u32)>,
    /// Bits that a write starts and that read back clear.
    #[serde(default)]
    pub command_bits: Vec<(u16, u32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Phase {
    Idle,
    Write { address: u16, high: Option<u16> },
    Read { address: u16, low: Option<u16> },
}

pub struct WordRegisters {
    values: BTreeMap<u16, u32>,
    ready: BTreeMap<u16, u32>,
    command: BTreeMap<u16, u32>,
    phase: Phase,
}

fn bank(
    name: &str,
    entries: &[(u16, u32)],
    values: &BTreeMap<u16, u32>,
) -> Result<BTreeMap<u16, u32>, String> {
    let mut bits = BTreeMap::new();
    for &(address, mask) in entries {
        if !values.contains_key(&address) || mask == 0 || bits.insert(address, mask).is_some() {
            return Err(format!("invalid word register {name} bits"));
        }
    }
    Ok(bits)
}

impl WordRegisters {
    pub fn new(options: WordRegisterOptions) -> Result<Self, String> {
        let mut values = BTreeMap::new();
        for (address, reset) in options.registers {
            if address > 0x7fff || values.insert(address, reset).is_some() {
                return Err("invalid word register bank".into());
            }
        }
        if values.is_empty() {
            return Err("word register bank is empty".into());
        }
        let ready = bank("ready", &options.ready_bits, &values)?;
        let command = bank("command", &options.command_bits, &values)?;
        if ready
            .iter()
            .any(|(address, mask)| command.get(address).is_some_and(|c| c & mask != 0))
        {
            return Err("word register bits are both ready and command bits".into());
        }
        Ok(Self {
            values,
            ready,
            command,
            phase: Phase::Idle,
        })
    }
    fn value(&self, address: u16) -> u32 {
        self.values[&address] | self.ready.get(&address).copied().unwrap_or(0)
    }
    fn declared(&self, address: u16) -> Result<(), String> {
        if self.values.contains_key(&address) {
            Ok(())
        } else {
            Err(format!("undeclared word register {address:#06x}"))
        }
    }
    fn next(address: u16) -> Result<u16, String> {
        if address >= 0x7fff {
            Err("word register address overflows".into())
        } else {
            Ok(address + 1)
        }
    }
}

impl Endpoint for WordRegisters {
    fujimod_emulator_devices::checkpoint_fields!(values: BTreeMap<u16, u32>, phase: Phase);

    fn fingerprint(&self) -> Result<serde_json::Value, String> {
        Ok(
            serde_json::json!({"values": self.values, "ready": self.ready,
            "command": self.command, "phase": self.phase}),
        )
    }
    fn state(&self) -> serde_json::Value {
        serde_json::json!({"registers": self.values.keys()
            .map(|&address| (address, self.value(address))).collect::<Vec<_>>(),
            "phase": self.phase})
    }
    fn validate(&self, shift: Shift) -> Result<(), String> {
        if shift.bits != 16 {
            return Err("word registers take 16-bit frames".into());
        }
        match self.phase {
            Phase::Idle => self.declared(shift.word & 0x7fff),
            Phase::Write { address, .. } | Phase::Read { address, .. } => self.declared(address),
        }
    }
    fn transfer(&mut self, _: &mut Cx<'_>, shift: Shift, _: u64) -> Result<u16, String> {
        self.validate(shift)?;
        let (phase, reply) = match self.phase {
            Phase::Idle => {
                let address = shift.word & 0x7fff;
                if shift.word & 0x8000 != 0 {
                    (
                        Phase::Write {
                            address,
                            high: None,
                        },
                        0,
                    )
                } else {
                    (Phase::Read { address, low: None }, 0)
                }
            }
            Phase::Write {
                address,
                high: None,
            } => (
                Phase::Write {
                    address,
                    high: Some(shift.word),
                },
                0,
            ),
            Phase::Write {
                address,
                high: Some(high),
            } => {
                let value = u32::from(high) << 16 | u32::from(shift.word);
                let command = self.command.get(&address).copied().unwrap_or(0);
                self.values.insert(address, value & !command);
                (
                    Phase::Write {
                        address: Self::next(address)?,
                        high: None,
                    },
                    0,
                )
            }
            Phase::Read { address, low: None } => {
                let value = self.value(address);
                (
                    Phase::Read {
                        address,
                        low: Some(value as u16),
                    },
                    (value >> 16) as u16,
                )
            }
            Phase::Read {
                address,
                low: Some(low),
            } => (
                Phase::Read {
                    address: Self::next(address)?,
                    low: None,
                },
                low,
            ),
        };
        self.phase = phase;
        Ok(reply)
    }
    fn end_transfer(&mut self) -> Result<(), String> {
        let phase = std::mem::replace(&mut self.phase, Phase::Idle);
        match phase {
            Phase::Write { high: Some(_), .. } | Phase::Read { low: Some(_), .. } => {
                Err("word register transfer ended inside a register".into())
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::TestHost;

    fn part() -> WordRegisters {
        WordRegisters::new(WordRegisterOptions {
            registers: vec![
                (0x000, 0),
                (0x0c00, 0),
                (0x0c01, 0),
                (0x0c02, 0),
                (0x0471, 0),
            ],
            ready_bits: vec![(0x000, 0x1000_0000), (0x0471, 1)],
            command_bits: vec![(0x0c01, 7)],
        })
        .unwrap()
    }
    fn frames(part: &mut WordRegisters, words: &[u16]) -> Vec<u16> {
        let mut host = TestHost::new();
        let replies = words
            .iter()
            .map(|&word| {
                part.transfer(
                    &mut host.cx(),
                    Shift {
                        word,
                        bits: 16,
                        receive: true,
                    },
                    0,
                )
                .unwrap()
            })
            .collect();
        part.end_transfer().unwrap();
        replies
    }

    #[test]
    fn writes_auto_increment_and_reads_return_halves_high_first() {
        let mut part = part();
        assert_eq!(
            frames(&mut part, &[0x8c00, 0x3001, 0x3000, 0x1234, 0x5678]),
            [0; 5]
        );
        assert_eq!(frames(&mut part, &[0x0c00, 0, 0]), [0, 0x3001, 0x3000]);
        assert_eq!(
            frames(&mut part, &[0x0c00, 0, 0, 0, 0]),
            [0, 0x3001, 0x3000, 0x1234, 0x5678]
        );
    }

    #[test]
    fn ready_bits_read_set_and_command_bits_read_clear() {
        let mut part = part();
        assert_eq!(frames(&mut part, &[0x0000, 0, 0]), [0, 0x1000, 0]);
        frames(&mut part, &[0x8000, 0x0110, 0x0100]);
        assert_eq!(frames(&mut part, &[0x0000, 0, 0]), [0, 0x1110, 0x0100]);
        frames(&mut part, &[0x8c01, 0x0000, 0x0004]);
        assert_eq!(frames(&mut part, &[0x0c01, 0, 0]), [0, 0, 0]);
        assert_eq!(frames(&mut part, &[0x0471, 0, 0]), [0, 0, 1]);
    }

    #[test]
    fn refuses_undeclared_registers_and_split_registers() {
        let mut part = part();
        assert!(
            part.validate(Shift {
                word: 0x8c03,
                bits: 16,
                receive: true
            })
            .is_err()
        );
        assert!(
            part.validate(Shift {
                word: 0x0c00,
                bits: 8,
                receive: true
            })
            .is_err()
        );
        let mut host = TestHost::new();
        for word in [0x8c02, 0x0001] {
            part.transfer(
                &mut host.cx(),
                Shift {
                    word,
                    bits: 16,
                    receive: true,
                },
                0,
            )
            .unwrap();
        }
        assert!(part.end_transfer().is_err());
        assert!(
            WordRegisters::new(WordRegisterOptions {
                registers: vec![(1, 0)],
                ready_bits: vec![(2, 1)],
                command_bits: vec![],
            })
            .is_err()
        );
    }

    #[test]
    fn checkpoint_restores_values_and_phase() {
        let mut part = part();
        frames(&mut part, &[0x8c00, 0xaaaa, 0x5555]);
        let mut host = TestHost::new();
        part.transfer(
            &mut host.cx(),
            Shift {
                word: 0x0c00,
                bits: 16,
                receive: true,
            },
            0,
        )
        .unwrap();
        let saved = part.checkpoint().unwrap();
        let mut other = self::part();
        other.restore_checkpoint(&saved).unwrap();
        assert_eq!(
            other
                .transfer(
                    &mut host.cx(),
                    Shift {
                        word: 0,
                        bits: 16,
                        receive: true
                    },
                    0
                )
                .unwrap(),
            0xaaaa
        );
    }
}
