//! A running camera's physical controls, built from the catalog.
//!
//! The firmware sees controls only as electrical inputs: GPIO levels, ADC
//! voltages and serial status bits. Two things let a host operate them:
//!
//! - The wiring: the electrical levels every control position presents,
//!   composed across controls that share a wire. The session holds it as
//!   its `SwitchPanel`.
//! - The input confirmation: for every position, the firmware key scanner
//!   records that must read ready before it changes and must report it
//!   afterwards. The session holds it as its `contact_driver`.
//!
//! Both come from the catalog and the session's device graph; ADC thresholds
//! are read from the firmware's loaded configuration.
#![forbid(unsafe_code)]

mod graph;
mod interfaces;
mod keys;
mod mask;
mod panel;

use std::collections::{BTreeMap, BTreeSet};

use fujimod_catalog::reference::ResolvedSelection;
use fujimod_catalog_controls::{AdcInterval, facts::ConfigurationLocation};
use fujimod_catalog_wiring::{Located, LocatedControl, ScannerRecord};
use fujimod_emulator_devices::parts::switch_panel;
use fujimod_emulator_session::{
    Session,
    contact_driver::{self, Check, ControlChoice, ControlInput, Pose},
};
use serde_json::Value;

pub use graph::Nodes;
pub use keys::{Keys, check_key, set_gpio, set_key};

/// Bytes of the firmware's loaded configuration block, by offset.
pub trait Calibration {
    /// `length` bytes at `offset`, or `None` outside the block.
    fn bytes(&self, offset: u32, length: usize) -> Option<Vec<u8>>;
}

/// A configuration image held in memory.
impl Calibration for Vec<u8> {
    fn bytes(&self, offset: u32, length: usize) -> Option<Vec<u8>> {
        let start = usize::try_from(offset).ok()?;
        self.get(start..start.checked_add(length)?)
            .map(<[u8]>::to_vec)
    }
}

/// The configuration block a running session's firmware has loaded.
pub struct LiveCalibration<'a> {
    session: &'a Session,
    base: u64,
}

impl<'a> LiveCalibration<'a> {
    /// Locate the loaded block; refuses before the firmware has loaded it.
    pub fn new(session: &'a Session, location: ConfigurationLocation) -> Result<Self, String> {
        let base = match location {
            ConfigurationLocation::Direct { address } => address,
            ConfigurationLocation::Pointer { address } => {
                let mut bytes = [0; 4];
                session.board.read_physical(address, &mut bytes)?;
                u64::from(u32::from_le_bytes(bytes))
            }
        };
        if base == 0 {
            return Err("the firmware has not loaded its configuration yet".into());
        }
        Ok(Self { session, base })
    }
}

impl Calibration for LiveCalibration<'_> {
    fn bytes(&self, offset: u32, length: usize) -> Option<Vec<u8>> {
        let mut bytes = vec![0; length];
        self.session
            .board
            .read_physical(self.base.checked_add(u64::from(offset))?, &mut bytes)
            .ok()?;
        Some(bytes)
    }
}

/// One control the compiled panel cannot offer, and why.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Problem {
    pub control: String,
    pub reason: String,
}

/// The wiring and input confirmation built for one session.
#[derive(Clone)]
pub struct Controls {
    /// Electrical levels of every control position.
    pub wiring: switch_panel::Spec,
    /// Scanner checks that confirm each position change.
    pub confirmation: contact_driver::Spec,
    /// Electronic controls that could not be compiled.
    pub problems: Vec<Problem>,
}

/// The ready and expected memory checks of each pose.
struct Checks<'a> {
    nodes: &'a Nodes<'a>,
    calibration: Option<&'a dyn Calibration>,
    location: Option<ConfigurationLocation>,
    /// A loader panel exists before the firmware loads its configuration, so
    /// calibrated bands contribute no checks until the REC panel replaces it.
    provisional: bool,
    /// Calibration offsets of every admitted band on each ADC channel.
    channel_tags: BTreeMap<u8, BTreeSet<u32>>,
    /// The located predicate behind each scanner record.
    sources: BTreeMap<u64, &'a fujimod_catalog_wiring::Wire>,
}

