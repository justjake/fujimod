use super::*;
use arm64::checkpoint::{SYSTEM, State as ArchitecturalState};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Architecture {
    #[serde(rename = "armv8a")]
    ArmV8A(ArchitecturalState),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    schema: u32,
    architecture: Architecture,
}

pub(super) struct Saved {
    owner: Identity,
    state: ArchitecturalState,
}

impl Saved {
    pub(super) fn capture(core: &Core) -> Result<Box<dyn Snapshot>, String> {
        let mut state = ArchitecturalState::capture(core)?;
        state.set_extra_system(
            core.state
                .controls
                .borrow()
                .iter()
                .filter(|&(&encoding, _)| encoding != 0xc000 && !SYSTEM.contains(&encoding))
                .map(|(&encoding, &value)| (encoding, value))
                .collect(),
        );
        Ok(Box::new(Self {
            owner: core.identity,
            state,
        }))
    }

    /// Accept this engine's document or another engine's portable state
    /// ([`ArchitecturalState::encode_portable`]), as an engine switch hands
    /// over. Both pass the same checks; state this core cannot hold is refused.
    pub(super) fn import(core: &Core, bytes: &[u8]) -> Result<Box<dyn Snapshot>, String> {
        let state = match ArchitecturalState::decode_portable(bytes)? {
            Some(state) => state,
            None => Self::decode_document(bytes)?,
        };
        state.validate(core)?;
        let pstate = state.pstate();
        // The native system state models NZCV, PAN, DAIF and the active mode.
        if pstate & !0xf040_03c5 != 0 || !matches!(pstate & 0x1f, 0 | 4 | 5) {
            return Err("A64 snapshot has unsupported PSTATE".into());
        }
        Ok(Box::new(Self {
            owner: core.identity,
            state,
        }))
    }

    fn decode_document(mut bytes: &[u8]) -> Result<ArchitecturalState, String> {
        let document: Document =
            ciborium::from_reader(&mut bytes).map_err(|e| format!("A64 snapshot decode: {e}"))?;
        if document.schema != 1 || !bytes.is_empty() {
            return Err("invalid A64 snapshot envelope".into());
        }
        let Architecture::ArmV8A(state) = document.architecture;
        Ok(state)
    }

    pub(super) fn restore(core: &Core, snapshot: &dyn Snapshot) -> Result<(), String> {
        let saved = snapshot
            .as_any()
            .downcast_ref::<Self>()
            .filter(|saved| saved.owner == core.identity)
            .ok_or("A64 snapshot belongs to a different processor")?;
        saved.state.validate(core)?;
        // Older portable state relies on the receiving board for affinity
        // and exception routing. Native checkpoints supply them explicitly.
        core.state
            .controls
            .borrow_mut()
            .retain(|encoding, _| matches!(*encoding, 0xc005 | 0xe088 | 0xf088));
        saved.state.install(core)?;
        if let Some((irq, fiq)) = saved.state.interrupt_pins() {
            core.pins.publish(irq, fiq);
        }
        core.state.fault.take();
        core.state.count.set(0);
        core.state.run_base.set(0);
        core.state.clock.set(None);
        core.state.write_watches.take();
        Ok(())
    }
}

impl Snapshot for Saved {
    fn owner(&self) -> Identity {
        self.owner
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn export(&self) -> Result<Vec<u8>, String> {
        let mut bytes = Vec::new();
        ciborium::into_writer(
            &Document {
                schema: 1,
                architecture: Architecture::ArmV8A(self.state.clone()),
            },
            &mut bytes,
        )
        .map_err(|e| format!("A64 snapshot encode: {e}"))?;
        Ok(bytes)
    }
}
