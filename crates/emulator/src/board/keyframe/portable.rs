//! Durable board state. Engine snapshots and physical memory are detached data;
//! hooks, shared reservations and observation wiring bind to the receiving board.
use super::*;
use fujimod_emulator_devices::checkpoint::Checkpoint as Encoded;
use serde::{Deserialize, Serialize};
#[cfg(test)]
mod tests;

const KIND: &str = "board-keyframe-v2";
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header<S, D, E> {
    runtime: S,
    decoders: D,
    entries: E,
    processors: usize,
    next_core: usize,
    slice_left: usize,
    quantum: Option<usize>,
    #[serde(default = "polling_enabled")]
    poll_loops: bool,
    host_pause: bool,
    isolated_core: Option<usize>,
    hooks: Vec<usize>,
    mmio: Vec<(usize, u64, usize, u64)>,
    controllers: Vec<Option<usize>>,
    observations: Vec<(usize, Vec<u64>)>,
}
fn polling_enabled() -> bool {
    true
}
impl Board {
    /// Whether any processor holds an exclusive reservation. An engine switch
    /// refuses while one does.
    pub fn exclusive_reservation_live(&self) -> Result<bool, String> {
        Ok(self
            .state
            .try_borrow()
            .map_err(|_| "exclusive monitors require a stopped board")?
            .exclusive
            .lock()
            .map_err(|_| "exclusive monitors poisoned")?
            .active())
    }
}

impl Keyframe {
    /// Read execution counters from a portable archive without attaching it to a board.
    pub fn portable_metadata(encoded: &Encoded) -> Result<(u64, Vec<u64>), String> {
        let header = Self::portable_header(encoded)?;
        Ok((header.runtime.timeline.now(), header.runtime.instructions))
    }

    /// Rebind a portable archive to a board of another execution engine:
    /// replace processor states, in board order, with forms that engine reads,
    /// and take the receiving board's hook wiring and exclusive monitors, which
    /// follow its engine. Everything else is carried as saved and validated on
    /// import. Adapted from justjake/fujimod#1147 (635e404bc5).
    pub fn for_engine(
        encoded: &Encoded,
        states: &[Option<std::sync::Arc<[u8]>>],
        receiver: &Board,
    ) -> Result<Encoded, String> {
        let mut header = Self::portable_header(encoded)?;
        if states.len() != header.processors {
            return Err("replacement processor state count differs".into());
        }
        header.hooks = receiver
            .hook_wiring()
            .iter()
            .map(|(core, _)| *core)
            .collect();
        let mut blobs = encoded.blobs().to_vec();
        for (blob, state) in blobs.iter_mut().zip(states) {
            if let Some(state) = state {
                *blob = state.clone();
            }
        }
        // Engines register different exclusive-monitor owners, so a reservation
        // cannot move to the receiver. Refuse rather than drop one: dropping it
        // would fail a store-exclusive the source engine lets succeed. With
        // none live, the receiver's empty monitors are equivalent.
        let source_exclusive = encoded
            .blobs()
            .get(header.processors)
            .ok_or("portable keyframe has no exclusive monitors")?;
        if fujimod_emulator_cpu::exclusive::Monitors::checkpoint_holds_reservation(
            source_exclusive,
        )? {
            return Err("engine switch refused: an exclusive reservation is live; \
                 transfer at a boundary without one"
                .into());
        }
        let receiver_state = receiver
            .state
            .try_borrow()
            .map_err(|_| "engine switch requires a stopped board")?;
        let receiver_monitors = receiver_state
            .exclusive
            .lock()
            .map_err(|_| "exclusive monitors poisoned")?;
        if receiver_monitors.active() {
            return Err("engine switch refused: receiver has a live exclusive reservation".into());
        }
        let exclusive = receiver_monitors.export_checkpoint();
        blobs[header.processors] = exclusive.into();
        Ok(Encoded::encode(KIND, &header)?
            .with_blobs(blobs)
            .with_children(encoded.children().to_vec()))
    }

    pub fn portable_policy(encoded: &Encoded) -> Result<ExecutionPolicy, String> {
        Ok(Self::portable_header(encoded)?.runtime.execution_policy)
    }

