//! Stopped-board capabilities for host sessions. No CPU/device callback access.
use super::Board;
use fujimod_emulator_devices::Device;

impl Board {
    /// Complete physical RAM bytes without serializing device state.
    pub fn memory_state(&self) -> Result<serde_json::Value, String> {
        let state = self.state.try_borrow().map_err(|_| "board is executing")?;
        Ok(state.memory.memory_state())
    }

    pub fn display_frame_count(&self, output: usize) -> Result<u64, String> {
        let state = self.state.try_borrow().map_err(|_| "board is executing")?;
        let ids = state.bus.device_ids("display-timing");
        self.track_device_kind("display-timing", &state.bus);
        let [id] = ids.as_slice() else {
            return Err("display frame count requires one display timing device".into());
        };
        state.bus.device_dyn(*id)?.display_frame_count(output)
    }

    pub fn device_states(&self, kind: &str) -> Result<serde_json::Value, String> {
        let state = self.state.try_borrow().map_err(|_| "board is executing")?;
        self.track_device_kind(kind, &state.bus);
        let mut states = state.bus.device_states(kind);
        if let Some(domain) = &state.domain {
            states.extend(domain.device_states(kind)?);
        }
        Ok(serde_json::json!(states))
    }

    /// Every record devices have published, oldest first, each as its name
    /// and its fields in order.
    pub fn device_records(&self) -> Result<serde_json::Value, String> {
        let state = self.state.try_borrow().map_err(|_| "board is executing")?;
        Ok(serde_json::Value::Array(
            state
                .records
                .iter()
                .map(|record| {
                    let mut row = serde_json::Map::new();
                    row.insert("name".into(), serde_json::json!(record.name));
                    for (key, value) in record.fields.iter() {
                        row.insert(key.to_string(), plain(value));
                    }
                    serde_json::Value::Object(row)
                })
                .collect(),
        ))
    }

    /// Saved GIC state, for diagnostics.
    pub fn gic_state(&self) -> Result<serde_json::Value, String> {
        let state = self.state.try_borrow().map_err(|_| "board is executing")?;
        Ok(state
            .interrupts
            .as_ref()
            .map(|i| i.gic.save())
            .unwrap_or(serde_json::Value::Null))
    }

    /// The interrupt each core's GIC CPU interface would signal now; empty without a GIC.
    pub fn gic_eligible(&self, cores: usize) -> Result<Vec<Option<usize>>, String> {
        let state = self.state.try_borrow().map_err(|_| "board is executing")?;
        match state.interrupts.as_ref() {
            Some(i) => (0..cores).map(|core| i.gic.eligible(core)).collect(),
            None => Ok(Vec::new()),
        }
    }

    pub fn device_state_values(&self, kind: &str) -> Result<serde_json::Value, String> {
        let state = self.state.try_borrow().map_err(|_| "board is executing")?;
        self.track_device_kind(kind, &state.bus);
        Ok(serde_json::json!(state.bus.device_state_values(kind)?))
    }

    /// Guest accesses to configured but unclocked peripheral windows.
    pub fn clock_faults(&self) -> Result<Vec<serde_json::Value>, String> {
        let state = self.state.try_borrow().map_err(|_| "board is executing")?;
        let mut faults = state.bus.clock_faults();
        if let Some(domain) = &state.domain {
            faults.extend(domain.clock_faults()?);
        }
        Ok(faults)
    }

    /// The current execution failure without observing devices.
    pub fn failure(&self) -> Result<Option<String>, String> {
        let state = self.state.try_borrow().map_err(|_| "board is executing")?;
        Ok(state.error.clone())
    }

    pub fn device_buffer(&self, kind: &str, name: &str) -> Result<Vec<u8>, String> {
        let state = self.state.try_borrow().map_err(|_| "board is executing")?;
        self.track_device_kind(kind, &state.bus);
        state.bus.device_buffer(kind, name)
    }

