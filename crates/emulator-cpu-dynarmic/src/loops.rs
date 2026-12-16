//! Run-limit bounded fast-forward of ARM loops.
use super::{Core, NativeAccess, ffi};
use fujimod_emulator_cpu::{
    Access, Cpu, Hook, HookRange, arm, armv7a,
    loop_proof::{
        self, DoublewordCopyLoop, Isa, Proof, RegisterLoop, ShiftCountLoop, State, WordFillLoop,
    },
    loops::LoopMode,
};
use std::cell::{Cell, RefCell};
use std::sync::atomic::Ordering;

const PROOF_CACHE_SLOTS: usize = 16;

/// A direct A32 B to its own address. Its condition is evaluated by the CPU.
pub(super) fn is_self_branch(word: u32) -> bool {
    word >> 28 != 15 && word & 0x0fff_ffff == 0x0aff_fffe
}

pub(super) fn is_shift_count_branch(word: u32) -> bool {
    word == 0x8aff_fffb // BHI to the head of a four-instruction loop.
}

pub(super) fn is_word_fill_branch(word: u32) -> bool {
    word == 0x1aff_fffc // BNE to the head of a three-instruction loop.
}

pub(super) fn is_doubleword_copy_branch(word: u32) -> bool {
    word == 0x1aff_fffb // BNE to the head of a four-instruction loop.
}

pub(super) extern "C" fn is_counted_loop(branch: u32, first: u32, second: u32, third: u32) -> bool {
    if is_word_fill_branch(branch) {
        WordFillLoop::decode([first, second]).is_some()
    } else if is_doubleword_copy_branch(branch) {
        DoublewordCopyLoop::decode([first, second, third]).is_some()
    } else {
        is_shift_count_branch(branch) && ShiftCountLoop::decode([first, second, third]).is_some()
    }
}

#[derive(Default)]
pub(super) struct Loops {
    pub stable: Cell<bool>,
    pub mode: Cell<LoopMode>,
    pub skipped: Cell<u64>,
    pub clock_poll: Cell<u64>,
    proofs: [RefCell<Option<DecodedLoop>>; PROOF_CACHE_SLOTS],
}

enum Advance {
    Counter(RegisterLoop),
    ShiftCount(ShiftCountLoop),
    WordFill(WordFillLoop),
    DoublewordCopy(DoublewordCopyLoop),
    General(Proof),
}

struct DecodedLoop {
    address: u64,
    privileged: bool,
    bytes: [u8; 64],
    advance: Option<Advance>,
}