fn configuration_offsets(interval: &AdcInterval) -> Option<[u32; 2]> {
    match interval {
        AdcInterval::ConfigurationU16 { lower, upper, .. } => Some([*lower, *upper]),
        AdcInterval::Literal { .. } => None,
    }
}

impl Checks<'_> {
    fn check(&self, address: u64, bytes: Vec<u8>) -> Result<Check, String> {
        Ok(Check {
            address: self.nodes.physical(address, bytes.len() as u64)?,
            bytes,
            pointer: None,
        })
    }

    fn pose(&self, observation: &panel::Observation) -> Result<Pose, String> {
        let mut ready = Vec::new();
        let mut expected = Vec::new();
        let mut tags = BTreeSet::new();
        for observed in &observation.records {
            let ScannerRecord {
                address: base,
                stride,
                physical,
                kind,
                source,
                lower,
                upper,
            } = observed.record;
            let stable = observed
                .stable_offset
                .ok_or("Scanner observation has no stable state offset")?;
            let bounds: Vec<u8> = match stride {
                28 => [(lower as u16).to_le_bytes(), (upper as u16).to_le_bytes()].concat(),
                _ => [lower.to_le_bytes(), upper.to_le_bytes()].concat(),
            };
            ready.push(self.check(base, physical.to_le_bytes().to_vec())?);
            ready.push(self.check(base + 9, vec![kind])?);
            ready.push(self.check(base + 12, [source.to_le_bytes().to_vec(), bounds].concat())?);
            expected.push(self.check(base + u64::from(stable), vec![observed.expected])?);
            // A button on a shared ladder must preserve its neighboring dial
            // pose. Check every admitted calibration band on that channel.
            if let Some(wire) = self.sources.get(&base) {
                for (channel, _) in wire.kind.analog_terms() {
                    tags.extend(
                        self.channel_tags
                            .get(&channel)
                            .into_iter()
                            .flatten()
                            .copied(),
                    );
                }
            }
        }
        if !tags.is_empty() && (self.calibration.is_none() || self.location.is_none()) {
            if !self.provisional {
                return Err("Calibrated input has no checked loaded-calibration location".into());
            }
            tags.clear();
        }
        for tag in tags {
            let raw = self
                .calibration
                .and_then(|calibration| calibration.bytes(tag, 2))
                .ok_or("Calibration observation exceeds its input")?;
            match self.location {
                Some(ConfigurationLocation::Pointer { address }) => ready.push(Check {
                    address: u64::from(tag),
                    bytes: raw,
                    pointer: Some(self.nodes.physical(address, 4)?),
                }),
                Some(ConfigurationLocation::Direct { address }) => {
                    ready.push(self.check(address + u64::from(tag), raw)?)
                }
                None => {
                    return Err(
                        "Calibrated input has no checked loaded-calibration location".into(),
                    );
                }
            }
        }
        Ok(Pose {
            position: observation.position.clone(),
            ready,
            expected,
            hold_ticks: 0,
        })
    }
}

fn choices(positions: &[String]) -> Vec<ControlChoice> {
    positions
        .iter()
        .map(|id| ControlChoice {
            id: id.clone(),
            label: id.clone(),
        })
        .collect()
}

fn supported(id: &str, label: &str, kind: &str) -> ControlInput {
    ControlInput {
        id: id.into(),
        label: label.into(),
        kind: kind.into(),
        supported: true,
        unavailable: None,
        positions: None,
        initial: None,
        power_on_position: None,
        relative: None,
        width: None,
        height: None,
        stages: None,
    }
}

/// Compile the panel and driver for `located` controls on a session whose
/// definition is `definition`, reading thresholds through `calibration`.
pub fn compile(
    located: &Located,
    definition: &Value,
    calibration: Option<&dyn Calibration>,
    ticks_per_second: u64,
) -> Result<Controls, String> {
    compile_with(located, definition, calibration, ticks_per_second, false)
}

