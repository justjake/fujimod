//! Power cycling an XP5 board: the latch pin releases the supply rail, the
//! power controller's wake alarm restores it, and the controller's registers
//! are what survives. The rebuilt board has fresh processors and devices.
use crate::session::Inputs;
use fujimod_emulator_devices::xp5::power_rail::PowerRail;
use fujimod_emulator_session::Session;
use fujimod_emulator_session::durable;
use fujimod_emulator_session::power_cycle::{ColdBoot, ColdEpoch, PowerCycle};
use std::cell::RefCell;
use std::rc::Rc;

/// The controls of the most recently rebuilt board. A host that drove the
/// first board's inputs reads the new ones here after each power cycle.
pub type LatestInputs = Rc<RefCell<Option<Inputs>>>;

/// How the caller opens one epoch of the board: with the power rail wired into
/// the board's resources and the epoch (virtual tick and instruction counters)
/// in `OpenOptions::epoch`.
pub type OpenEpoch =
    Box<dyn FnMut(PowerRail, Option<(u64, Vec<u64>)>) -> Result<(Session, Inputs), String>>;

struct Restart {
    open: OpenEpoch,
    latest: LatestInputs,
}
impl ColdBoot for Restart {
    fn build(
        &mut self,
        tick: u64,
        counts: Vec<u64>,
        retained: Vec<u8>,
    ) -> Result<ColdEpoch, String> {
        let rail = PowerRail::cold(&retained)?;
        let (session, inputs) = (self.open)(rail.clone(), Some((tick, counts)))?;
        *self.latest.borrow_mut() = Some(inputs);
        Ok(ColdEpoch {
            session,
            supply: rail.supply(),
        })
    }
}

/// Open the first epoch with a new power rail and install the cold
/// constructor that opens every later one the same way. `open` must wire the
/// rail it is given into the board's resources.
pub fn open_power_cycling(
    mut open: OpenEpoch,
    media: durable::Spec,
) -> Result<(Session, Inputs, LatestInputs), String> {
    let rail = PowerRail::new();
    let (mut session, inputs) = open(rail.clone(), None)?;
    let latest = LatestInputs::default();
    session.configure_power_cycle(PowerCycle::new(
        rail.supply(),
        media,
        Box::new(Restart {
            open,
            latest: latest.clone(),
        }),
    ))?;
    Ok((session, inputs, latest))
}
