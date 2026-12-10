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
}

/// A supply shared between the devices that drive it and its session.
pub type SharedSupply = Arc<Mutex<dyn PowerSupply>>;
