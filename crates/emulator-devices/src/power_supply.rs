//! The board supply as seen by the session that power cycles it.
//!
//! A power controller that can cut the supply and wake it again implements
//! [`PowerSupply`]. The session reads the supply state and the next deadline,
//! advances the powered-off interval, and hands the controller's retained
//! bytes to the cold constructor.
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Supply {
    On,
    Off,
    Wake,
}

/// An external power controller's supply state and retained storage.
pub trait PowerSupply: Send {
    fn supply(&self) -> Supply;
    /// The earliest virtual tick at which the controller changes state.
    fn next_deadline(&self) -> Option<u64>;
    /// Process every deadline up to and including `at`.
    fn advance(&mut self, at: u64) -> Result<(), String>;
    /// What the controller keeps while the supply is off, or `None` when the
    /// controller's storage is not wired.
    fn retained(&self) -> Option<Vec<u8>>;
    /// Deliver the level of a wired physical wake switch.
    fn switch(&mut self, _at: u64, _on: bool) -> Result<(), String> {
        Err("power switch is not connected to the supply".into())
    }
}

/// A supply shared between the devices that drive it and its session.
pub type SharedSupply = Arc<Mutex<dyn PowerSupply>>;

/// A serial peer's power hold write and backed register words.
#[derive(Clone)]
pub struct SerialHold {
    pub register: u8,
    pub off_value: u16,
    pub retained_registers: Vec<u8>,
}

/// A supply with a guest-controlled hold and a switch wake input.
/// The device that reads the hold calls `drop_supply` at its deadline.
pub struct SwitchSupply {
    supply: Supply,
    retained: Vec<u8>,
}

impl Default for SwitchSupply {
    fn default() -> Self {
        Self::new(Vec::new())
    }
}

impl SwitchSupply {
    pub fn new(retained: Vec<u8>) -> Self {
        Self {
            supply: Supply::On,
            retained,
        }
    }

    pub fn drop_supply(&mut self) {
        self.supply = Supply::Off;
    }

    pub fn restore(&mut self, supply: Supply, retained: Vec<u8>) {
        self.supply = supply;
        self.retained = retained;
    }
}

impl PowerSupply for SwitchSupply {
    fn supply(&self) -> Supply {
        self.supply
    }

    fn next_deadline(&self) -> Option<u64> {
        None
    }

    fn advance(&mut self, _at: u64) -> Result<(), String> {
        Ok(())
    }

    fn retained(&self) -> Option<Vec<u8>> {
        Some(self.retained.clone())
    }

    fn switch(&mut self, _at: u64, on: bool) -> Result<(), String> {
        if on && self.supply == Supply::Off {
            self.supply = Supply::Wake;
        }
        Ok(())
    }
}