/// Compile a loader start's panel before the firmware has loaded the
/// configuration its ADC bands are checked against. Calibrated bands keep
/// their scanner checks and omit only the loaded-bound checks; the REC panel
/// replaces this one once the configuration exists.
pub fn compile_provisional(
    located: &Located,
    definition: &Value,
    ticks_per_second: u64,
) -> Result<Controls, String> {
    compile_with(located, definition, None, ticks_per_second, true)
}

fn compile_with(
    located: &Located,
    definition: &Value,
    calibration: Option<&dyn Calibration>,
    ticks_per_second: u64,
    provisional: bool,
) -> Result<Controls, String> {
    let nodes = Nodes::new(definition)?;
    let poll_ticks = (ticks_per_second / 1000).max(1);
    // Rotary steps go to the encoder, never to scanner buttons.
    // Each control's rotary encoder, resolved once.
    let encoders: Vec<Result<Option<contact_driver::Interface>, String>> = located
        .controls
        .iter()
        .map(|row| interfaces::encoder(row, &nodes, calibration))
        .collect();
    let mut controls: Vec<LocatedControl> = located.controls.clone();
    for (row, encoder) in controls.iter_mut().zip(&encoders) {
        if matches!(encoder, Ok(Some(_))) {
            row.actions
                .retain(|(action, _)| action != "decrease" && action != "increase");
        }
    }
    // A control whose rotation has no electrical key keeps its electrified
    // actions: the dial reports rotation through the firmware's debug keys,
    // and its press still has a scanner contact the panel can assert.
    for row in &mut controls {
        if row.mechanical || row.unavailable.is_some() {
            continue;
        }
        let electrified: Vec<bool> = row
            .actions
            .iter()
            .map(|(_, keys)| keys.iter().any(|key| row.input.contains_key(key)))
            .collect();
        if electrified.iter().any(|found| *found) && electrified.iter().any(|found| !*found) {
            let mut keep = electrified.iter();
            row.actions
                .retain(|_| *keep.next().expect("one flag per action"));
        }
    }
    // A power switch the body's interface owns is compiled as one GPIO and
    // serial-status circuit. Compiling its generic panel row as well would
    // offer the same control twice.
    let powers = controls
        .iter()
        .map(|row| interfaces::power(row, &nodes))
        .collect::<Vec<_>>();
    let panel_controls: Vec<LocatedControl> = controls
        .iter()
        .zip(&powers)
        .filter(|(_, power)| !matches!(power, Ok(Some(_))))
        .map(|(row, _)| row.clone())
        .collect();
    let mut plan = panel::compile(
        &panel_controls,
        calibration,
        &nodes,
        located.analog_levels,
        located.scanner_stable_offset,
    )?;
    let sources: BTreeMap<u64, &fujimod_catalog_wiring::Wire> = located
        .controls
        .iter()
        .flat_map(|row| row.input.values().flatten())
        .filter_map(|wire| wire.scanner_record.map(|record| (record.address, wire)))
        .collect();
    let admitted: BTreeSet<u64> = plan
        .actuators
        .iter()
        .flat_map(|actuator| &actuator.states)
        .flat_map(|state| &state.records)
        .map(|observed| observed.record.address)
        .collect();
    let mut channel_tags: BTreeMap<u8, BTreeSet<u32>> = BTreeMap::new();
    for address in &admitted {
        if let Some(wire) = sources.get(address) {
            for (channel, interval) in wire.kind.analog_terms() {
                let tags = channel_tags.entry(channel).or_default();
                if let Some(offsets) = configuration_offsets(interval) {
                    tags.extend(offsets);
                }
            }
        }
    }
    let checks = Checks {
        nodes: &nodes,
        calibration,
        location: located.calibration,
        provisional,
        channel_tags,
        sources,
    };
    let mut inputs = Vec::new();
    let mut actuators = Vec::new();
    for (control, actuator) in plan.controls.iter().zip(&plan.actuators) {
        let mut item = supported(&control.id, &control.label, &control.kind);
        if !actuator.momentary {
            item.initial = Some(control.initial.clone());
            item.positions = Some(choices(&control.positions));
        } else if control.kind == "shutter" {
            item.stages = Some(choices(&control.positions[1..]));
        }
        inputs.push(item);
        let checked = actuator
            .states
            .iter()
            .flat_map(|state| &state.records)
            .all(|observed| {
                matches!(
                    (observed.record.stride, observed.stable_offset),
                    (28, Some(21)) | (32, Some(25))
                )
            });
        let states = actuator
            .states
            .iter()
            .map(|state| {
                if checked {
                    checks.pose(state)
                } else {
                    Ok(Pose {
                        position: state.position.clone(),
                        ready: Vec::new(),
                        expected: Vec::new(),
                        hold_ticks: if provisional { poll_ticks } else { 0 },
                    })
                }
            })
            .collect::<Result<Vec<_>, String>>()?;
        actuators.push(contact_driver::Actuator {
            id: control.id.clone(),
            momentary: actuator.momentary,
            states,
        });
    }
    let mut accepted = BTreeSet::new();
    let mut interface_errors = BTreeMap::new();
    let mut driver_interfaces = Vec::new();
    for ((row, encoder), power) in located.controls.iter().zip(encoders).zip(powers) {
        let binding = encoder.and_then(|binding| match binding {
            Some(binding) => Ok(Some(binding)),
            None => interfaces::touch(row, &nodes, calibration),
        });
        let (binding, power) = match (binding, power) {
            (Ok(binding), Ok(power)) => (binding, power),
            (Err(error), _) | (_, Err(error)) => {
                interface_errors.insert(row.id.clone(), error);
                continue;
            }
        };
        if let Some(binding) = binding {
            accepted.insert(row.id.clone());
            let existing = inputs
                .iter()
                .filter(|input: &&ControlInput| input.id == row.id)
                .count();
            if existing > 1 {
                return Err("Duplicate physical control identity".into());
            }
            let index = match inputs.iter().position(|input| input.id == row.id) {
                Some(index) => index,
                None => {
                    let kind = match &binding {
                        contact_driver::Interface::Rotary { .. } => "rotary",
                        contact_driver::Interface::Touch { .. } => "touch",
                    };
                    inputs.push(supported(&row.id, &row.name, kind));
                    inputs.len() - 1
                }
            };
            match &binding {
                contact_driver::Interface::Rotary { .. } => inputs[index].relative = Some(true),
                contact_driver::Interface::Touch { width, height, .. } => {
                    inputs[index].width = Some(*width);
                    inputs[index].height = Some(*height);
                }
            }
            driver_interfaces.push(binding);
        }
        if let Some(power) = power {
            accepted.insert(row.id.clone());
            let mut item = supported(&power.control.id, &power.control.label, &power.control.kind);
            item.initial = Some(power.control.initial.clone());
            item.positions = Some(choices(&power.control.positions));
            inputs.push(item);
            plan.controls.push(power.control);
            plan.circuits.push(power.circuit);
            actuators.push(power.actuator);
        }
    }
    for unavailable in &mut plan.unavailable {
        if let Some(error) = interface_errors.get(&unavailable.id) {
            unavailable.reason = error.clone();
        }
    }
    let mut problems = Vec::new();
    for problem in plan.problems {
        if accepted.contains(&problem.control) {
            continue;
        }
        let reason = interface_errors
            .get(&problem.control)
            .cloned()
            .unwrap_or(problem.reason);
        problems.push(Problem {
            control: problem.control,
            reason,
        });
    }
    for unavailable in &plan.unavailable {
        if !accepted.contains(&unavailable.id) {
            inputs.push(ControlInput {
                supported: false,
                unavailable: Some(unavailable.reason.clone()),
                ..supported(&unavailable.id, &unavailable.label, &unavailable.kind)
            });
        }
    }
    Ok(Controls {
        wiring: switch_panel::Spec {
            controls: plan.controls,
            circuits: plan.circuits,
        },
        confirmation: contact_driver::Spec {
            poll_ticks,
            max_phase_ticks: ticks_per_second * 3,
            catalog: inputs,
            actuators,
            interfaces: driver_interfaces,
        },
        problems,
    })
}

