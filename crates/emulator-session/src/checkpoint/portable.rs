//! A durable session point combines board, shared wires and queued host input.
//! Receiving sessions supply the matching constructor and external attachments.
use super::*;
use fujimod_emulator::board::keyframe::Keyframe;
use fujimod_emulator_cpu::ExecutionPolicy;
use fujimod_emulator_devices::checkpoint::Checkpoint as Encoded;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
const KIND: &str = "emulator-session-v4";
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Identities {
    firmware_images: Value,
    device_graph: Value,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header<C, D> {
    definition: serde_json::Value,
    identities: Identities,
    nodes: BTreeMap<String, usize>,
    contacts: Vec<String>,
    controls: C,
    contact_driver: D,
    #[serde(default)]
    initial_positions: BTreeMap<String, String>,
}
fn identities(definition: &Value) -> Identities {
    let inputs = definition.get("inputs").unwrap_or(&Value::Null);
    let firmware_images = json!({
        "update": inputs.get("update").cloned().unwrap_or(Value::Null),
        "boot_rom": inputs
            .get("boot_rom")
            .and_then(|image| image.get("content"))
            .cloned()
            .unwrap_or(Value::Null),
    });
    let device_graph = json!({
        "execution": definition.get("execution").cloned().unwrap_or(Value::Null),
        "devices": definition.get("devices").cloned().unwrap_or(Value::Null),
        "scene": definition.get("scene").cloned().unwrap_or(Value::Null),
    });
    Identities {
        firmware_images,
        device_graph,
    }
}
impl Snapshot {
    /// Validate a portable checkpoint envelope and return its saved counters.
    /// Board and session compatibility is checked when it is imported.
    pub fn inspect(bytes: &[u8]) -> Result<(u64, Vec<u64>), String> {
        let encoded = Encoded::from_bytes(bytes)?;
        Self::definition(&encoded)?;
        Keyframe::portable_metadata(&encoded.children()[0])
    }

    /// Read the saved constructor definition without importing the snapshot.
    pub fn definition(encoded: &Encoded) -> Result<Value, String> {
        let header: Header<Value, Value> = encoded.decode(KIND)?;
        if !encoded.blobs().is_empty() || encoded.children().len() != 2 {
            return Err("snapshot session child/blob count differs".into());
        }
        let expected = identities(&header.definition);
        if expected != header.identities {
            return Err("snapshot firmware or device graph identity differs".into());
        }
        Ok(header.definition)
    }
    pub fn export(&self) -> Result<Vec<u8>, String> {
        self.export_checkpoint()?.to_bytes()
    }

    /// Rebind a checkpoint taken on one execution engine to `receiver`, a
    /// session opened from the same inputs on another engine. Only the
    /// definition's `engine` is replaced; `processors` replaces, in board order,
    /// the processor states the receiving engine cannot read, and the board's
    /// hook wiring and exclusive monitors follow the receiver. Everything else
    /// is carried as saved and checked when the receiver imports the result.
    /// Adapted from justjake/fujimod#1147 (635e404bc5).
    pub fn rebind_engine(
        encoded: &Encoded,
        receiver: &Session,
        processors: &[Option<std::sync::Arc<[u8]>>],
    ) -> Result<Encoded, String> {
        let mut header: Header<ciborium::Value, ciborium::Value> = encoded.decode(KIND)?;
        if !encoded.blobs().is_empty() || encoded.children().len() != 2 {
            return Err("snapshot session child/blob count differs".into());
        }
        if identities(&header.definition) != header.identities {
            return Err("snapshot firmware or device graph identity differs".into());
        }
        let engine = receiver
            .definition
            .get("engine")
            .ok_or("receiving session names no engine")?
            .clone();
        header
            .definition
            .as_object_mut()
            .ok_or("snapshot session definition is not an object")?
            .insert("engine".into(), engine);
        header.identities = identities(&header.definition);
        let board = Keyframe::for_engine(&encoded.children()[0], processors, &receiver.board)?;
        Ok(Encoded::encode(KIND, &header)?
            .with_children(vec![board, encoded.children()[1].clone()]))
    }
    pub fn export_checkpoint(&self) -> Result<Encoded, String> {
        let header = Header {
            definition: self.definition.clone(),
            identities: identities(&self.definition),
            nodes: self.nodes.clone(),
            contacts: self.contacts.clone(),
            controls: &self.controls,
            contact_driver: &self.contact_driver,
            initial_positions: self.initial_positions.clone(),
        };
        Ok(Encoded::encode(KIND, &header)?
            .with_children(vec![self.board.export()?, self.resources.export()?]))
    }

    /// Rebind a checkpoint taken on one execution engine to `receiver`, a
    /// session opened from the same inputs on another engine. Its definition
    /// may differ only in `engine`. `processors` replaces, in board order, the
    /// processor states the receiving engine cannot read; the board's hook
    /// wiring follows the receiver. Everything else is carried as saved and
    /// checked when the receiver imports the result.
    pub fn rebind_engine(
        encoded: &Encoded,
        receiver: &Session,
        processors: &[Option<std::sync::Arc<[u8]>>],
    ) -> Result<Encoded, String> {
        let mut header: Header<ciborium::Value, ciborium::Value> = encoded.decode(KIND)?;
        if !encoded.blobs().is_empty() || encoded.children().len() != 2 {
            return Err("snapshot session child/blob count differs".into());
        }
        if identities(&header.definition) != header.identities {
            return Err("snapshot firmware or device graph identity differs".into());
        }
        let engine = receiver
            .definition
            .get("engine")
            .ok_or("receiving session names no engine")?
            .clone();
        header
            .definition
            .as_object_mut()
            .ok_or("snapshot session definition is not an object")?
            .insert("engine".into(), engine);
        header.identities = identities(&header.definition);
        let board = Keyframe::for_engine(&encoded.children()[0], processors, &receiver.board)?;
        Ok(Encoded::encode(KIND, &header)?
            .with_children(vec![board, encoded.children()[1].clone()]))
    }
}
impl Session {
    /// Export this stopped session for a receiving session that runs under
    /// `policy`. Restoring a checkpoint adopts its execution policy, and a
    /// receiving backend may refuse other policies (Dynarmic A64 runs only
    /// Interactive), so the source takes the policy before it is saved.
    pub fn export_for_receiver(&mut self, policy: ExecutionPolicy) -> Result<Encoded, String> {
        self.board.set_execution_policy(policy)?;
        self.checkpoint(None)?.export_checkpoint()
    }
    pub(super) fn validate_snapshot(&self, saved: &Snapshot) -> Result<(), String> {
        if saved.definition != self.definition
            || saved.nodes != self.nodes
            || saved.contacts != self.contacts.keys().cloned().collect::<Vec<_>>()
        {
            return Err("snapshot session definition or attachments differ".into());
        }
        // The definitions match, so a session whose controls are not yet
        // connected adopts the snapshot's panel and driver on restore.
        match (&self.controls, &saved.controls) {
            (Some(current), Some(saved)) if current.spec() == saved.spec() => (),
            (None, _) => (),
            _ => return Err("snapshot physical contact circuits differ".into()),
        }
        match (&self.contact_driver, &saved.contact_driver) {
            (Some(current), Some(driver)) => current.validate_checkpoint(driver, saved.now())?,
            (None, _) => (),
            _ => return Err("snapshot host input driver differs".into()),
        }
        self.resources.validate_checkpoint(&saved.resources)
    }
    /// Decode and validate data for this stopped session. Applying the point is
    /// an explicit `restore` operation; import does not execute or drive inputs.
    pub fn import_snapshot(&self, bytes: &[u8]) -> Result<Snapshot, String> {
        let encoded = Encoded::from_bytes(bytes)?;
        self.import_checkpoint(&encoded)
    }
    pub fn import_checkpoint(&self, encoded: &Encoded) -> Result<Snapshot, String> {
        let header: Header<Option<SwitchPanel>, Option<super::super::contact_driver::Driver>> =
            encoded.decode(KIND)?;
        if !encoded.blobs().is_empty() || encoded.children().len() != 2 {
            return Err("snapshot session child/blob count differs".into());
        }
        if identities(&header.definition) != header.identities
            || identities(&self.definition) != header.identities
        {
            return Err("snapshot firmware or device graph identity differs".into());
        }
        let resources = self.resources.import_checkpoint(&encoded.children()[1])?;
        let board = self.board.import_keyframe(&encoded.children()[0])?;
        let saved = Snapshot {
            definition: header.definition,
            nodes: header.nodes,
            contacts: header.contacts,
            board,
            resources,
            controls: header.controls,
            contact_driver: header.contact_driver,
            initial_positions: header.initial_positions,
        };
        self.validate_snapshot(&saved)?;
        Ok(saved)
    }
}
