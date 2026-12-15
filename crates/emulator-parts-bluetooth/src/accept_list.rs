//! Bluetooth Core 5.4 Vol 4 Part E §§7.8.14–17. The list is shared by
//! advertising and scanning. No address resolution is performed here.
use super::{address_valid, random_address_valid};
use serde::{Deserialize, Serialize};

/// A virtual controller resource limit, independent of the scan history.
pub(super) const CAPACITY: u8 = 16;

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct AcceptList(Vec<(u8, [u8; 6])>);

fn entry(kind: u8, address: [u8; 6]) -> Option<(u8, [u8; 6])> {
    match kind {
        0 if address_valid(address) => Some((kind, address)),
        1 if random_address_valid(address) => Some((kind, address)),
        // Anonymous advertisements share one entry. Legacy reports still
        // require a public or random address.
        0xff => Some((kind, [0; 6])),
        _ => None,
    }
}

impl AcceptList {
    pub fn valid(&self) -> bool {
        self.0.len() <= usize::from(CAPACITY)
            && self
                .0
                .iter()
                .enumerate()
                .all(|(i, &key)| entry(key.0, key.1) == Some(key) && !self.0[..i].contains(&key))
    }

    pub fn contains(&self, kind: u8, address: [u8; 6]) -> bool {
        self.0.contains(&(kind, address))
    }

    pub fn update(&mut self, opcode: u16, args: &[u8], in_use: bool) -> u8 {
        if in_use {
            return 0x0c;
        }
        if opcode == 0x2010 && args.is_empty() {
            self.0.clear();
            return 0;
        }
        let [kind, address @ ..] = args else {
            return 0x12;
        };
        let Ok(bytes) = address.try_into() else {
            return 0x12;
        };
        let Some(key) = entry(*kind, bytes) else {
            return 0x12;
        };
        match (opcode, self.0.iter().position(|k| *k == key)) {
            (0x2011, Some(_)) => 0,
            (0x2011, None) if self.0.len() >= usize::from(CAPACITY) => 0x07,
            (0x2011, None) => {
                self.0.push(key);
                0
            }
            (0x2012, Some(index)) => {
                self.0.swap_remove(index);
                0
            }
            // Missing-entry status follows Zephyr v4.3.0, ull_filter.c:1053.
            // https://github.com/zephyrproject-rtos/zephyr/blob/v4.3.0/subsys/bluetooth/controller/ll_sw/ull_filter.c#L1037-L1053
            (0x2012, None) => 0x02,
            _ => 0x12,
        }
    }
}
