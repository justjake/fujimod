//! Session-owned cold reconstruction after loss of the modeled supply.
use crate::{Session, durable};
use fujimod_emulator_devices::power_supply::{SharedSupply, Supply};

/// A reconstructed session and the fresh supply wired to it.
pub struct ColdEpoch {
    pub session: Session,
    pub supply: SharedSupply,
}

/// Rebuild the same checked board with fresh processors and devices. The
/// supplied state belongs to the external power controller and the epoch
/// counters belong to the host timeline, not to the fresh processors.
pub trait ColdBoot {
    fn build(
        &mut self,
        tick: u64,
        instructions: Vec<u64>,
        retained: Vec<u8>,
    ) -> Result<ColdEpoch, String>;

    /// Prepare the initial program after the new epoch receives its retained media.
    fn after_media_restored(&mut self, _session: &mut Session) -> Result<(), String> {
        Ok(())
    }
}

pub struct PowerCycle {
    supply: SharedSupply,
    media: durable::Spec,
    logic_inputs: Vec<String>,
    builder: Box<dyn ColdBoot>,
    retained: Option<durable::Media>,
    ram: Vec<(u64, usize)>,
    switch: Option<(String, String)>,
}
impl PowerCycle {
    pub fn new(supply: SharedSupply, media: durable::Spec, builder: Box<dyn ColdBoot>) -> Self {
        Self {
            supply,
            media,
            logic_inputs: Vec::new(),
            builder,
            retained: None,
            ram: Vec::new(),
            switch: None,
        }
    }
    /// Retain declared physical RAM ranges across reconstructed epochs.
    pub fn with_retained_ram(mut self, ranges: Vec<(u64, usize)>) -> Self {
        self.ram = ranges;
        self
    }
    /// Preserve the declared external input levels across loss of power.
    pub fn with_logic_inputs(mut self, inputs: Vec<String>) -> Self {
        self.logic_inputs = inputs;
        self
    }
    /// The supply this cycle follows; it changes at each cold epoch.
    pub fn supply(&self) -> &SharedSupply {
        &self.supply
    }

    /// Name the panel control and the position that closes the power switch.
    pub fn with_switch(mut self, control: String, on: String) -> Self {
        self.switch = Some((control, on));
        self
    }
    pub(crate) fn switch_on_position(&self, id: &str) -> Option<&str> {
        self.switch
            .as_ref()
            .and_then(|(control, on)| (control == id).then_some(on.as_str()))
    }
    pub(crate) fn clear_retained(&mut self) {
        self.retained = None;
    }
}
impl Session {
    /// Whether a device has removed the camera's supply.
    pub fn powered_off(&self) -> bool {
        self.board.is_powered_off()
    }

    /// Whether this position control is wired to the modeled supply.
    pub fn is_power_switch(&self, id: &str) -> bool {
        self.power_cycle
            .as_ref()
            .and_then(|cycle| cycle.switch_on_position(id))
            .is_some()
    }

    /// Whether the modeled supply's physical switch is in its open position.
    pub fn power_switch_is_open(&self) -> bool {
        let Some((id, on)) = self
            .power_cycle
            .as_ref()
            .and_then(|cycle| cycle.switch.as_ref())
        else {
            return false;
        };
        self.controls
            .as_ref()
            .and_then(|panel| panel.positions().get(id))
            .is_some_and(|position| position != on)
    }

    pub(crate) fn forward_power_switch(&self, id: &str, position: &str) -> Result<bool, String> {
        if let Some(cycle) = &self.power_cycle
            && let Some((control, on)) = &cycle.switch
            && control == id
        {
            let power = cycle.supply.clone();
            let mut power = power.lock().map_err(|_| "power supply poisoned")?;
            power.switch(self.board.now(), position == on)?;
            return Ok(self.board.is_powered_off() && power.supply() == Supply::Wake);
        }
        Ok(false)
    }

    /// Install the board-specific cold constructor before the first instruction.
    pub fn configure_power_cycle(&mut self, cycle: PowerCycle) -> Result<(), String> {
        if self.power_cycle.is_some() || !self.board.epoch_is_unexecuted() {
            return Err("power cycle must be configured before execution".into());
        }
        for name in &cycle.logic_inputs {
            self.resources.logic_level(name)?;
            self.resources.wire_users(name)?;
        }
        let power = cycle.supply.clone();
        if power
            .lock()
            .map_err(|_| "power supply poisoned")?
            .retained()
            .is_none()
        {
            return Err("power supply has no retained state".into());
        }
        self.power_cycle = Some(cycle);
        if let Some(mut driver) = self.contact_driver.take() {
            let result = self.mark_power_switch(&mut driver.spec.catalog);
            self.contact_driver = Some(driver);
            if let Err(error) = result {
                self.power_cycle = None;
                return Err(error);
            }
        }
        Ok(())
    }