    fn portable_header(
        encoded: &Encoded,
    ) -> Result<Header<Saved, decoder::Checkpoint, observe::Entries>, String> {
        let header: Header<Saved, decoder::Checkpoint, observe::Entries> = encoded.decode(KIND)?;
        if encoded.blobs().len() != header.processors + 1
            || !(2..=3).contains(&encoded.children().len())
            || header.processors != header.runtime.instructions.len()
        {
            return Err("snapshot processor or child count differs".into());
        }
        Ok(header)
    }
}
impl Keyframe {
    pub fn export(&self) -> Result<Encoded, String> {
        if let Some(reason) = &self.durable_blocker {
            return Err(reason.clone());
        }
        let header = Header {
            runtime: &self.saved,
            decoders: &self.decoders,
            entries: &self.entries,
            processors: self.processors.len(),
            next_core: self.next_core,
            slice_left: self.slice_left,
            quantum: self.quantum,
            poll_loops: self.poll_loops,
            host_pause: self.host_pause,
            isolated_core: self.isolated_core,
            hooks: self.hooks.iter().map(|(core, _)| *core).collect(),
            mmio: self.mmio.clone(),
            controllers: self.controllers.clone(),
            observations: self.observations.clone(),
        };
        let mut blobs = self
            .processors
            .iter()
            .map(|cpu| cpu.export().map(Into::into))
            .collect::<Result<Vec<_>, _>>()?;
        blobs.push(self.exclusive.export_checkpoint().into());
        let mut children = vec![self.memory.export()?, self.devices.export()?];
        if let Some(domain) = &self.domain {
            children.push(domain.export()?);
        }
        Ok(Encoded::encode(KIND, &header)?
            .with_blobs(blobs)
            .with_children(children))
    }
}
impl Board {
    pub fn import_keyframe(&self, encoded: &Encoded) -> Result<Keyframe, String> {
        if let Some(reason) = self.durable_blocker() {
            return Err(reason);
        }
        let state = self
            .state
            .try_borrow()
            .map_err(|_| "snapshot import requires a stopped board")?;
        state.checkpoint_boundary()?;
        let header: Header<Saved, decoder::Checkpoint, observe::Entries> = encoded.decode(KIND)?;
        let n = self.cpus.len();
        if header.processors != n
            || encoded.blobs().len() != n + 1
            || encoded.children().len() != 2 + usize::from(state.domain.is_some())
            // A board with parallel windows wires its processors' hooks
            // differently (window workers); the import takes this board's own
            // wiring, so a keyframe from an ordered board of the same
            // definition carries over into Interactive windows.
            || (self.parallel_window_ticks.is_none()
                && header.hooks
                    != self
                        .hook_wiring()
                        .iter()
                        .map(|(core, _)| *core)
                        .collect::<Vec<_>>())
            || header.mmio != self.mmio
            || header.controllers
                != state
                    .core_interrupts
                    .iter()
                    .map(|c| c.as_ref().map(|c| c.device))
                    .collect::<Vec<_>>()
            || header.observations != self.observation_topology()
            || header.isolated_core.is_some()
            || n == 0
            || header.next_core >= n
            || header.quantum == Some(0)
        {
            let hooks = self
                .hook_wiring()
                .iter()
                .map(|(core, _)| *core)
                .collect::<Vec<_>>();
            let part = if header.processors != n || encoded.blobs().len() != n + 1 {
                "processors"
            } else if encoded.children().len() != 2 + usize::from(state.domain.is_some()) {
                "device domain"
            } else if self.parallel_window_ticks.is_none() && header.hooks != hooks {
                "hooks"
            } else if header.mmio != self.mmio {
                "MMIO views"
            } else if header.observations != self.observation_topology() {
                "observations"
            } else if n == 0
                || header.next_core >= n
                || header.isolated_core.is_some()
                || header.quantum == Some(0)
            {
                "scheduler"
            } else {
                "interrupt controllers"
            };
            return Err(format!(
                "snapshot processor/execution wiring differs ({part})"
            ));
        }
        let saved = &header.runtime;
        if [
            &saved.interrupt_changed,
            &saved.released,
            &saved.waiting,
            &saved.waiting_event,
            &saved.events,
            &saved.interrupt_delivery,
        ]
        .iter()
        .any(|v| v.len() != n)
            || saved.pins.len() != n
            || saved.instructions.len() != n
            || saved.epoch_instructions.len() != n
            || saved
                .epoch_instructions
                .iter()
                .zip(&saved.instructions)
                .any(|(start, now)| start > now)
            || saved.accounted.len() != n
            || saved.spin_debt.len() != n
            || saved.mprofile.len() != n
            || saved.aprofile.len() != n
            || saved.processor_deadlines.len() != n
            || saved.processor_generations.len() != n
            || saved.code_run.is_some_and(|id| id >= n)
            || saved.deadlines.len() != state.bus.len()
            || saved.generations.len() != state.bus.len()
            || saved.timeline.ratio() != state.timeline.ratio()
        {
            return Err("snapshot scheduler geometry or clock differs".into());
        }
        saved.timeline.validate_targets(state.bus.len(), n)?;
        for (profile, saved) in state.mprofile.iter().zip(&saved.mprofile) {
            match (profile, saved) {
                (Some(profile), Some(saved)) => profile.lock().validate_checkpoint(saved)?,
                (None, None) => (),
                _ => return Err("snapshot M-profile wiring differs".into()),
            }
        }
        for (profile, saved_profile) in state.aprofile.iter().zip(&saved.aprofile) {
            match (profile, saved_profile) {
                (Some(profile), Some(saved_profile)) => {
                    profile.validate_checkpoint(saved_profile, saved.timeline.now())?
                }
                (None, None) => (),
                _ => return Err("snapshot A-profile wiring differs".into()),
            }
        }
        match (&state.interrupts, &saved.gic) {
            (Some(current), Some(saved)) => current.gic.boxed_clone().restore(saved)?,
            (None, None) => (),
            _ => return Err("snapshot GIC wiring differs".into()),
        }
        state.decoders.validate_checkpoint(&header.decoders)?;
        let memory = state.memory.import_checkpoint(&encoded.children()[0])?;
        let devices = state.bus.import_checkpoint(&encoded.children()[1])?;
        let domain = state
            .domain
            .as_ref()
            .map(|service| service.import_checkpoint(&encoded.children()[2]))
            .transpose()?;
        let exclusive = state
            .exclusive
            .lock()
            .map_err(|_| "exclusive monitors poisoned")?
            .import_checkpoint(&encoded.blobs()[n])?;
        let processors = self
            .cpus
            .iter()
            .zip(&encoded.blobs()[..n])
            .map(|(cpu, bytes)| cpu.import_snapshot(bytes))
            .collect::<Result<_, _>>()?;
        Ok(Keyframe {
            owner: Rc::downgrade(&self.state),
            processors,
            devices,
            domain,
            memory,
            decoders: header.decoders,
            exclusive,
            saved: header.runtime,
            entries: header.entries,
            next_core: header.next_core,
            slice_left: header.slice_left,
            quantum: header.quantum,
            poll_loops: header.poll_loops,
            host_pause: header.host_pause,
            isolated_core: header.isolated_core,
            hooks: self.hook_wiring(),
            mmio: header.mmio,
            controllers: header.controllers,
            observations: header.observations,
            durable_blocker: None,
        })
    }
}

