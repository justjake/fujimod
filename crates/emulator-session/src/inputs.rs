//! Host electrical transitions through the checked device graph.
use super::Session;
use super::contact_driver::{ControlChoice, ControlInput, QueueState};
use fujimod_emulator_devices::parts::pins::Pin;
use fujimod_emulator_devices::parts::switch_panel::{Signal, Spec, SwitchPanel};
use std::collections::BTreeMap;

/// A body's physical controls: switch-panel wiring and the confirmation that
/// paces inputs through it.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Panel {
    pub wiring: Spec,
    pub confirmation: super::contact_driver::Spec,
}
use fujimod_emulator_devices::capability::{
    AnalogInputs, GpioInputs, GravityInput, LensApertureRing, LensMount, ProximityInput,
    SerialStatus, TouchPanel,
};

/// Host-visible controls and their current positions.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[derive(tsify::Tsify)]
#[tsify(hashmap_as_object, missing_as_null)]
pub struct ControlState {
    pub inputs: Vec<ControlInput>,
    #[tsify(type = "Record<string, string>")]
    pub positions: BTreeMap<String, String>,
    pub input_queue: Option<QueueState>,
}

impl Session {
    /// The one node whose device is a lens mount.
    fn lens_mount_node(&self) -> Result<usize, String> {
        let mut mounts = self.nodes.values().copied().filter(|&node| {
            self.board
                .inspect_capability::<dyn LensMount, _>(node, |_| Ok(()))
                .is_ok()
        });
        let node = mounts.next().ok_or("this body has no lens mount")?;
        if mounts.next().is_some() {
            return Err("this body has more than one lens mount".into());
        }
        Ok(node)
    }
    /// Take the lens off the body's mount, as a photographer does with the body on.
    pub fn detach_lens(&mut self) -> Result<(), String> {
        let node = self.lens_mount_node()?;
        self.board
            .edit_capability::<dyn LensMount, _>(node, |mount| mount.detach_lens())
    }
    /// Fit the lens a catalog lens part document describes on the empty mount.
    pub fn attach_lens(&mut self, part: &serde_json::Value) -> Result<(), String> {
        let node = self.lens_mount_node()?;
        self.board
            .edit_capability::<dyn LensMount, _>(node, |mount| mount.attach_lens(part))
    }
    pub fn adc_samples(&self, node: &str) -> Result<Vec<u16>, String> {
        self.board
            .inspect_capability::<dyn AnalogInputs, _>(self.node(node)?, |adc| {
                Ok(adc.samples().to_vec())
            })
    }
    pub fn set_adc_samples(&mut self, node: &str, samples: &[u16]) -> Result<(), String> {
        if samples.len() != self.adc_samples(node)?.len() {
            return Err("ADC input channel count differs".into());
        }
        self.board
            .edit_capability::<dyn AnalogInputs, _>(self.node(node)?, |adc| {
                for (channel, &value) in samples.iter().enumerate() {
                    adc.set_sample(channel, value)?;
                }
                Ok(())
            })
    }
    pub fn gravity_g(&self, node: &str) -> Result<[f64; 3], String> {
        self.board
            .inspect_capability::<dyn GravityInput, _>(self.node(node)?, |sensor| {
                Ok(sensor.gravity_g())
            })
    }
    pub fn set_gravity_g(&mut self, node: &str, gravity: [f64; 3]) -> Result<(), String> {
        self.board
            .edit_capability::<dyn GravityInput, _>(self.node(node)?, |sensor| {
                sensor.set_gravity_g(gravity)
            })
    }
    /// Install a compiled panel: its wiring and its input confirmation together.
    pub fn install_panel(&mut self, panel: Panel) -> Result<(), String> {
        self.configure_controls(panel.wiring)?;
        if let Err(error) = self.configure_contact_driver(panel.confirmation) {
            self.controls = None;
            return Err(error);
        }
        Ok(())
    }
    pub fn configure_controls(&mut self, spec: Spec) -> Result<(), String> {
        if self.controls.is_some() {
            return Err("physical controls are already connected".into());
        }
        let panel = SwitchPanel::with_positions(spec, &self.initial_positions)?;
        // Check every compiled position's endpoints, including choices that
        // are not initially selected. No unavailable target can masquerade as
        // a usable control merely because its initial value was harmless.
        for circuit in &panel.spec().circuits {
            for case in &circuit.cases {
                self.admit_signals(&case.signals)?;
            }
        }
        self.apply_signals(&panel.signals()?)?;
        self.controls = Some(panel);
        Ok(())
    }
    /// Positions the host set for named controls, kept across a panel rebuild.
    ///
    /// A loader start exposes a provisional panel before the firmware has
    /// loaded its calibration; REC replaces it. Positions that the current
    /// panel cannot use stay recorded for the panel the firmware loads.
    pub fn set_initial_control_positions(
        &mut self,
        positions: BTreeMap<String, String>,
    ) -> Result<(), String> {
        if let Some(panel) = &self.controls {
            for (id, position) in &positions {
                let Some(control) = panel
                    .spec()
                    .controls
                    .iter()
                    .find(|control| &control.id == id)
                else {
                    // A provisional panel can omit a calibrated control that
                    // the panel the firmware loads declares; keep it for REC.
                    continue;
                };
                if !control
                    .positions
                    .iter()
                    .any(|declared| declared == position)
                {
                    return Err(format!("unknown position for {id}"));
                }
            }
        }
        let unavailable: std::collections::BTreeSet<String> = self
            .controls
            .as_ref()
            .map(|panel| {
                panel
                    .spec()
                    .controls
                    .iter()
                    .filter(|control| control.unavailable.is_some())
                    .map(|control| control.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        for (id, position) in &positions {
            let present = self.controls.as_ref().is_some_and(|panel| {
                panel
                    .spec()
                    .controls
                    .iter()
                    .any(|control| &control.id == id)
            });
            if present && !unavailable.contains(id) {
                self.set_position(id, position)?;
            }
        }
        self.initial_positions.extend(positions);
        Ok(())
    }
    fn admit_signals(&self, signals: &[Signal]) -> Result<(), String> {
        let mut pins: BTreeMap<&str, Vec<(Pin, bool)>> = BTreeMap::new();
        for signal in signals {
            match signal {
                Signal::Gpio { node, pin, high } => {
                    pins.entry(node).or_default().push((*pin, *high))
                }
                Signal::Analog { node, channel, .. } => {
                    if *channel >= self.adc_samples(node)?.len() {
                        return Err("control targets an absent analog channel".into());
                    }
                }
                Signal::Proximity {
                    node,
                    address,
                    sample,
                } => {
                    self.board
                        .inspect_capability::<dyn ProximityInput, _>(self.node(node)?, |input| {
                            input.admit_sample(*address, *sample)
                        })?;
                }
                Signal::SerialStatus {
                    node,
                    route,
                    register,
                    ..
                } => {
                    self.board
                        .inspect_capability::<dyn SerialStatus, _>(self.node(node)?, |serial| {
                            serial.status_value(*route, *register).map(|_| ())
                        })?;
                }
                Signal::LensApertureRing { node, .. } => {
                    self.board.inspect_capability::<dyn LensApertureRing, _>(
                        self.node(node)?,
                        |ring| ring.aperture_ring().map(|_| ()),
                    )?;
                }
            }
        }
        for (node, changes) in pins {
            self.board
                .inspect_capability::<dyn GpioInputs, _>(self.node(node)?, |gpio| {
                    gpio.admit_inputs(&changes)
                })?;
        }
        Ok(())
    }
    fn apply_signals(&mut self, signals: &[Signal]) -> Result<(), String> {
        self.admit_signals(signals)?;
        let mut pins: BTreeMap<&str, Vec<(Pin, bool)>> = BTreeMap::new();
        let mut analog: BTreeMap<&str, Vec<(usize, u16)>> = BTreeMap::new();
        for signal in signals {
            match signal {
                Signal::Gpio { node, pin, high } => {
                    pins.entry(node).or_default().push((*pin, *high))
                }
                Signal::Analog {
                    node,
                    channel,
                    value,
                } => analog.entry(node).or_default().push((*channel, *value)),
                Signal::Proximity {
                    node,
                    address,
                    sample,
                } => {
                    self.board.capability_input::<dyn ProximityInput, _>(
                        self.node(node)?,
                        |input, cx| input.set_sample(cx, *address, *sample),
                    )?;
                }
                Signal::SerialStatus {
                    node,
                    route,
                    register,
                    mask,
                    value,
                } => {
                    self.board
                        .edit_capability::<dyn SerialStatus, _>(self.node(node)?, |serial| {
                            serial.status_input_bits(*route, *register, *mask, *value)
                        })?;
                }
                Signal::LensApertureRing { node, value } => {
                    self.board
                        .edit_capability::<dyn LensApertureRing, _>(self.node(node)?, |ring| {
                            ring.set_aperture_ring(*value)
                        })?;
                }
            }
        }
        for (node, changes) in pins {
            self.board
                .edit_capability::<dyn GpioInputs, _>(self.node(node)?, |gpio| {
                    gpio.request_inputs(&changes)
                })?;
        }
        for (node, changes) in analog {
            self.board
                .edit_capability::<dyn AnalogInputs, _>(self.node(node)?, |adc| {
                    for &(channel, value) in &changes {
                        adc.set_sample(channel, value)?;
                    }
                    Ok(())
                })?;
        }
        Ok(())
    }
    pub fn set_position(&mut self, id: &str, position: &str) -> Result<(), String> {
        self.admit_position(id, position)?;
        if self.apply_contact_position(id, position)? {
            self.advance_power_cycle(Some(self.board.now()))?;
        }
        Ok(())
    }
    pub fn admit_position(&self, id: &str, position: &str) -> Result<(), String> {
        let wakes_power = self.powered_off() && self.is_power_switch(id);
        if !wakes_power && self.contact_driver.as_ref().is_some_and(|d| d.owns(id)) {
            return Err("wait for queued physical transitions before setting this position".into());
        }
        self.controls
            .as_ref()
            .ok_or("physical controls are not connected")?
            .transition(id, position)
            .map(|_| ())
    }
    pub(super) fn apply_contact_position(
        &mut self,
        id: &str,
        position: &str,
    ) -> Result<bool, String> {
        let next = self
            .controls
            .as_ref()
            .ok_or("physical controls are not connected")?
            .transition(id, position)?;
        if !self.board.is_powered_off() {
            self.apply_signals(&next.signals()?)?;
        }
        let wake = self.forward_power_switch(id, position)?;
        self.controls = Some(next);
        Ok(wake)
    }
    pub fn control_state(&self) -> Result<ControlState, String> {
        let panel = self
            .controls
            .as_ref()
            .ok_or("physical controls are not connected")?;
        let mut inputs = self
            .contact_driver
            .as_ref()
            .map(|d| d.spec.catalog.clone())
            .unwrap_or_else(|| {
                panel
                    .spec()
                    .controls
                    .iter()
                    .map(|c| ControlInput {
                        id: c.id.clone(),
                        label: c.label.clone(),
                        kind: c.kind.clone(),
                        supported: c.unavailable.is_none(),
                        unavailable: c.unavailable.clone(),
                        positions: Some(
                            c.positions
                                .iter()
                                .map(|p| ControlChoice {
                                    id: p.clone(),
                                    label: p.clone(),
                                })
                                .collect(),
                        ),
                        initial: Some(c.initial.clone()),
                        power_on_position: None,
                        relative: None,
                        width: None,
                        height: None,
                        stages: None,
                    })
                    .collect()
            });
        for input in &mut inputs {
            input.power_on_position = self
                .power_cycle
                .as_ref()
                .and_then(|cycle| cycle.switch_on_position(&input.id))
                .map(str::to_owned);
            // Narrow an aperture ring's stops to those the mounted lens actually has.
            if let Some(positions) = &mut input.positions
                && let Some(circuit) = panel
                    .spec()
                    .circuits
                    .iter()
                    .find(|c| c.controls.len() == 1 && c.controls[0] == input.id)
                && let Some(node_name) = circuit.cases.iter().find_map(|case| {
                    case.signals.iter().find_map(|signal| match signal {
                        Signal::LensApertureRing { node, .. } => Some(node.as_str()),
                        _ => None,
                    })
                })
                && let Ok(node_id) = self.node(node_name)
                && let Ok(Some(stops)) = self
                    .board
                    .inspect_capability::<dyn LensApertureRing, _>(node_id, |ring| {
                        Ok(ring.aperture_ring_stops())
                    })
            {
                let allowed: std::collections::BTreeSet<&str> = circuit
                    .cases
                    .iter()
                    .filter_map(|case| {
                        let value = case.signals.iter().find_map(|signal| match signal {
                            Signal::LensApertureRing { value, .. } => Some(*value),
                            _ => None,
                        })?;
                        (value == 0 || stops.contains(&value)).then_some(case.positions[0].as_str())
                    })
                    .collect();
                positions.retain(|choice| allowed.contains(choice.id.as_str()));
            }
        }
        Ok(ControlState {
            inputs,
            positions: panel.positions().clone(),
            input_queue: self.contact_driver.as_ref().map(|d| d.state()),
        })
    }

    /// The contact driver's installed specification, including the controls it
    /// confirms and the interfaces it turns or touches.
    pub fn contact_driver_spec(&self) -> Result<&super::contact_driver::Spec, String> {
        self.contact_driver
            .as_ref()
            .map(|driver| &driver.spec)
            .ok_or_else(|| "physical input automation is not configured".into())
    }

    /// The installed switch panel's wiring: every control position's electrical
    /// levels, as the running session presents them.
    pub fn control_wiring(&self) -> Result<&Spec, String> {
        self.controls
            .as_ref()
            .map(|panel| panel.spec())
            .ok_or_else(|| "physical controls are not connected".into())
    }
}

impl Session {
    pub fn admit_touch(
        &self,
        node: &str,
        script: &[fujimod_emulator_devices::parts::touch_input::ContactInput],
    ) -> Result<(), String> {
        self.board
            .inspect_capability::<dyn TouchPanel, _>(self.node(node)?, |bus| {
                bus.admit_touch(self.board.now(), script)
            })
    }
    pub fn touch(
        &mut self,
        node: &str,
        script: &[fujimod_emulator_devices::parts::touch_input::ContactInput],
    ) -> Result<(), String> {
        let now = self.board.now();
        self.board
            .edit_capability::<dyn TouchPanel, _>(self.node(node)?, |bus| bus.touch(now, script))
    }
    pub fn rotation(&self, id: &str, steps: i32) -> Result<(String, i32), String> {
        use super::contact_driver::Interface;
        let (node, edges_per_step) = self
            .contact_driver
            .as_ref()
            .and_then(|d| {
                d.spec.interfaces.iter().find_map(|i| match i {
                    Interface::Rotary {
                        id: found,
                        node,
                        edges_per_step,
                    } if found == id => Some((node, *edges_per_step)),
                    _ => None,
                })
            })
            .ok_or("physical rotary control is unavailable")?;
        let edges = steps
            .checked_mul(edges_per_step)
            .ok_or("rotary step overflow")?;
        self.board
            .inspect_capability::<dyn fujimod_emulator_devices::capability::RotaryInput, _>(
                self.node(node)?,
                |dial| dial.admit_edges(self.board.now(), edges),
            )?;
        Ok((node.clone(), edges))
    }
    pub fn touch_input(
        &self,
        id: &str,
        phase: &str,
        x: u16,
        y: u16,
    ) -> Result<
        (
            String,
            Vec<fujimod_emulator_devices::parts::touch_input::ContactInput>,
        ),
        String,
    > {
        use super::contact_driver::Interface;
        use fujimod_emulator_devices::parts::touch_input::{ContactInput, Phase};
        let (node, width, height, offsets) = self
            .contact_driver
            .as_ref()
            .and_then(|d| {
                d.spec.interfaces.iter().find_map(|i| match i {
                    Interface::Touch {
                        id: found,
                        node,
                        width,
                        height,
                        offsets,
                    } if found == id => Some((node, *width, *height, *offsets)),
                    _ => None,
                })
            })
            .ok_or("physical touch input is unavailable")?;
        if x >= width || y >= height {
            return Err("touch coordinates escape the declared display".into());
        }
        let now = self.board.now();
        let mut event = ContactInput {
            tick: now,
            contact: 0,
            phase: match phase {
                "press" | "tap" => Phase::Down,
                "drag" => Phase::Move,
                "release" => Phase::Up,
                _ => return Err("unknown touch phase".into()),
            },
            x: (i32::from(x) - i32::from(offsets[0])).clamp(0, 4095) as u16,
            y: (i32::from(y) - i32::from(offsets[1])).clamp(0, 4095) as u16,
        };
        let mut script = vec![event];
        if phase == "tap" {
            let period = self
                .board
                .inspect_capability::<dyn TouchPanel, _>(self.node(node)?, |bus| {
                    bus.touch_period()
                })?;
            event.tick = now.checked_add(period).ok_or("touch deadline overflow")?;
            event.phase = Phase::Up;
            script.push(event);
        }
        self.admit_touch(node, &script)?;
        Ok((node.clone(), script))
    }
}