    fn execution_observation(
        &self,
        track_interrupt_controllers: bool,
    ) -> Result<serde_json::Value, String> {
        let s = self.state.try_borrow().map_err(|_| "board is executing")?;
        if track_interrupt_controllers {
            self.track_device_kind("exr2-interrupt-controller", &s.bus);
        }
        let interventions = super::test_interventions(&s);
        Ok(serde_json::json!({
            "execution_mode":s.bus.mode().name(), "execution_policy":s.execution_policy.name(),
            "counts_as_boot":super::counts_as_boot(&s, &interventions), "test_interventions":interventions,
            "timeline":s.timeline.save(), "instructions":s.instructions, "epoch_instructions":s.epoch_instructions, "power_off":s.power_off,
            "released":s.released, "waiting":s.waiting, "waiting_event":s.waiting_event,
            "events":s.events, "next_core":self.next_core.get(), "slice_left":self.slice_left.get(),
            "quantum":self.quantum.get(), "failure":s.error,
            "interrupt_controllers":s.bus.device_states("exr2-interrupt-controller")
        }))
    }

    /// CPU/IRQ/scheduler observation without serializing device DMA payloads.
    pub fn observation(&self) -> Result<serde_json::Value, String> {
        self.execution_observation(true)
    }

    /// Inspect the same paused execution state without adding device dependencies.
    pub fn inspection_observation(&self) -> Result<serde_json::Value, String> {
        self.execution_observation(false)
    }

    /// Execution and bus diagnostics for periodic status reporting.
    /// Keep the same device observation dependencies as a full board report.
    pub fn status_observation(&self) -> Result<serde_json::Value, String> {
        let mut observation = self.execution_observation(false)?;
        let state = self.state.try_borrow().map_err(|_| "board is executing")?;
        self.track_all_devices(&state.bus);
        observation["bus"] = state.bus.observation();
        observation["discovery_callee_stubs"] = self.discovery_callee_stubs();
        Ok(observation)
    }

    pub fn inspect_device<T: Device, R>(
        &self,
        id: usize,
        observe: impl FnOnce(&T) -> Result<R, String>,
    ) -> Result<R, String> {
        let slot = self.device_slot(id)?;
        let state = self.state.try_borrow().map_err(|_| "board is executing")?;
        self.track_device_read(id);
        match slot.domain {
            None => observe(state.bus.device::<T>(slot.device)?),
            Some(_) => state
                .domain
                .as_ref()
                .ok_or("device belongs to an absent domain")?
                .with_device::<T, Result<R, String>>(slot.device, observe)?,
        }
    }

    /// A device capability while processors are stopped.
    pub fn inspect_capability<C: fujimod_emulator_devices::capability::Capability + ?Sized, R>(
        &self,
        id: usize,
        observe: impl FnOnce(&C) -> Result<R, String>,
    ) -> Result<R, String> {
        let slot = self.device_slot(id)?;
        let state = self.state.try_borrow().map_err(|_| "board is executing")?;
        self.track_device_read(id);
        match slot.domain {
            None => {
                let device = state.bus.device_dyn(slot.device)?;
                let message = missing_capability::<C>(device);
                observe(C::of(device).ok_or(message)?)
            }
            Some(_) => state
                .domain
                .as_ref()
                .ok_or("device belongs to an absent domain")?
                .with_device_dyn(slot.device, |device| {
                    let message = missing_capability::<C>(device);
                    observe(C::of(device).ok_or(message)?)
                })?,
        }
    }

    pub fn edit_capability<C: fujimod_emulator_devices::capability::Capability + ?Sized, R>(
        &mut self,
        id: usize,
        edit: impl FnOnce(&mut C) -> Result<R, String>,
    ) -> Result<R, String> {
        let slot = self.device_slot(id)?;
        let result = {
            let mut state = self
                .state
                .try_borrow_mut()
                .map_err(|_| "board is executing")?;
            match slot.domain {
                None => {
                    let device = state.bus.device_dyn_mut(slot.device)?;
                    let message = missing_capability::<C>(device);
                    edit(C::of_mut(device).ok_or(message)?)
                }
                Some(_) => state.with_domain_host(&self.cpus, |_host, domain| {
                    domain.with_device_dyn_mut(slot.device, |device| {
                        let message = missing_capability::<C>(device);
                        edit(C::of_mut(device).ok_or(message)?)
                    })
                })?,
            }
        };
        self.inputs_changed(id)?;
        result
    }

