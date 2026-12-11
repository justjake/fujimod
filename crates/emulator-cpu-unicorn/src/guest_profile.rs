//! Block-entry guest profile for the AArch64 Unicorn backend.
//!
//! The profile only observes: a block hook counts entries per block address and
//! never changes execution. An AArch64 block has fixed 4-byte instructions, so
//! a block contributes `bytes / 4` instructions to the phase active at its entry.
//! That counts every instruction of an entered block, including ones after a
//! taken early exit, which a counted backend would not.
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::c_void;

use fujimod_emulator_cpu::{
    Block, Cpu, GuestBlockCount, GuestProfilePhase, Hook, HookId, HookRange, Model,
};

use crate::Core;

struct Counts {
    blocks: RefCell<BTreeMap<u64, GuestBlockCount>>,
    key: Cell<bool>,
}

pub(crate) struct Active {
    hook: HookId,
    counts: Box<Counts>,
}

unsafe fn enter(block: Block, data: *mut c_void) {
    let counts = unsafe { &*data.cast::<Counts>() };
    let instructions = u64::from(block.bytes / 4);
    let mut blocks = counts.blocks.borrow_mut();
    let row = blocks.entry(block.address).or_insert(GuestBlockCount {
        address: block.address,
        entries: 0,
        idle_instructions: 0,
        key_instructions: 0,
    });
    row.entries += 1;
    if counts.key.get() {
        row.key_instructions += instructions;
    } else {
        row.idle_instructions += instructions;
    }
}

impl Core {
    pub(crate) fn begin_guest_profile(&self) -> Result<(), String> {
        if self.model != Model::ArmV8A {
            return Ok(());
        }
        if self.guest_profile.borrow().is_some() {
            return Err("guest profile is already active".into());
        }
        let counts = Box::new(Counts {
            blocks: RefCell::new(BTreeMap::new()),
            key: Cell::new(false),
        });
        let data = (&*counts as *const Counts).cast_mut().cast::<c_void>();
        // The callback only reads `counts`, which the profile owns until it removes the hook.
        let hook = unsafe {
            self.install_hook(Hook::Block {
                callback: enter,
                data,
                range: HookRange::All,
            })?
        };
        *self.guest_profile.borrow_mut() = Some(Active { hook, counts });
        // Translated blocks made before the hook existed would never report entries.
        self.invalidate_code(None)
    }

    pub(crate) fn set_guest_profile_phase(&self, phase: GuestProfilePhase) {
        if let Some(active) = self.guest_profile.borrow().as_ref() {
            active.counts.key.set(phase == GuestProfilePhase::Key);
        }
    }

    pub(crate) fn end_guest_profile(&self) -> Result<Option<Vec<GuestBlockCount>>, String> {
        let Some(active) = self.guest_profile.borrow_mut().take() else {
            return Ok(None);
        };
        self.remove_hook(active.hook)?;
        self.invalidate_code(None)?;
        let blocks = active.counts.blocks.take();
        Ok(Some(blocks.into_values().collect()))
    }
}