/// Samples that present one ADC key pressed and every input on its channel
/// released, for boards that drive a key's channel directly rather than
/// through a compiled panel. Levels are chosen as the panel chooses them:
/// the middle of the longest run the key's band allows, and the top of the
/// converter range at rest unless a band claims it.
pub fn adc_levels(
    key: &fujimod_catalog_wiring::AnalogKey,
    calibration: Option<&dyn Calibration>,
) -> Result<(u16, u16), String> {
    adc_levels_from(key, calibration, None)
}

/// [`adc_levels`] for a channel that reads `current` now. On a shifted
/// ladder, the shift whose band or rest holds `current` is kept, so a press
/// and its release leave the shifting control (the X-T20's AUTO lever)
/// where it is; without one, the first shift is used.
pub fn adc_levels_from(
    key: &fujimod_catalog_wiring::AnalogKey,
    calibration: Option<&dyn Calibration>,
    current: Option<u16>,
) -> Result<(u16, u16), String> {
    let levels = key.analog_levels;
    let mask = |interval: &AdcInterval| {
        panel::interval_mask(interval, calibration, levels).map_err(|panel::Unresolved(why)| why)
    };
    let sample =
        |level: u64| u16::try_from(level).map_err(|_| "ADC level exceeds 16 bits".to_owned());
    let limit = u64::from(levels);
    if !key.shifted.is_empty() {
        let shifts = key
            .shifted
            .iter()
            .map(|shift| Ok((mask(&shift.band)?, mask(&shift.rest)?)))
            .collect::<Result<Vec<_>, String>>()?;
        let (band, rest) = current
            .and_then(|current| {
                shifts.iter().find(|(band, rest)| {
                    band.contains(u64::from(current)) || rest.contains(u64::from(current))
                })
            })
            .unwrap_or(&shifts[0]);
        let pressed = band
            .level(limit, limit)
            .ok_or("the key's ADC band is empty")?;
        let released = rest
            .level(current.map_or(limit, u64::from), limit)
            .ok_or("the ladder's rest band is empty")?;
        return Ok((sample(pressed)?, sample(released)?));
    }
    let mut others = mask::Mask::default();
    for interval in &key.others {
        others = others.union(&mask(interval)?);
    }
    let band = mask(&key.band)?;
    let pressed = band
        .difference(&others)
        .level(limit, limit)
        .ok_or("the key's ADC band lies inside another input's band")?;
    let released = mask::Mask::full(levels)
        .difference(&band.union(&others))
        .level(limit - 1, limit)
        .ok_or("every ADC level reads as an input")?;
    Ok((sample(pressed)?, sample(released)?))
}