    /// An external input through a device capability; see `device_input`.
    pub fn capability_input<C: fujimod_emulator_devices::capability::Capability + ?Sized, R>(
        &mut self,
        id: usize,
        input: impl FnOnce(&mut C, &mut fujimod_emulator_devices::Cx<'_>) -> Result<R, String>,
    ) -> Result<R, String> {
        let slot = self.device_slot(id)?;
        let result = {
            let mut state = self
                .state
                .try_borrow_mut()
                .map_err(|_| "board is executing")?;
            match slot.domain {
                None => state.with_host(&self.cpus, |bus, host| {
                    Ok(apply_capability_input::<C, R>(
                        id,
                        bus.device_dyn_mut(slot.device)?,
                        host,
                        input,
                    ))
                }),
                Some(_) => state.with_domain_host(&self.cpus, |host, domain| {
                    domain.with_side_capability(slot.device, host, |device, host| {
                        Ok(apply_capability_input::<C, R>(id, device, host, input))
                    })
                }),
            }
        }
        .and_then(|result| result);
        let refresh = self.inputs_changed(id);
        result.and_then(|value| refresh.map(|()| value))
    }

    /// A device's diagnostic state while processors are stopped.
    pub fn device_save(&self, id: usize) -> Result<serde_json::Value, String> {
        let slot = self.device_slot(id)?;
        let state = self.state.try_borrow().map_err(|_| "board is executing")?;
        self.track_device_read(id);
        match slot.domain {
            None => Ok(state.bus.device_dyn(slot.device)?.save()),
            Some(_) => state
                .domain
                .as_ref()
                .ok_or("device belongs to an absent domain")?
                .with_device_dyn(slot.device, |device| device.save()),
        }
    }

    pub fn edit_device<T: Device, R>(
        &mut self,
        id: usize,
        edit: impl FnOnce(&mut T) -> Result<R, String>,
    ) -> Result<R, String> {
        let slot = self.device_slot(id)?;
        let result = {
            let mut state = self
                .state
                .try_borrow_mut()
                .map_err(|_| "board is executing")?;
            match slot.domain {
                None => edit(state.bus.device_mut::<T>(slot.device)?),
                Some(_) => state.with_domain_host(&self.cpus, |_host, domain| {
                    domain.with_device_mut::<T, R>(slot.device, edit)
                }),
            }
        };
        // Even a refused edit may have changed an input. Re-read only this
        // device and its declared dependents before execution resumes.
        self.inputs_changed(id)?;
        result
    }
    /// Apply an explicit external device input while processors are stopped.
    /// Its context carries guest time, physical DMA and IRQ wires, never CPUs.
    pub fn device_input<T: Device, R>(
        &mut self,
        id: usize,
        input: impl FnOnce(&mut T, &mut fujimod_emulator_devices::Cx<'_>) -> Result<R, String>,
    ) -> Result<R, String> {
        let slot = self.device_slot(id)?;
        let result = {
            let mut state = self
                .state
                .try_borrow_mut()
                .map_err(|_| "board is executing")?;
            match slot.domain {
                None => state.with_host(&self.cpus, |bus, host| {
                    Ok(apply_device_input::<T, R>(
                        id,
                        bus.device_mut::<T>(slot.device)?,
                        host,
                        input,
                    ))
                }),
                Some(_) => state.with_domain_host(&self.cpus, |host, domain| {
                    domain.with_side_device_inputs::<T, _>(slot.device, host, |device, host| {
                        Ok(apply_device_input::<T, R>(id, device, host, input))
                    })
                }),
            }
        }
        .and_then(|result| result);
        let refresh = self.inputs_changed(id);
        result.and_then(|value| refresh.map(|()| value))
    }
}

/// Run one external capability input against a device and the host that
/// carries its guest time, DMA and IRQ wires.
fn apply_capability_input<C: fujimod_emulator_devices::capability::Capability + ?Sized, R>(
    id: usize,
    device: &mut dyn Device,
    host: &mut dyn fujimod_emulator_devices::Host,
    input: impl FnOnce(&mut C, &mut fujimod_emulator_devices::Cx<'_>) -> Result<R, String>,
) -> Result<R, String> {
    let message = missing_capability::<C>(device);
    let capability = C::of_mut(device).ok_or(message)?;
    let mut cx = fujimod_emulator_devices::Cx::new(host, usize::MAX, 0, id);
    let result = input(capability, &mut cx);
    if !cx.take_posted_writes().is_empty() {
        cx.fail("an external device input cannot issue bus-master MMIO writes");
    }
    match cx.take_refusal() {
        Some(error) => Err(error),
        None => result,
    }
}

/// Run one external device input against a device and its host.
fn apply_device_input<T: Device, R>(
    id: usize,
    device: &mut T,
    host: &mut dyn fujimod_emulator_devices::Host,
    input: impl FnOnce(&mut T, &mut fujimod_emulator_devices::Cx<'_>) -> Result<R, String>,
) -> Result<R, String> {
    let mut cx = fujimod_emulator_devices::Cx::new(host, usize::MAX, 0, id);
    let result = input(device, &mut cx);
    if !cx.take_posted_writes().is_empty() {
        cx.fail("an external device input cannot issue bus-master MMIO writes");
    }
    match cx.take_refusal() {
        Some(error) => Err(error),
        None => result,
    }
}

fn missing_capability<C: ?Sized>(device: &dyn Device) -> String {
    format!(
        "{} has no {} capability",
        device.name(),
        std::any::type_name::<C>()
    )
}

/// A record value as plain JSON: integers, strings, lists and objects.
fn plain(value: &fujimod_emulator_devices::Value) -> serde_json::Value {
    use fujimod_emulator_devices::Value;
    use serde_json::json;
    match value {
        Value::None => serde_json::Value::Null,
        Value::Int(v) => i64::try_from(*v)
            .map(|v| json!(v))
            .or_else(|_| u64::try_from(*v).map(|v| json!(v)))
            .unwrap_or_else(|_| json!(v.to_string())),
        Value::Float(v) => json!(v),
        Value::Bool(v) => json!(v),
        Value::Str(v) => json!(v),
        Value::Static(v) => json!(v),
        Value::Hex(v) => json!(format!("{v:#x}")),
        Value::List(v) | Value::Tuple(v) => v.iter().map(plain).collect(),
        Value::Bytes(v) => json!(v),
        Value::Dict(v) => serde_json::Value::Object(
            v.iter()
                .map(|(k, v)| match k {
                    Value::Str(k) => (k.clone(), plain(v)),
                    Value::Static(k) => (k.to_string(), plain(v)),
                    k => (plain(k).to_string(), plain(v)),
                })
                .collect(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Board, bus, domain, memory};
    use fujimod_emulator_cpu::timeline::Ratio;
    use fujimod_emulator_cpu::{Cpu, Model};
    use fujimod_emulator_cpu_unicorn::Library;
    use fujimod_emulator_devices::Device;

    struct DomainProbe;
    impl Device for DomainProbe {
        fn name(&self) -> &'static str {
            "domain-probe"
        }
        fn read(&mut self, _: &mut fujimod_emulator_devices::Cx<'_>, _: u64, _: u8) -> u64 {
            0
        }
        fn write(&mut self, _: &mut fujimod_emulator_devices::Cx<'_>, _: u64, _: u8, _: u64) {}
        fn diagnostic_state(&self) -> serde_json::Value {
            serde_json::json!({"ok": true})
        }
    }

    #[test]
    fn device_states_includes_device_domain() {
        let library = Library::linked().unwrap();
        let make_cpu = || -> Box<dyn Cpu> {
            let raw = library.open(Model::CortexR5F, 4 << 20).unwrap();
            Box::new(
                fujimod_emulator_cpu_unicorn::rprofile::core::Core::new(
                    raw,
                    fujimod_emulator_cpu_unicorn::rprofile::core::Options::default(),
                    fujimod_emulator_cpu_unicorn::rprofile::core::Wiring {
                        memory: Default::default(),
                    },
                )
                .unwrap(),
            )
        };
        let mut local = bus::Bus::new(bus::Mode::Strict);
        let device = local
            .register(0x8000_0000, 0x1000, Box::new(DomainProbe))
            .unwrap();
        let (shared, seed, slots) = domain::seed(
            "m4",
            bus::GraphBuses {
                shared: bus::Bus::new(bus::Mode::Strict),
                domains: [("m4".into(), local)].into(),
                slots: vec![bus::DeviceSlot {
                    domain: Some("m4".into()),
                    device,
                }],
                links: Vec::new(),
            },
        )
        .unwrap();
        let mut board = Board::new(
            vec![make_cpu()],
            shared,
            Ratio::new(1, 1).unwrap(),
            None,
            vec![true],
            memory::Memory::default(),
        )
        .unwrap();
        board.attach_domain(seed.unwrap(), slots, 0).unwrap();
        assert_eq!(
            board.device_states("domain-probe").unwrap(),
            serde_json::json!([{"ok": true}])
        );
    }
}
