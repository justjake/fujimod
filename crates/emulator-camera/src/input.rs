//! Synchronous physical input for automation hosts. The session owns the
//! contacts, including any held across operations and checkpoint restores.
use fujimod_catalog_resolution::ResolvedConfiguration;
use fujimod_emulator_boot::InputReadiness;
use fujimod_emulator_session::{
    Session,
    contact_driver::{Confirmation, Contact, Scheduled, Turn},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Button<'a> {
    Press(Option<&'a str>),
    Hold(Option<&'a str>),
    Release,
}

/// Evidence for the requested pose. A pulse also reports its release edge.
/// No transition means no new scanner observation.
#[derive(serde::Serialize)]
pub struct Delivery {
    pub control: String,
    pub from: String,
    pub position: String,
    pub confirmation: Option<Confirmation>,
    pub confirmed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release: Option<Confirmation>,
}

impl Delivery {
    fn new(from: String, pose: Contact) -> Self {
        let confirmation = (from != pose.position).then_some(pose.confirmation);
        Self {
            control: pose.id,
            from,
            position: pose.position,
            confirmation,
            confirmed: confirmation == Some(Confirmation::Scanner),
            release: None,
        }
    }
}

/// A single host request. Waits use the guest clock and the panel's sampling
/// interval. No CPU store observer or firmware-specific remote is installed.
pub struct Input<'a> {
    session: &'a mut Session,
    resolved: &'a ResolvedConfiguration,
    quantum: usize,
    ticks_per_second: u64,
}

impl<'a> Input<'a> {
    pub fn new(
        session: &'a mut Session,
        resolved: &'a ResolvedConfiguration,
        quantum: usize,
        ticks_per_second: u64,
    ) -> Self {
        Self {
            session,
            resolved,
            quantum,
            ticks_per_second,
        }
    }

    fn require_power(&self, phase: &str) -> Result<(), String> {
        if self.session.powered_off() {
            return Err(format!("camera powered off during {phase}"));
        }
        Ok(())
    }

    fn current(&self, id: &str) -> Result<String, String> {
        self.session
            .controls
            .as_ref()
            .and_then(|panel| panel.positions().get(id))
            .cloned()
            .ok_or_else(|| format!("no current position for {id}"))
    }

    fn wait(&mut self, phase: &str, readiness: Option<&InputReadiness>) -> Result<(), String> {
        let deadline = self
            .session
            .board
            .now()
            .saturating_add(self.ticks_per_second.saturating_mul(5));
        loop {
            self.require_power(phase)?;
            let driver = self
                .session
                .contact_driver
                .as_ref()
                .ok_or("physical input driver disconnected")?;
            if !driver.busy()
                && !readiness
                    .map(|r| r.pending(self.session))
                    .transpose()?
                    .unwrap_or(false)
            {
                return Ok(());
            }
            let now = self.session.board.now();
            if now >= deadline {
                return Err(format!(
                    "timed out waiting for {phase}, queue {:?}",
                    driver.state()
                ));
            }
            let end = now
                .saturating_add(driver.spec.poll_ticks.max(1))
                .min(deadline);
            let before = self.session.board.instruction_counts();
            self.session
                .run_window(u64::MAX, self.quantum, None, Some(end))?;
            if self.session.board.now() == now && self.session.board.instruction_counts() == before
            {
                return Err(format!("camera stopped during {phase} at guest tick {now}"));
            }
        }
    }

    fn ready(&mut self) -> Result<(), String> {
        let readiness = InputReadiness::for_camera(self.resolved)?;
        self.wait("application readiness", readiness.as_ref())
    }

    fn edge(&mut self, pose: &Contact, release: bool) -> Result<(), String> {
        self.require_power(&pose.id)?;
        self.session.contact_input(
            &pose.id,
            (!release).then_some(pose.position.as_str()),
            release,
        )?;
        self.wait("contact acknowledgment", None)?;
        self.verify(pose)
    }

    fn verify(&self, pose: &Contact) -> Result<(), String> {
        let actual = self.current(&pose.id)?;
        if actual != pose.position {
            return Err(format!(
                "{} settled at {actual}, expected {}",
                pose.id, pose.position
            ));
        }
        Ok(())
    }

    pub fn button(&mut self, id: &str, action: Button<'_>) -> Result<Delivery, String> {
        let up = self.session.contact_driver_spec()?.release(id)?;
        let stage = match action {
            Button::Release => {
                // Always admit release, even with a pending press or busy UI.
                let from = self.current(&up.id)?;
                self.edge(&up, true)
                    .map_err(|e| format!("{id} release: {e}"))?;
                return Ok(Delivery::new(from, up));
            }
            Button::Press(stage) | Button::Hold(stage) => stage,
        };
        let down = self.session.contact_driver_spec()?.press(id, stage)?;
        self.wait("prior inputs", None)?;
        let from = self.current(&down.id)?;
        let pulse = matches!(action, Button::Press(_));
        if pulse && from != up.position {
            return Err(format!("{id} is held at {from}, release it before a pulse"));
        }
        if from == down.position {
            return Ok(Delivery::new(from, down));
        }
        self.session.admit_contact_input(&down.id, stage, false)?;
        if pulse {
            self.ready()
                .map_err(|e| format!("{id} before press: {e}"))?;
        }
        if let Err(error) = self.edge(&down, false) {
            let mut cause = format!("{id} press to {}: {error}", down.position);
            if pulse && let Err(release) = self.edge(&up, true) {
                cause.push_str(&format!(", release uncertain: {release}"));
            }
            return Err(cause);
        }
        let mut delivery = Delivery::new(from, down);
        if pulse {
            self.edge(&up, true)
                .map_err(|e| format!("{id} release uncertain: {e}"))?;
            delivery.release = Some(up.confirmation);
            delivery.confirmed &= up.confirmation == Confirmation::Scanner;
        }
        Ok(delivery)
    }

    pub fn position(&mut self, id: &str, position: &str) -> Result<Delivery, String> {
        let mut pose = self.session.contact_driver_spec()?.position(id, position)?;
        // The supply switch is independent of the firmware scanner. While
        // off, the queue cannot drain, but physical positions still persist.
        if self.session.is_power_switch(id) || self.session.powered_off() {
            let from = self.current(id)?;
            if from != position {
                self.session.set_position(id, position)?;
                self.verify(&pose)?;
            }
            pose.confirmation = Confirmation::Device;
            return Ok(Delivery::new(from, pose));
        }

        self.wait("prior inputs", None)?;
        let from = self.current(id)?;
        if from != position {
            self.session.admit_position(id, position)?;
            self.session.schedule_input(
                self.session.board.now(),
                Scheduled::Position {
                    id: id.into(),
                    position: position.into(),
                },
            )?;
            self.session.pump_contacts()?;
            self.wait("position acknowledgment", None)
                .map_err(|e| format!("{id} to {position}: {e}"))?;
            self.verify(&pose)?;
        }
        Ok(Delivery::new(from, pose))
    }

    /// A true encoder receives signed edges. A two-contact dial needs a
    /// separate down/up pair per step so even a long turn fits the queue.
    pub fn turn(&mut self, id: &str, steps: i32) -> Result<Option<Delivery>, String> {
        if steps.unsigned_abs() > 100 {
            return Err("steps must be within 100".into());
        }
        self.require_power(id)?;
        match self.session.contact_driver_spec()?.turn(id, steps)? {
            Turn::Encoder => {
                self.session.rotation(id, steps)?;
                self.ready()?;
                let (node, edges) = self.session.rotation(id, steps)?;
                self.session.rotate_edges(&node, edges)?;
                Ok(None)
            }
            Turn::Contact(member) => {
                let mut last = None;
                for step in 1..=steps.unsigned_abs() {
                    last = Some(
                        self.button(&member, Button::Press(None))
                            .map_err(|e| format!("{id} detent {step}: {e}"))?,
                    );
                }
                Ok(last)
            }
        }
    }

    pub fn touch(&mut self, id: &str, phase: &str, x: u16, y: u16) -> Result<(), String> {
        self.require_power(id)?;
        let (node, script) = self.session.touch_input(id, phase, x, y)?;
        self.session.touch(&node, &script)
    }
}