    /// Advance the powered-off interval, returning true when a new epoch was
    /// installed. A time limit may stop the interval before the wake deadline.
    pub(crate) fn advance_power_cycle(&mut self, until: Option<u64>) -> Result<bool, String> {
        let mut cycle = self
            .power_cycle
            .take()
            .ok_or("supply off has no cold boot constructor")?;
        let result = (|| {
            if cycle.retained.is_none() {
                cycle.retained = Some(durable::Media::capture(self, &cycle.media)?);
            }
            let power = cycle.supply.clone();
            let (supply, due) = {
                let state = power.lock().map_err(|_| "power supply poisoned")?;
                (state.supply(), state.next_deadline())
            };
            if supply != Supply::Off && supply != Supply::Wake {
                return Err("board and power supply state disagree".into());
            }
            let scheduled = cycle.switch.as_ref().and_then(|(control, on)| {
                self.contact_driver
                    .as_ref()?
                    .scheduled_power_on(control, on)
                    .map(|at| at.max(self.board.now()))
            });
            let Some(target) = [
                (supply == Supply::Wake).then(|| self.board.now()),
                due,
                until,
                scheduled,
            ]
            .into_iter()
            .flatten()
            .min() else {
                return Ok(false);
            };
            if target < self.board.now() {
                return Err("wake boundary moved backward".into());
            }
            self.board.advance_unpowered(target)?;
            let retained = {
                let mut state = power.lock().map_err(|_| "power supply poisoned")?;
                state.advance(target)?;
                if scheduled == Some(target)
                    && let Some((control, on)) = &cycle.switch
                {
                    let panel = self
                        .controls
                        .as_ref()
                        .ok_or("power switch panel is absent")?;
                    let next_panel = panel.transition(control, on)?;
                    state.switch(target, true)?;
                    self.controls = Some(next_panel);
                    if let Some(driver) = &mut self.contact_driver {
                        driver.complete_power_on(control, on);
                    }
                }
                if state.supply() != Supply::Wake {
                    return Ok(false);
                }
                state
                    .retained()
                    .ok_or("power supply state is unavailable")?
            };
            let counts = self.board.instruction_counts();
            let inputs = cycle
                .logic_inputs
                .iter()
                .map(|name| Ok((name.clone(), self.resources.logic_level(name)?.high())))
                .collect::<Result<Vec<_>, String>>()?;
            let ColdEpoch {
                session: mut next,
                supply: next_supply,
            } = cycle
                .builder
                .build(target, counts.clone(), retained.clone())?;
            if next.power_cycle.is_some()
                || next.board.now() != target
                || next.board.instruction_counts() != counts
                || !next.board.epoch_is_unexecuted()
            {
                return Err(
                    "cold constructor did not preserve the timeline and fresh processor state"
                        .into(),
                );
            }
            next.board
                .set_execution_policy(self.board.execution_policy())?;
            {
                let next_power = next_supply.lock().map_err(|_| "power supply poisoned")?;
                if next_power.supply() != Supply::On
                    || next_power.retained().as_deref() != Some(retained.as_slice())
                {
                    return Err("cold constructor did not retain power-controller state".into());
                }
            }
            // Copy once from the old board to the freshly reconstructed board.
            // The bounded buffer avoids a second full-RAM allocation.
            if !cycle.ram.is_empty() {
                for &(base, size) in &cycle.ram {
                    self.board.validate_backing(base, size)?;
                    next.board.validate_backing(base, size)?;
                }
                let mut buffer = vec![0; 1024 * 1024];
                for &(base, size) in &cycle.ram {
                    let mut offset = 0;
                    while offset < size {
                        let count = buffer.len().min(size - offset);
                        let address = base
                            .checked_add(offset as u64)
                            .ok_or("retained RAM range overflows")?;
                        self.board.inspect_backing(address, &mut buffer[..count])?;
                        next.board.restore_backing(address, &buffer[..count])?;
                        offset += count;
                    }
                }
            }
            cycle
                .retained
                .as_ref()
                .unwrap()
                .apply(&mut next, &cycle.media)?;
            for (name, high) in inputs {
                next.logic_input(&name, high)?;
            }
            cycle.builder.after_media_restored(&mut next)?;
            if let Some(panel) = &self.controls {
                let mut positions = self.initial_positions.clone();
                if let Some(driver) = &self.contact_driver {
                    positions.extend(driver.persistent_positions(self));
                }
                if let Some((control, _)) = &cycle.switch
                    && let Some(position) = panel.positions().get(control)
                {
                    positions.insert(control.clone(), position.clone());
                }
                next.set_initial_control_positions(positions)?;
                if next.controls.is_none() {
                    next.configure_controls(panel.spec().clone())?;
                }
                if let Some(driver) = &self.contact_driver {
                    driver.reinstall(&mut next)?;
                }
            }
            next.synchronize_window()?;
            cycle.retained = None;
            cycle.supply = next_supply;
            *self = next;
            Ok(true)
        })();
        self.power_cycle = Some(cycle);
        result
    }
}