/// Build the selected body's control wiring and input confirmation for a
/// running session, reading thresholds from the firmware's loaded
/// configuration, and install them.
/// Does nothing when the session's controls are already connected.
pub fn connect(
    session: &mut Session,
    selection: &ResolvedSelection,
    ticks_per_second: u64,
) -> Result<Vec<Problem>, String> {
    connect_with(session, selection, ticks_per_second, true)
}

/// Install the catalog panel a loader start exposes before its firmware has
/// loaded the configuration calibrated bands are checked against.
pub fn connect_provisional(
    session: &mut Session,
    selection: &ResolvedSelection,
    ticks_per_second: u64,
) -> Result<Vec<Problem>, String> {
    connect_with(session, selection, ticks_per_second, false)
}

fn connect_with(
    session: &mut Session,
    selection: &ResolvedSelection,
    ticks_per_second: u64,
    live: bool,
) -> Result<Vec<Problem>, String> {
    if session.controls.is_some() {
        return Ok(Vec::new());
    }
    let located = fujimod_catalog_wiring::locate(selection)?;
    let controls = if live {
        let calibration = located
            .calibration
            .map(|location| LiveCalibration::new(session, location))
            .transpose()?;
        compile(
            &located,
            &session.definition,
            calibration
                .as_ref()
                .map(|calibration| calibration as &dyn Calibration),
            ticks_per_second,
        )?
    } else {
        compile_provisional(&located, &session.definition, ticks_per_second)?
    };
    if controls.problems.iter().any(|p| {
        p.reason.contains("zero-filled") || p.reason.contains("outside the converter range")
    }) {
        return Err("ADC calibration bands are not loaded yet".into());
    }
    if controls.wiring.controls.is_empty() && controls.confirmation.interfaces.is_empty() {
        return Err("no physical controls are ready yet".into());
    }
    session.configure_controls(controls.wiring)?;
    if let Err(error) = session.configure_contact_driver(controls.confirmation) {
        // Never leave wiring without its confirmation: a later connect would
        // see controls and return early, and no press could be confirmed.
        session.controls = None;
        return Err(error);
    }
    Ok(controls.problems)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use fujimod_catalog_controls::AdcInterval;
    use fujimod_catalog_wiring::{Located, LocatedControl, ScannerRecord, Wire, WireKind};
    use fujimod_emulator_devices::parts::switch_panel::Signal;
    use serde_json::json;

    fn record(index: u64) -> ScannerRecord {
        ScannerRecord {
            address: 0x1000 + 28 * index,
            stride: 28,
            physical: index as u32,
            kind: 1,
            source: 8,
            lower: 0,
            upper: 0,
        }
    }

    fn button(id: &str, key: &str, kind: WireKind, index: u64) -> LocatedControl {
        LocatedControl {
            id: id.into(),
            name: id.to_uppercase(),
            kind: "button".into(),
            mechanical: false,
            unavailable: None,
            keys: vec![key.into()],
            input: BTreeMap::from([(
                key.into(),
                vec![Wire {
                    kind,
                    scanner_record: Some(record(index)),
                }],
            )]),
            actions: vec![("press".into(), vec![key.into()])],
            positions: Vec::new(),
            interface: None,
        }
    }

    fn band(lower: u16, upper: u16) -> WireKind {
        WireKind::Adc {
            channel: 2,
            intervals: vec![AdcInterval::Literal {
                lower,
                upper,
                when: None,
                unless: Vec::new(),
            }],
            expected_result: Some(1),
        }
    }

    #[test]
    fn buttons_sharing_a_ladder_compose_into_one_circuit() {
        let located = Located {
            controls: vec![
                button("up", "UP", band(100, 199), 0),
                button("down", "DOWN", band(300, 399), 1),
                button(
                    "shoot",
                    "S",
                    WireKind::Gpio {
                        port: 1,
                        pin: 3,
                        active_level: 0,
                    },
                    2,
                ),
            ],
            scanner_stable_offset: Some(21),
            calibration: None,
            analog_levels: 1024,
        };
        let definition = json!({
            "devices": {"nodes": [
                {"name": "gpio", "model": {"kind": "gpio", "options": {"input_levels": [0, 0xffff]}}},
                {"name": "adc", "model": {"kind": "adc", "options": {"samples": [0, 0, 1023, 0]}}},
            ]},
            "execution": {"mappings": [], "ram": [{"base": 0, "size": 0x10000}]},
        });
        let controls = super::compile(&located, &definition, None, 12_000_000).unwrap();
        assert!(controls.problems.is_empty());
        let ladder = controls
            .wiring
            .circuits
            .iter()
            .find(|c| c.controls == ["down", "up"])
            .unwrap();
        let level = |pose: [&str; 2]| {
            let case = ladder
                .cases
                .iter()
                .find(|case| case.positions == pose)
                .unwrap();
            match case.signals.as_slice() {
                [
                    Signal::Analog {
                        channel: 2, value, ..
                    },
                ] => *value,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(level(["released", "released"]), 1023);
        assert_eq!(level(["released", "pressed"]), 149);
        assert_eq!(level(["pressed", "released"]), 349);
        assert!(
            !ladder
                .cases
                .iter()
                .any(|case| case.positions == ["pressed", "pressed"])
        );
        let shoot = controls
            .wiring
            .circuits
            .iter()
            .find(|c| c.controls == ["shoot"])
            .unwrap();
        assert_eq!(shoot.cases.len(), 2);
        assert!(
            controls
                .wiring
                .controls
                .iter()
                .all(|control| control.initial == "released")
        );
        let up = controls
            .confirmation
            .actuators
            .iter()
            .find(|a| a.id == "up")
            .unwrap();
        let pressed = &up.states[1];
        assert_eq!(pressed.expected.len(), 1);
        assert_eq!(
            (
                pressed.expected[0].address,
                pressed.expected[0].bytes.as_slice()
            ),
            (0x1000 + 21, &[1u8][..])
        );
        assert_eq!(pressed.ready.len(), 3);
    }

    #[test]
    fn a_body_power_interface_is_the_only_power_switch_control() {
        use fujimod_catalog_wiring::{Interface, LocatedPosition};

        let wire = |active_level| Wire {
            kind: WireKind::Gpio {
                port: 1,
                pin: 3,
                active_level,
            },
            scanner_record: Some(record(0)),
        };
        let switch = LocatedControl {
            id: "power_switch".into(),
            name: "ON/OFF switch".into(),
            kind: "switch".into(),
            mechanical: false,
            unavailable: None,
            keys: vec!["ON".into(), "OFF".into()],
            input: BTreeMap::from([
                ("ON".into(), vec![wire(1)]),
                ("OFF".into(), vec![wire(0)]),
            ]),
            actions: Vec::new(),
            positions: vec![
                LocatedPosition {
                    position: "ON".into(),
                    keys: vec!["ON".into()],
                    active: None,
                },
                LocatedPosition {
                    position: "OFF".into(),
                    keys: vec!["OFF".into()],
                    active: None,
                },
            ],
            interface: Some(Interface::PowerSwitch {
                gpio_base: 0x1000,
                port: 1,
                pin: 3,
                on_level: 1,
                saved_inputs: 0,
                endpoint: 0,
                register: 0x10,
                mask: 1,
                on_value: 1,
                off_value: 0,
                controller_id: None,
            }),
        };
        let located = Located {
            controls: vec![switch],
            scanner_stable_offset: None,
            calibration: None,
            analog_levels: 1024,
        };
        let definition = json!({
            "devices": {"nodes": [
                {
                    "name": "gpio",
                    "windows": [{"base": 0x1000}],
                    "model": {"kind": "gpio", "options": {"input_levels": [0, 1 << 3]}}
                },
                {
                    "name": "adc",
                    "model": {"kind": "adc", "options": {"samples": [0, 0]}}
                },
                {
                    "name": "serial",
                    "model": {
                        "kind": "spi-controller",
                        "routes": [{
                            "options": {"base": 0},
                            "endpoint": {
                                "kind": "registers",
                                "options": {
                                    "readable": true,
                                    "status_registers": [0x10],
                                    "registers": [[0x10, 1]]
                                }
                            }
                        }]
                    }
                },
            ]},
            "execution": {"mappings": [], "ram": [{"base": 0, "size": 0x10000}]},
        });
        let controls = super::compile(&located, &definition, None, 12_000_000).unwrap();
        assert!(controls.problems.is_empty(), "{:?}", controls.problems);
        assert_eq!(
            controls
                .wiring
                .controls
                .iter()
                .filter(|control| control.id == "power_switch")
                .count(),
            1
        );
        assert_eq!(
            controls
                .confirmation
                .catalog
                .iter()
                .filter(|input| input.id == "power_switch")
                .count(),
            1
        );
    }

    fn literal(lower: u16, upper: u16) -> AdcInterval {
        AdcInterval::Literal {
            lower,
            upper,
            when: None,
            unless: Vec::new(),
        }
    }

    #[test]
    fn adc_keys_press_inside_their_band_and_rest_at_the_top_of_the_range() {
        let mut key = fujimod_catalog_wiring::AnalogKey {
            channel: 2,
            band: literal(100, 199),
            others: vec![literal(300, 399)],
            calibration: None,
            analog_levels: 1024,
            shifted: Vec::new(),
        };
        assert_eq!(super::adc_levels(&key, None), Ok((149, 1023)));
        // A band that claims the top pushes the rest level into the longest free run.
        key.others.push(literal(900, 1023));
        assert_eq!(super::adc_levels(&key, None), Ok((149, 649)));
        // Only the part of the band no other input claims counts as pressed.
        key.others.push(literal(100, 159));
        assert_eq!(super::adc_levels(&key, None), Ok((179, 649)));
        key.others = vec![literal(0, 1023)];
        assert!(super::adc_levels(&key, None).is_err());
    }

    #[test]
    fn a_shifted_ladder_keeps_the_shift_the_channel_reads() {
        let literal = |lower, upper| AdcInterval::Literal {
            lower,
            upper,
            when: None,
            unless: Vec::new(),
        };
        let shift = |band, rest| fujimod_catalog_wiring::ShiftedBand { band, rest };
        let key = fujimod_catalog_wiring::AnalogKey {
            channel: 4,
            band: literal(100, 120),
            // The shifting control's own wide bands enclose the key's bands.
            others: vec![literal(0, 120), literal(500, 620)],
            calibration: None,
            analog_levels: 1024,
            shifted: vec![
                shift(literal(100, 120), literal(0, 50)),
                shift(literal(600, 620), literal(500, 550)),
            ],
        };
        let within = |level: u16, low: u16, high: u16| (low..=high).contains(&level);
        // No current sample: the first shift.
        let (down, up) = super::adc_levels_from(&key, None, None).unwrap();
        assert!(within(down, 100, 120) && within(up, 0, 50), "{down} {up}");
        // Resting in the second shift: press and release stay in it.
        assert_eq!(
            super::adc_levels_from(&key, None, Some(520))
                .map(|(down, up)| (within(down, 600, 620), up)),
            Ok((true, 520))
        );
        // Pressed in the second shift: the release returns to its rest.
        let (down, up) = super::adc_levels_from(&key, None, Some(610)).unwrap();
        assert!(
            within(down, 600, 620) && within(up, 500, 550),
            "{down} {up}"
        );
    }

    #[test]
    fn configuration_bands_read_their_bounds_from_the_loaded_configuration() {
        let configuration = |lower, upper| AdcInterval::ConfigurationU16 {
            lower,
            upper,
            when: None,
            unless: Vec::new(),
        };
        // Bounds of three ladder bands, stored as in a configuration block.
        let mut image = vec![0u8; 0x40];
        for (offset, value) in [
            (0x10, 0),
            (0x12, 121),
            (0x14, 122),
            (0x16, 368),
            (0x18, 369),
            (0x1a, 689),
        ] {
            image[offset..offset + 2].copy_from_slice(&u16::to_le_bytes(value));
        }
        let key = fujimod_catalog_wiring::AnalogKey {
            channel: 3,
            band: configuration(0x14, 0x16),
            others: vec![configuration(0x10, 0x12), configuration(0x18, 0x1a)],
            calibration: None,
            analog_levels: 4096,
            shifted: Vec::new(),
        };
        let calibration: &dyn super::Calibration = &image;
        assert_eq!(super::adc_levels(&key, Some(calibration)), Ok((245, 4095)));
        assert!(super::adc_levels(&key, None).is_err());
        let outside = fujimod_catalog_wiring::AnalogKey {
            band: configuration(0x3e, 0x40),
            ..key
        };
        assert!(super::adc_levels(&outside, Some(calibration)).is_err());
    }
}