impl Core {
    pub(super) fn advance_loop(
        &self,
        pc: u32,
        cpsr: u32,
        word: u32,
        remaining: u64,
        native_pages: bool,
    ) -> Result<bool, String> {
        if self.shared.device_accessed.get()
            || self.loops.mode.get() != LoopMode::Accelerate
            || cpsr & 0x0700_fe20 != 0
            || !arm::condition_passes(word >> 28, cpsr)
        {
            return Ok(false);
        }
        let address = u64::from(pc);
        let Some(start) = loop_proof::loop_start(Isa::A32, address, word) else {
            return Ok(false);
        };
        if self.loop_observed(start, address + 3) {
            return Ok(false);
        }
        if is_self_branch(word) {
            // The taken branch changes neither registers nor flags. The
            // owner has bounded the window before the next input can change.
            self.charge_loop(remaining);
            return Ok(true);
        }
        let size = (address - start) as usize + 4;
        let mut bytes = [0; 64];
        if native_pages
            && let Some(NativeAccess::Ram(pointer, _)) =
                self.shared.native_access(start as u32, size, Access::Fetch)
        {
            // A checked native page already covers the whole loop in RAM.
            unsafe { std::ptr::copy_nonoverlapping(pointer, bytes.as_mut_ptr(), size) };
        } else if self
            .read_virtual(start, Access::Fetch, &mut bytes[..size])
            .is_err()
        {
            return Ok(false);
        }
        let privileged = cpsr & 31 != 0x10;
        // Recheck the actual instruction bytes even when another core or DMA
        // can write the backing. Only the decode is reused.
        let index = (pc as usize >> 2) & (PROOF_CACHE_SLOTS - 1);
        let mut entry = self.loops.proofs[index].borrow_mut();
        if !entry.as_ref().is_some_and(|entry| {
            entry.address == address && entry.privileged == privileged && entry.bytes == bytes
        }) {
            let advance = if is_shift_count_branch(word) {
                let (words, _) = bytes[..size].as_chunks::<4>();
                let body = std::array::from_fn(|index| u32::from_le_bytes(words[index]));
                ShiftCountLoop::decode(body).map(Advance::ShiftCount)
            } else if is_word_fill_branch(word) {
                let (words, _) = bytes[..size].as_chunks::<4>();
                let body = std::array::from_fn(|index| u32::from_le_bytes(words[index]));
                WordFillLoop::decode(body).map(Advance::WordFill)
            } else if is_doubleword_copy_branch(word) {
                let (words, _) = bytes[..size].as_chunks::<4>();
                let body = std::array::from_fn(|index| u32::from_le_bytes(words[index]));
                DoublewordCopyLoop::decode(body).map(Advance::DoublewordCopy)
            } else if word >> 28 == 10 {
                RegisterLoop::decode(start, &bytes[..size], |word| {
                    privileged && armv7a::data_cache_set_way(word)
                })
                .map(Advance::Counter)
            } else {
                Proof::decode(Isa::A32, start, address, &bytes[..size]).map(Advance::General)
            };
            *entry = Some(DecodedLoop {
                address,
                privileged,
                bytes,
                advance,
            });
        }
        let Some(advance) = entry.as_ref().and_then(|entry| entry.advance.as_ref()) else {
            return Ok(false);
        };
        let mut registers = [0; 15];
        unsafe { ffi::dynarmic_read_gprs(self.inst, registers.as_mut_ptr()) };
        let before = State { registers, cpsr };
        let (after, skipped) = match advance {
            Advance::Counter(proof) => {
                let Some(advanced) = proof.advance(before, remaining) else {
                    return Ok(false);
                };
                advanced
            }
            Advance::ShiftCount(proof) => {
                let Some(advanced) = proof.advance(before, remaining) else {
                    return Ok(false);
                };
                advanced
            }
            Advance::WordFill(proof) => {
                if !native_pages {
                    return Ok(false);
                }
                let Some(advanced) = self.advance_word_fill(proof, before, remaining) else {
                    return Ok(false);
                };
                advanced
            }
            Advance::DoublewordCopy(proof) => {
                if !native_pages {
                    return Ok(false);
                }
                let Some(advanced) = self.advance_doubleword_copy(proof, before, remaining) else {
                    return Ok(false);
                };
                advanced
            }
            Advance::General(proof) => {
                // Observational reads admit RAM only. A device read may change state.
                let rounds = remaining / proof.length();
                let Ok(advanced) = proof.advance(before, rounds, |address, width| {
                    if !(address as usize).is_multiple_of(width) {
                        return None;
                    }
                    let mut bytes = [0; 4];
                    self.read_virtual(address.into(), Access::Read, &mut bytes[..width])
                        .ok()?;
                    Some(u32::from_le_bytes(bytes))
                }) else {
                    return Ok(false);
                };
                (advanced.state, advanced.iterations * proof.length())
            }
        };
        if skipped == 0 || skipped > remaining {
            return Ok(false);
        }
        if after != before {
            // Loop proofs change only general registers and arithmetic
            // flags. They cannot switch register banks or translation mode.
            debug_assert_eq!(after.cpsr & 0x0fff_ffff, cpsr & 0x0fff_ffff);
            unsafe {
                ffi::dynarmic_write_loop_state(
                    self.inst,
                    after.registers.as_ptr(),
                    after.cpsr,
                    after.cpsr != cpsr,
                );
            }
        }
        self.charge_loop(skipped);
        Ok(true)
    }

    pub(super) fn loop_observed(&self, start: u64, last: u64) -> bool {
        // The skipped entries are the loop's own instructions: an observer
        // of other instructions sees none of them.
        let observer = self.scheduler_hook.get().map(|hook| hook.key);
        self.shared.observers.borrow().iter().any(|&(id, hook)| {
            Some(id) != observer
                && match hook {
                    Hook::Instruction {
                        range: HookRange::Inclusive { begin, end },
                        ..
                    } => begin <= last && start <= end,
                    Hook::Instruction { .. } | Hook::Memory { read: true, .. } => true,
                    _ => false,
                }
        })
    }