pub(super) mod policy {
    use super::*;
    pub fn serialize<S: serde::Serializer>(
        value: &ExecutionPolicy,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        value.name().serialize(serializer)
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<ExecutionPolicy, D::Error> {
        ExecutionPolicy::parse(&String::deserialize(deserializer)?)
            .map_err(serde::de::Error::custom)
    }
}
pub(super) mod timeline {
    use super::*;
    pub fn serialize<S: serde::Serializer>(
        value: &Timeline,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        value.save().serialize(serializer)
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Timeline, D::Error> {
        Timeline::restore(&Value::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}
pub(super) mod frames {
    use super::*;
    use fujimod_emulator_devices::graphics::scanout::Frame;
    #[derive(Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Image<B> {
        output: usize,
        sequence: u64,
        width: u32,
        height: u32,
        rgba: B,
    }
    #[derive(Serialize)]
    struct Bytes<'a>(#[serde(with = "fujimod_emulator_devices::checkpoint::bytes")] &'a [u8]);
    #[derive(Deserialize)]
    struct Owned(#[serde(with = "fujimod_emulator_devices::checkpoint::bytes")] Vec<u8>);
    pub fn serialize<S: serde::Serializer>(
        frames: &BTreeMap<usize, Frame>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        frames
            .iter()
            .map(|(id, frame)| {
                (
                    *id,
                    Image {
                        output: frame.output,
                        sequence: frame.sequence,
                        width: frame.width,
                        height: frame.height,
                        rgba: Bytes(&frame.rgba),
                    },
                )
            })
            .collect::<BTreeMap<_, _>>()
            .serialize(serializer)
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<BTreeMap<usize, Frame>, D::Error> {
        BTreeMap::<usize, Image<Owned>>::deserialize(deserializer)?
            .into_iter()
            .map(|(id, frame)| {
                let len = (frame.width as usize)
                    .checked_mul(frame.height as usize)
                    .and_then(|n| n.checked_mul(4));
                if len != Some(frame.rgba.0.len()) {
                    return Err(serde::de::Error::custom("snapshot frame extent differs"));
                }
                Ok((
                    id,
                    Frame {
                        output: frame.output,
                        sequence: frame.sequence,
                        width: frame.width,
                        height: frame.height,
                        rgba: frame.rgba.0.into(),
                    },
                ))
            })
            .collect()
    }
}

pub(super) mod records {
    use super::*;
    use fujimod_emulator_devices::record::Value as RecordValue;
    use std::borrow::Cow;

    #[derive(Serialize)]
    #[serde(tag = "kind", content = "value")]
    enum ValueRef<'a> {
        None,
        Int(i128),
        Float(f64),
        Bool(bool),
        Str(&'a str),
        Static(&'a str),
        List(Vec<ValueRef<'a>>),
        Tuple(Vec<ValueRef<'a>>),
        Bytes(&'a [u8]),
        Dict(Vec<(ValueRef<'a>, ValueRef<'a>)>),
        Hex(u128),
    }

    impl<'a> From<&'a RecordValue> for ValueRef<'a> {
        fn from(value: &'a RecordValue) -> Self {
            match value {
                RecordValue::None => Self::None,
                RecordValue::Int(value) => Self::Int(*value),
                RecordValue::Float(value) => Self::Float(*value),
                RecordValue::Bool(value) => Self::Bool(*value),
                RecordValue::Str(value) => Self::Str(value),
                RecordValue::Static(value) => Self::Static(value),
                RecordValue::List(values) => Self::List(values.iter().map(Into::into).collect()),
                RecordValue::Tuple(values) => Self::Tuple(values.iter().map(Into::into).collect()),
                RecordValue::Bytes(value) => Self::Bytes(value),
                RecordValue::Dict(values) => Self::Dict(
                    values
                        .iter()
                        .map(|(key, value)| (key.into(), value.into()))
                        .collect(),
                ),
                RecordValue::Hex(value) => Self::Hex(*value),
            }
        }
    }

    #[derive(Deserialize)]
    #[serde(tag = "kind", content = "value", deny_unknown_fields)]
    enum SavedValue {
        None,
        Int(i128),
        Float(f64),
        Bool(bool),
        Str(String),
        Static(String),
        List(Vec<SavedValue>),
        Tuple(Vec<SavedValue>),
        Bytes(Vec<u8>),
        Dict(Vec<(SavedValue, SavedValue)>),
        Hex(u128),
    }

    impl From<SavedValue> for RecordValue {
        fn from(value: SavedValue) -> Self {
            match value {
                SavedValue::None => Self::None,
                SavedValue::Int(value) => Self::Int(value),
                SavedValue::Float(value) => Self::Float(value),
                SavedValue::Bool(value) => Self::Bool(value),
                SavedValue::Str(value) => Self::Str(value),
                SavedValue::Static(value) => Self::Static(Cow::Owned(value)),
                SavedValue::List(values) => {
                    Self::List(values.into_iter().map(Into::into).collect())
                }
                SavedValue::Tuple(values) => {
                    Self::Tuple(values.into_iter().map(Into::into).collect())
                }
                SavedValue::Bytes(value) => Self::Bytes(value),
                SavedValue::Dict(values) => Self::Dict(
                    values
                        .into_iter()
                        .map(|(key, value)| (key.into(), value.into()))
                        .collect(),
                ),
                SavedValue::Hex(value) => Self::Hex(value),
            }
        }
    }

    #[derive(Serialize)]
    struct RecordRef<'a> {
        name: &'a str,
        fields: Vec<(&'a str, ValueRef<'a>)>,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct SavedRecord {
        name: String,
        fields: Vec<(String, SavedValue)>,
    }

    pub fn serialize<S: serde::Serializer>(
        records: &[Record],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        records
            .iter()
            .map(|record| RecordRef {
                name: record.name.as_ref(),
                fields: record
                    .fields
                    .iter()
                    .map(|(key, value)| (key.as_ref(), value.into()))
                    .collect(),
            })
            .collect::<Vec<_>>()
            .serialize(serializer)
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<Record>, D::Error> {
        Ok(Vec::<SavedRecord>::deserialize(deserializer)?
            .into_iter()
            .map(|record| Record {
                name: Cow::Owned(record.name),
                fields: record
                    .fields
                    .into_iter()
                    .map(|(key, value)| (Cow::Owned(key), value.into()))
                    .collect(),
            })
            .collect())
    }
}
