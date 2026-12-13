//! Host input automation over physical contacts and passive RAM observations.
//! This is not a peripheral: firmware checks are generated host postconditions.
//! The switch panel supplies electrical levels and raw sensor inputs. No guest memory is written.
use super::Session;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

mod actions;
pub use actions::{Confirmation, Contact, Turn};

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub address: u64,
    pub bytes: Vec<u8>,
    /// Optional physical RAM address of a little-endian 32-bit base pointer.
    pub pointer: Option<u64>,
}
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pose {
    pub position: String,
    pub ready: Vec<Check>,
    pub expected: Vec<Check>,
    /// A pose without checks completes once its contacts have been held this
    /// many ticks, for controls whose firmware scanner records are not located.
    #[serde(default)]
    pub hold_ticks: u64,
}
/// One host-visible control in the session's input catalog.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(tsify::Tsify)]
#[tsify(hashmap_as_object, missing_as_null)]
pub struct ControlInput {
    pub id: String,
    pub label: String,
    pub kind: String,
    pub supported: bool,
    /// Why an unsupported control is unavailable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[tsify(optional)]
    pub unavailable: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[tsify(optional)]
    pub positions: Option<Vec<ControlChoice>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[tsify(optional)]
    pub initial: Option<String>,
    /// The position that wakes the modeled supply, when this is its switch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[tsify(optional)]
    pub power_on_position: Option<String>,
    /// Rotary controls accept relative steps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[tsify(optional)]
    pub relative: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[tsify(optional)]
    pub width: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[tsify(optional)]
    pub height: Option<u16>,
    /// Shutter stages after the released pose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[tsify(optional)]
    pub stages: Option<Vec<ControlChoice>>,
}
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(tsify::Tsify)]
#[tsify(hashmap_as_object, missing_as_null)]
pub struct ControlChoice {
    pub id: String,
    pub label: String,
}
/// Host input queue progress.
#[derive(Clone, Debug, serde::Serialize, tsify::Tsify)]
#[tsify(hashmap_as_object, missing_as_null)]
pub struct QueueState {
    pub pending: usize,
    pub active: Option<ActiveTransition>,
    #[tsify(type = "Record<string, string>")]
    pub requested: BTreeMap<String, String>,
    pub completed: u64,
}
#[derive(Clone, Debug, serde::Serialize, tsify::Tsify)]
#[tsify(hashmap_as_object, missing_as_null)]
pub struct ActiveTransition {
    pub id: String,
    pub position: String,
    /// Guest tick as a decimal string.
    pub started: String,
}
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Actuator {
    pub id: String,
    pub momentary: bool,
    /// Ordered contact stages; the first is the released pose for a button.
    pub states: Vec<Pose>,
}
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub poll_ticks: u64,
    pub max_phase_ticks: u64,
    pub catalog: Vec<ControlInput>,
    pub actuators: Vec<Actuator>,
    #[serde(default)]
    pub interfaces: Vec<Interface>,
}
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Interface {
    Rotary {
        id: String,
        node: String,
        edges_per_step: i32,
    },
    Touch {
        id: String,
        node: String,
        width: u16,
        height: u16,
        offsets: [i16; 2],
    },
}
impl Interface {
    pub fn id(&self) -> &str {
        match self {
            Self::Rotary { id, .. } | Self::Touch { id, .. } => id,
        }
    }
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Transition {
    id: String,
    position: String,
    started: u64,
}
/// A host input applied when the guest clock reaches its time.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Scheduled {
    Press { id: String, stage: Option<String> },
    Release { id: String },
    Position { id: String, position: String },
    Rotate { id: String, steps: i32 },
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Due {
    at: u64,
    input: Scheduled,
}
/// Bound of host inputs waiting for their time.
const SCHEDULE_LIMIT: usize = 4096;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Driver {
    pub spec: Spec,
    #[serde(default)]
    scheduled: VecDeque<Due>,
    pending: VecDeque<Transition>,
    active: Option<Transition>,
    requested: BTreeMap<String, String>,
    completed: u64,
    /// Host only: a wait read the queue, so its run ends at the queue's next
    /// change instead of the host polling every `poll_ticks`.
    #[serde(skip)]
    watched: bool,
}
impl Driver {
    pub(crate) fn validate_checkpoint(&self, saved: &Self, now: u64) -> Result<(), String> {
        if self.spec != saved.spec
            || saved.pending.len() + usize::from(saved.active.is_some()) + saved.requested.len()
                > 64
        {
            return Err("host input snapshot policy or queue differs".into());
        }
        for transition in saved.active.iter().chain(&saved.pending) {
            if transition.started > now {
                return Err("host input snapshot starts after its board clock".into());
            }
            saved.pose(transition)?;
        }
        for (id, position) in &saved.requested {
            if !saved
                .actuator(id)?
                .states
                .iter()
                .any(|s| &s.position == position)
            {
                return Err("host input snapshot requested pose is absent".into());
            }
        }
        Ok(())
    }
    pub fn new(session: &Session, spec: Spec) -> Result<Self, String> {
        let panel = session
            .controls
            .as_ref()
            .ok_or("physical contacts are not connected")?;
        if spec.poll_ticks == 0
            || spec.max_phase_ticks < spec.poll_ticks
            || spec.catalog.len() > 256
        {
            return Err("invalid host contact sampling policy".into());
        }
        let mut names = BTreeSet::new();
        for actuator in &spec.actuators {
            let control = panel
                .spec()
                .controls
                .iter()
                .find(|c| c.id == actuator.id)
                .ok_or("contact observer names an absent control")?;
            if !names.insert(actuator.id.as_str())
                || actuator.states.len() != control.positions.len()
                || actuator
                    .states
                    .iter()
                    .zip(&control.positions)
                    .any(|(s, p)| s.position != *p)
                || actuator.momentary && actuator.states.len() < 2
            {
                return Err("contact observer poses differ from physical contacts".into());
            }
            for state in &actuator.states {
                let unchecked = state.ready.is_empty() && state.expected.is_empty();
                if actuator.momentary
                    && !(unchecked && state.hold_ticks > 0)
                    && (state.ready.is_empty() || state.expected.is_empty())
                {
                    return Err(
                        "momentary contact requires checked acknowledgment observations or a hold time"
                            .into(),
                    );
                }
                if state.hold_ticks > 0 && !unchecked {
                    return Err("a checked contact pose has no hold time".into());
                }
                if state.ready.len() + state.expected.len() > 128 {
                    return Err("contact observation exceeds its bound".into());
                }
                for check in state.ready.iter().chain(&state.expected) {
                    if check.bytes.is_empty() || check.bytes.len() > 64 {
                        return Err("contact observation requires 1..64 RAM bytes".into());
                    }
                    session.board.read_physical(
                        check.pointer.unwrap_or(check.address),
                        &mut vec![
                            0;
                            if check.pointer.is_some() {
                                4
                            } else {
                                check.bytes.len()
                            }
                        ],
                    )?;
                }
            }
        }
        if names.len() != panel.spec().controls.len() {
            return Err("contact observer omits a physical control".into());
        }
        let mut interface_names = BTreeSet::new();
        for interface in &spec.interfaces {
            if !interface_names.insert(interface.id()) {
                return Err("duplicate physical interface".into());
            }
            if names.contains(interface.id())
                && (!matches!(interface, Interface::Rotary { .. })
                    || !spec
                        .actuators
                        .iter()
                        .any(|a| a.id == interface.id() && a.momentary && a.states.len() == 2))
            {
                return Err("only a rotary interface may share a momentary push contact".into());
            }
            names.insert(interface.id());
            match interface {
                Interface::Rotary {
                    node,
                    edges_per_step,
                    ..
                } => {
                    if *edges_per_step == 0 || edges_per_step.unsigned_abs() > 64 {
                        return Err("invalid rotary edges per step".into());
                    }
                    session.board.inspect_capability::<dyn fujimod_emulator_devices::capability::RotaryInput, _>(
                        session.node(node)?,
                        |dial| dial.admit_edges(session.board.now(), 0),
                    )?;
                }
                Interface::Touch {
                    node,
                    width,
                    height,
                    ..
                } => {
                    if *width == 0 || *height == 0 || *width > 4096 || *height > 4096 {
                        return Err("invalid touch coordinate domain".into());
                    }
                    session.admit_touch(node, &[])?;
                }
            }
        }
        let mut ids = BTreeSet::new();
        for input in &spec.catalog {
            let id = input.id.as_str();
            if !ids.insert(id) || input.supported && !names.contains(id) {
                return Err("catalog identities differ from physical contacts".into());
            }
        }
        if names.iter().any(|id| !ids.contains(*id)) {
            return Err("catalog omits a physical control".into());
        }
        Ok(Self {
            spec,
            scheduled: VecDeque::new(),
            pending: VecDeque::new(),
            active: None,
            requested: BTreeMap::new(),
            completed: 0,
            watched: false,
        })
    }
    fn actuator(&self, id: &str) -> Result<&Actuator, String> {
        // A catalog hold may name a control's single action (`dial.press`) while
        // the compiled panel exposes that action under the control's own id.
        self.spec
            .actuators
            .iter()
            .find(|a| a.id == id)
            .or_else(|| {
                id.rsplit_once('.')
                    .and_then(|(control, _)| self.spec.actuators.iter().find(|a| a.id == control))
            })
            .ok_or_else(|| format!("physical control is unavailable: {id}"))
    }
    pub fn persistent_positions(&self, session: &Session) -> BTreeMap<String, String> {
        session
            .controls
            .as_ref()
            .map(|panel| {
                panel
                    .positions()
                    .iter()
                    .filter(|(id, _)| {
                        self.spec
                            .actuators
                            .iter()
                            .any(|a| a.id == **id && !a.momentary)
                    })
                    .map(|(id, p)| (id.clone(), p.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }
    pub(crate) fn scheduled_power_on(&self, control: &str, on: &str) -> Option<u64> {
        self.scheduled
            .iter()
            .find(|due| due.is_position(control, on))
            .map(|due| due.at)
    }

    pub(crate) fn complete_power_on(&mut self, control: &str, on: &str) {
        if let Some(index) = self
            .scheduled
            .iter()
            .position(|due| due.is_position(control, on))
        {
            self.scheduled.drain(..=index);
            self.completed += 1;
        }
    }

    pub(crate) fn reinstall(&self, session: &mut Session) -> Result<(), String> {
        if session.contact_driver.is_none() {
            session.configure_contact_driver(self.spec.clone())?;
        }
        let wake_tick = session.board.now();
        let next = session
            .contact_driver
            .as_mut()
            .ok_or("contact driver is absent")?;
        next.scheduled = self
            .scheduled
            .iter()
            .filter(|due| due.at >= wake_tick)
            .cloned()
            .collect();
        next.completed = self.completed;
        next.watched = self.watched;
        Ok(())
    }
    /// The panel control a catalog hold id names.
    pub fn hold_control(&self, id: &str) -> Result<String, String> {
        Ok(self.actuator(id)?.id.clone())
    }
    /// The position a boot hold selects.
    pub fn boot_position(&self, id: &str, stage: Option<&str>) -> Result<String, String> {
        let actuator = self.actuator(id)?;
        if !actuator.momentary {
            return Err("boot hold requires a momentary control or explicit position".into());
        }
        let state = if let Some(stage) = stage {
            actuator
                .states
                .iter()
                .skip(1)
                .find(|s| s.position == stage)
                .ok_or("unknown boot press stage")?
        } else {
            &actuator.states[1]
        };
        Ok(state.position.clone())
    }
    /// Neutral physical pose for a power-on hold; no running scanner is required.
    pub fn boot_release_position(&self, id: &str) -> Result<String, String> {
        let actuator = self.actuator(id)?;
        if !actuator.momentary {
            return Err("boot release requires a momentary control".into());
        }
        Ok(actuator.states[0].position.clone())
    }
    pub fn busy(&self) -> bool {
        self.active.is_some() || !self.pending.is_empty() || !self.scheduled.is_empty()
    }
    /// The guest time of the next scheduled host input.
    pub fn next_scheduled(&self) -> Option<u64> {
        self.scheduled.front().map(|due| due.at)
    }
    fn rotary(&self, id: &str) -> Result<(String, i32), String> {
        self.spec
            .interfaces
            .iter()
            .find_map(|i| match i {
                Interface::Rotary {
                    id: found,
                    node,
                    edges_per_step,
                } if found == id => Some((node.clone(), *edges_per_step)),
                _ => None,
            })
            .ok_or_else(|| format!("physical rotary control is unavailable: {id}"))
    }
    fn schedule(&mut self, at: u64, input: Scheduled) -> Result<(), String> {
        match &input {
            Scheduled::Press { id, .. } | Scheduled::Release { id } => {
                if !self.actuator(id)?.momentary {
                    return Err("use a position for a persistent control".into());
                }
            }
            Scheduled::Position { id, position } => {
                if !self
                    .actuator(id)?
                    .states
                    .iter()
                    .any(|s| &s.position == position)
                {
                    return Err(format!("{id} has no position {position}"));
                }
            }
            Scheduled::Rotate { id, .. } => {
                self.rotary(id)?;
            }
        }
        if self.scheduled.len() >= SCHEDULE_LIMIT {
            return Err("scheduled host inputs exceed their bound".into());
        }
        let index = self.scheduled.partition_point(|due| due.at <= at);
        self.scheduled.insert(index, Due { at, input });
        Ok(())
    }
    fn apply_due(&mut self, session: &mut Session) -> Result<(), String> {
        let now = session.board.now();
        while self.scheduled.front().is_some_and(|due| due.at <= now) {
            let due = self.scheduled.pop_front().unwrap();
            match due.input {
                Scheduled::Press { id, stage } => {
                    self.enqueue(session, &id, stage.as_deref(), false)?
                }
                Scheduled::Release { id } => self.enqueue(session, &id, None, true)?,
                Scheduled::Position { id, position } => {
                    let mut projected = session
                        .controls
                        .clone()
                        .ok_or("physical contacts are not connected")?;
                    for transition in &self.pending {
                        projected = projected.transition(&transition.id, &transition.position)?;
                    }
                    projected.transition(&id, &position)?;
                    self.pending.push_back(Transition {
                        id,
                        position,
                        started: now,
                    });
                }
                Scheduled::Rotate { id, steps } => {
                    let (node, per_step) = self.rotary(&id)?;
                    let edges = steps.checked_mul(per_step).ok_or("rotary step overflow")?;
                    session.rotate_edges(&node, edges)?;
                }
            }
        }
        Ok(())
    }
    pub fn set_watched(&mut self, watched: bool) {
        self.watched = watched;
    }
    fn progress(&self) -> (usize, bool, u64) {
        (self.pending.len(), self.active.is_some(), self.completed)
    }
    pub fn owns(&self, id: &str) -> bool {
        self.active.as_ref().is_some_and(|t| t.id == id) || self.pending.iter().any(|t| t.id == id)
    }
    fn enqueue(
        &mut self,
        session: &Session,
        id: &str,
        stage: Option<&str>,
        release: bool,
    ) -> Result<(), String> {
        let actuator = self.actuator(id)?;
        if !actuator.momentary {
            return Err("use set_position for a persistent control".into());
        }
        let target = if release {
            0
        } else if let Some(stage) = stage {
            actuator
                .states
                .iter()
                .position(|s| s.position == stage)
                .filter(|n| *n != 0)
                .ok_or("unknown physical press stage")?
        } else {
            1
        };
        let desired = actuator.states[target].position.clone();
        let mut projected = session
            .controls
            .clone()
            .ok_or("physical contacts are not connected")?;
        for transition in &self.pending {
            projected = projected.transition(&transition.id, &transition.position)?;
        }
        let current = actuator
            .states
            .iter()
            .position(|s| projected.positions().get(id) == Some(&s.position))
            .ok_or("physical contact pose is unknown")?;
        if current == target {
            return Ok(());
        }
        let positions: Vec<_> = if target > current {
            actuator.states[current + 1..=target]
                .iter()
                .map(|s| s.position.clone())
                .collect()
        } else {
            vec![desired.clone()]
        };
        let mut requested = self.requested.clone();
        if release {
            requested.remove(id);
        } else {
            requested.insert(id.into(), desired);
        }
        // Each accepted held control retains a release slot.
        if self.pending.len()
            + usize::from(self.active.is_some())
            + positions.len()
            + requested.len()
            > 64
        {
            return Err("physical contact queue is full; wait for accepted inputs".into());
        }
        for position in &positions {
            projected = projected.transition(id, position)?;
        }
        let now = session.board.now();
        for position in positions {
            self.pending.push_back(Transition {
                id: id.into(),
                position,
                started: now,
            });
        }
        self.requested = requested;
        Ok(())
    }
    fn matches(session: &Session, checks: &[Check]) -> Result<bool, String> {
        for check in checks {
            let mut bytes = vec![0; check.bytes.len()];
            let address = if let Some(pointer) = check.pointer {
                let mut base = [0; 4];
                session.board.read_physical(pointer, &mut base)?;
                let Some(address) = u64::from(u32::from_le_bytes(base)).checked_add(check.address)
                else {
                    return Ok(false);
                };
                address
            } else {
                check.address
            };
            if let Err(error) = session.board.read_physical(address, &mut bytes) {
                if check.pointer.is_some() {
                    return Ok(false);
                }
                return Err(error);
            }
            if bytes != check.bytes {
                return Ok(false);
            }
        }
        Ok(true)
    }
    fn pose(&self, transition: &Transition) -> Result<&Pose, String> {
        self.actuator(&transition.id)?
            .states
            .iter()
            .find(|s| s.position == transition.position)
            .ok_or_else(|| "queued contact pose is absent".to_string())
    }
    fn pump(&mut self, session: &mut Session) -> Result<(), String> {
        self.apply_due(session)?;
        let now = session.board.now();
        if let Some(active) = &self.active {
            let pose = self.pose(active)?;
            let held = now.saturating_sub(active.started) >= pose.hold_ticks;
            if !held
                || !Self::matches(session, &pose.ready)?
                || !Self::matches(session, &pose.expected)?
            {
                if now.saturating_sub(active.started) > self.spec.max_phase_ticks {
                    return Err(format!(
                        "physical contact acknowledgment timed out: {} {}",
                        active.id, active.position
                    ));
                }
                return Ok(());
            }
            self.completed += 1;
            self.active = None;
        }
        if let Some(next) = self.pending.front() {
            if !Self::matches(session, &self.pose(next)?.ready)? {
                if now.saturating_sub(next.started) > self.spec.max_phase_ticks {
                    return Err(format!(
                        "physical contact scanner is not ready: {}",
                        next.id
                    ));
                }
                return Ok(());
            }
            session.apply_contact_position(&next.id, &next.position)?;
            let mut next = self.pending.pop_front().unwrap();
            next.started = now;
            self.active = Some(next);
        }
        Ok(())
    }
    pub fn state(&self) -> QueueState {
        QueueState {
            pending: self.pending.len(),
            active: self.active.as_ref().map(|a| ActiveTransition {
                id: a.id.clone(),
                position: a.position.clone(),
                started: a.started.to_string(),
            }),
            requested: self.requested.clone(),
            completed: self.completed,
        }
    }
    pub fn fingerprint(&self) -> Result<serde_json::Value, String> {
        serde_json::to_value(self).map_err(|e| e.to_string())
    }
}

impl Due {
    fn is_position(&self, control: &str, wanted: &str) -> bool {
        matches!(&self.input, Scheduled::Position { id, position } if id == control && position == wanted)
    }
}
impl Session {
    pub fn admit_contact_input(
        &self,
        id: &str,
        stage: Option<&str>,
        release: bool,
    ) -> Result<(), String> {
        self.contact_driver
            .as_ref()
            .ok_or("physical input automation is not configured")?
            .clone()
            .enqueue(self, id, stage, release)
    }
    /// Apply a host input when the guest clock reaches `at`.
    pub fn schedule_input(&mut self, at: u64, input: Scheduled) -> Result<(), String> {
        self.contact_driver
            .as_mut()
            .ok_or("physical input automation is not configured")?
            .schedule(at, input)
    }
    pub fn configure_contact_driver(&mut self, mut spec: Spec) -> Result<(), String> {
        if self.contact_driver.is_some() {
            return Err("contact driver is already configured".into());
        }
        self.mark_power_switch(&mut spec.catalog)?;
        self.contact_driver = Some(Driver::new(self, spec)?);
        Ok(())
    }
    /// Record the modeled supply's switch position in a control catalog, so
    /// the installed driver's catalog is the one `control_state` reports.
    pub(crate) fn mark_power_switch(&self, catalog: &mut [ControlInput]) -> Result<(), String> {
        for input in catalog {
            let on = self
                .power_cycle
                .as_ref()
                .and_then(|cycle| cycle.switch_on_position(&input.id));
            match (&input.power_on_position, on) {
                (Some(given), Some(on)) if given != on => {
                    return Err(format!(
                        "control {} wakes the supply at {on}, not {given}",
                        input.id
                    ));
                }
                (Some(_), None) if self.power_cycle.is_some() => {
                    return Err(format!("control {} does not switch the supply", input.id));
                }
                // A driver reinstalled across a power cycle keeps its marks.
                (Some(_), None) => {}
                _ => input.power_on_position = on.map(str::to_owned),
            }
        }
        Ok(())
    }
    pub fn contact_input(
        &mut self,
        id: &str,
        stage: Option<&str>,
        release: bool,
    ) -> Result<(), String> {
        let mut driver = self
            .contact_driver
            .take()
            .ok_or("physical input automation is not configured")?;
        let result = driver
            .enqueue(self, id, stage, release)
            .and_then(|()| driver.pump(self));
        self.contact_driver = Some(driver);
        result
    }
    pub fn pump_contacts(&mut self) -> Result<(), String> {
        if let Some(mut driver) = self.contact_driver.take() {
            let result = driver.pump(self);
            self.contact_driver = Some(driver);
            result?;
        }
        Ok(())
    }
    /// Reuse the runtime scheduler, sampling contact acknowledgments at their
    /// declared guest-time boundaries without replenishing the caller's budget.
    pub fn run_with_limits(
        &mut self,
        count: u64,
        quantum: usize,
        pause_after: Option<u64>,
        until: Option<u64>,
    ) -> Result<(), String> {
        if count == 0 {
            return self.pump_contacts();
        }
        let start = self.total_instructions()?;
        let end = start
            .checked_add(count)
            .ok_or("instruction budget overflow")?;
        let pause_after = pause_after.map(|pause| {
            if pause <= start {
                start.saturating_add((quantum as u64).min(count))
            } else {
                pause
            }
        });
        self.run_window(end, quantum, pause_after, until)
    }

    fn total_instructions(&self) -> Result<u64, String> {
        self.board
            .instruction_counts()
            .into_iter()
            .try_fold(0u64, |a, b| a.checked_add(b))
            .ok_or_else(|| "instruction count overflow".into())
    }

    pub(super) fn synchronize_window(&mut self) -> Result<(), String> {
        match &mut self.window_action {
            Some(action) => (action.synchronize)(&self.board),
            None => Ok(()),
        }
    }

    /// Continue an existing host window across contact acknowledgments and
    /// passive observer stops, retaining its absolute instruction ceiling.
    /// A watched queue ends the window after the pump that changes it.
    pub fn run_window(
        &mut self,
        end: u64,
        quantum: usize,
        pause_after: Option<u64>,
        until: Option<u64>,
    ) -> Result<(), String> {
        let watched = self
            .contact_driver
            .as_ref()
            .filter(|d| d.watched)
            .map(Driver::progress);
        if !self.board.is_powered_off() {
            self.synchronize_window()?;
            self.pump_contacts()?;
        }
        if end <= self.total_instructions()? {
            if self.board.is_powered_off() {
                return Ok(());
            }
            return self.board.run_window(end, quantum, pause_after, until);
        }
        loop {
            if self.board.is_powered_off() {
                if until.is_some_and(|t| self.board.now() >= t) {
                    return Ok(());
                }
                if !self.advance_power_cycle(until)? {
                    return Ok(());
                }
                self.pump_contacts()?;
            }
            let current = self.total_instructions()?;
            if current >= end || until.is_some_and(|t| self.board.now() >= t) {
                return Ok(());
            }
            // A watched queue is sampled even when idle, so a change made by
            // the opening pump ends the window one poll later at most.
            // Transitions in flight are sampled every poll; scheduled inputs
            // wake the window at their own time.
            let horizon = match self.contact_driver.as_ref() {
                Some(driver)
                    if driver.active.is_some() || !driver.pending.is_empty() || driver.watched =>
                {
                    Some(
                        self.board
                            .now()
                            .saturating_add(driver.spec.poll_ticks)
                            .min(until.unwrap_or(u64::MAX)),
                    )
                }
                Some(driver) => driver
                    .next_scheduled()
                    .map(|at| at.min(until.unwrap_or(u64::MAX)))
                    .or(until),
                None => until,
            };
            let horizon = horizon
                .into_iter()
                .chain(
                    self.window_action
                        .as_ref()
                        .map(|action| self.board.now().saturating_add(action.interval.get())),
                )
                .min();
            let before = (self.board.now(), current);
            let execution = self.board.run_window(end, quantum, pause_after, horizon);
            self.synchronize_window()?;
            execution?;
            if self.board.is_powered_off() {
                continue;
            }
            self.pump_contacts()?;
            if watched.is_some() && watched != self.contact_driver.as_ref().map(Driver::progress) {
                return Ok(());
            }
            let after = (self.board.now(), self.total_instructions()?);
            if after == before
                || horizon.is_none_or(|h| self.board.now() < h)
                || pause_after.is_some_and(|pause| after.1 >= pause)
            {
                return Ok(());
            }
        }
    }
}