    pub(super) fn charge_loop(&self, skipped: u64) {
        self.last_progress.set(self.last_progress.get() + skipped);
        self.loops
            .skipped
            .set(self.loops.skipped.get().saturating_add(skipped));
    }

    fn advance_doubleword_copy(
        &self,
        proof: &DoublewordCopyLoop,
        before: State,
        remaining: u64,
    ) -> Option<(State, u64)> {
        let (source, destination) = proof.addresses(&before);
        let width = DoublewordCopyLoop::WIDTH;
        if (source | destination) as usize & (width - 1) != 0 {
            return None;
        }
        if self.shared.parallel_ram.get() {
            if self.shared.window_write_pages.borrow().is_none() {
                return None;
            }
            self.shared.sync_code_watch_guard();
            if self.shared.code_watch_guard.load(Ordering::Acquire) != 0 {
                return None;
            }
        }
        let destination_address = destination;
        let source_page = self.shared.inline_page(source);
        let destination_page = self.shared.inline_page(destination);
        if source_page.is_null() || destination_page.is_null() || destination_page.addr() & 1 != 0 {
            return None;
        }
        let source_offset = source as usize & 4095;
        let destination_offset = destination as usize & 4095;
        let room = 4096 - source_offset.max(destination_offset);
        let source = unsafe {
            source_page
                .map_addr(|address| address & !1)
                .add(source_offset)
        };
        let destination = unsafe { destination_page.add(destination_offset) };
        let advanced = proof.advance(before, remaining, room, |last| {
            let bytes = last + width;
            if source.addr() < destination.addr().checked_add(bytes)?
                && destination.addr() < source.addr().checked_add(bytes)?
            {
                return None;
            }
            Some(u64::from_le_bytes(unsafe {
                source.add(last).cast::<[u8; 8]>().read()
            }))
        })?;
        let reported = self.reported_span(destination_address, destination, advanced.bytes)?;
        // The approved inline pages cover the complete span. The writable
        // entry is already dirty and excludes code and page-table watches.
        unsafe { std::ptr::copy_nonoverlapping(source, destination, advanced.bytes) };
        if let Some(canonical) = reported {
            self.shared.note_guest_store(canonical, advanced.bytes);
        }
        Some((advanced.state, advanced.entries))
    }

    fn advance_word_fill(
        &self,
        proof: &WordFillLoop,
        before: State,
        remaining: u64,
    ) -> Option<(State, u64)> {
        let address = proof.address(&before);
        if address & 3 != 0 {
            return None;
        }
        if self.shared.parallel_ram.get() {
            if self.shared.window_write_pages.borrow().is_none() {
                return None;
            }
            self.shared.sync_code_watch_guard();
            if self.shared.code_watch_guard.load(Ordering::Acquire) != 0 {
                return None;
            }
        }
        let page = self.shared.inline_page(address);
        if page.is_null() || page.addr() & 1 != 0 {
            return None;
        }
        let offset = (address & 4095) as usize;
        let limit = ((4096 - offset) / 4) as u32;
        let advanced = proof.advance(before, remaining, limit)?;
        // A writable inline entry already covers the whole RAM page, has
        // marked it dirty, and excludes watched code and translation tables.
        // The owner's exact window ends before another core or device runs.
        let words = unsafe { page.add(offset).cast::<u32>() };
        let reported = self.reported_span(address, words.cast(), advanced.words * 4)?;
        let value = advanced.value.to_le();
        for index in 0..advanced.words {
            unsafe { words.add(index).write(value) };
        }
        if let Some(canonical) = reported {
            self.shared.note_guest_store(canonical, advanced.words * 4);
        }
        Some((advanced.state, advanced.entries))
    }

    /// While a reservation is live, each store of an accelerated loop reaches
    /// the exclusive domain: one report of the whole span clears the same
    /// reservations as the single stores. `Some(None)` when none is live.
    fn reported_span(&self, address: u32, pointer: *mut u8, bytes: usize) -> Option<Option<u64>> {
        if !self.shared.observe_exclusive_stores.get() {
            return Some(None);
        }
        match self.shared.native_page(address, bytes, Access::Write) {
            Some((_, NativeAccess::Ram(checked, canonical))) if checked == pointer => {
                Some(Some(canonical))
            }
            _ => None,
        }
    }
}
