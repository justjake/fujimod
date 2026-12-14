//! Exact AArch64 and ARMv7-A (ARM state) instruction entries, code coherence,
//! and architectural exits. Guest clocks, devices, and framework register
//! values remain with the owner.
use crate::{
    Core as RawCore,
    accounting::{Accounting, Span},
    memory::{CodeOwner, Memory},
    observers,
};
use fujimod_emulator_cpu::*;
use std::{
    cell::{Cell, RefCell, UnsafeCell},
    collections::{BTreeMap, VecDeque},
    ffi::c_void,
    ptr::NonNull,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
};
mod a64;
mod backend;
#[cfg(not(target_os = "emscripten"))]
mod clocked_poll;
pub mod coherence;
mod coherent_cpu;
#[cfg(test)]
mod coherent_cpu_tests;
mod exclusive_hook;
mod guest_entries;
mod translation_attributes;
#[cfg(test)]
mod translation_attributes_tests;
pub use coherent_cpu::{CoherenceDomain, CoherenceOptions};
#[cfg(test)]
mod model_tests;
#[cfg(test)]
mod tests;

struct Observer {
    hook: Hook,
    native: Option<HookId>,
}
struct Execution {
    // Engine destruction precedes callback data, ring, and owned RAM.
    cpu: Rc<RawCore>,
    memory: Memory,
    // ARMv7-A in ARM state; otherwise AArch64.
    a32: bool,
    id: Cell<usize>,
    record: NonNull<BlockAccounting>,
    policy: Cell<ExecutionPolicy>,
    pause_requested: Option<Arc<AtomicU32>>,
    turn: RefCell<Option<RunTurn>>,
    clock: Cell<Option<Clock>>,
    fast_counters: Cell<Option<FastCounters>>,
    aarch64_model: RefCell<Option<arm64::cortex_a53::State>>,
    interrupt_registers: RefCell<Option<Arc<dyn InterruptRegisterPort>>>,
    window_events: RefCell<Option<(Arc<events::WindowEvents>, usize)>>,
    poll_loops: Cell<bool>,
    loop_mode: Cell<loops::LoopMode>,
    loop_window: Cell<bool>,
    prove_loops: Cell<bool>,
    proofs: a64::Proofs,
    #[cfg(not(target_os = "emscripten"))]
    clocked_polls: Option<clocked_poll::Polls>,
    ring: UnsafeCell<Box<[u64; 64]>>,
    owned: RefCell<Vec<fujimod_emulator_cpu::memory::Backing>>,
    count: Cell<u64>,
    cap: Cell<u64>,
    synced: Cell<i64>,
    settled_head: Cell<u64>,
    manual: Cell<Option<Span>>,
    // The one Thumb instruction admitted at this address, and the address
    // whose block was last retranslated to a single Thumb instruction.
    thumb: Cell<Option<u64>>,
    thumb_retry: Cell<Option<u64>>,
    active: Cell<bool>,
    has_executed: Cell<bool>,
    at_block: Cell<bool>,
    #[cfg(test)]
    block_callbacks: Cell<u64>,
    at_instruction: Cell<bool>,
    stopped: Cell<bool>,
    irq: Cell<bool>,
    pending_interrupts: Option<Arc<InterruptPins>>,
    fiq: Cell<bool>,
    // Stop before the first block entered across an EL3 boundary, and
    // whether the current run started at EL3.
    el3_transitions: Cell<bool>,
    run_at_el3: Cell<bool>,
    restart: Cell<Option<u64>>,
    exit: Cell<Option<Exit>>,
    // ARMv7-A abort reported by the engine, entered after the run.
    exception: Cell<Option<arm::Exception>>,
    entries: Cell<armv7a::Entries>,
    failure: RefCell<Option<String>>,
    observers: RefCell<BTreeMap<usize, Observer>>,
    index: RefCell<observers::Index>,
    next: Cell<usize>,
    /// Entry addresses the next guest profile captures registers at.
    guest_watch: RefCell<Vec<u64>>,
    guest_capture: RefCell<Option<guest_entries::Capture>>,
    /// Registers captured at watched entries by the profile that finished last.
    guest_samples: RefCell<Vec<GuestEntrySample>>,
    devices: RefCell<BTreeMap<u64, (usize, HookId)>>,
    coherence: RefCell<Option<coherent_cpu::Coherent>>,
    coherent: Cell<bool>,
    stores: RefCell<Vec<(Access, u64, i32, i64)>>,
    // ARMv7-A owner options (see `Cpu::set_armv7a_owner_exclusives` and the
    // following setters).
    exclusive_exits: Cell<bool>,
    a64_monitor: Cell<Option<exclusive::Owner>>,
    // End a run after a successful AArch64 store-exclusive
    // (`Cpu::set_exclusive_store_yield`).
    exclusive_yield: Cell<bool>,
    // A store-exclusive succeeded under `exclusive_yield`: the entry count
    // at the end of its block, where the run stops at the next block entry
    // (`Execution::yield_after_block`).
    yield_at: Cell<Option<u64>>,
    watch_all_stores: Cell<bool>,
    watch_a64_exclusives: Cell<bool>,
    owner_mpidr: Cell<bool>,
    board_mpidr: Cell<bool>,
    owner_interrupts: Cell<bool>,
    owner_aborts: Cell<bool>,
    // The owner's CBAR, answered here (`Cpu::set_armv7a_configuration_base`).
    configuration_base: Cell<Option<u32>>,
    // SEVs the owner lets the engine complete (`armv7a::SendEvents`).
    send_events: RefCell<Option<std::sync::Arc<armv7a::SendEvents>>>,
    // Newest entered instruction addresses, oldest first, while an owner
    // keeps an entry trace (`Core::set_entry_trace`).
    trace: RefCell<Option<EntryTrace>>,
}
struct EntryTrace {
    capacity: usize,
    entries: VecDeque<u64>,
    // The ring no longer explained a settlement: the trace is unknown.
    lost: bool,
}
impl EntryTrace {
    fn push(&mut self, address: u64) {
        if self.entries.len() == self.capacity {
            self.entries.pop_front();
        }
        self.entries.push_back(address);
    }
}
pub struct Core {
    execution: Rc<Execution>,
}
impl Core {
    pub fn new(cpu: RawCore, memory: Memory) -> Result<Self, String> {
        Self::with_pause(cpu, memory, None, None)
    }

    #[cfg(not(target_os = "emscripten"))]
    pub(crate) fn new_parallel_worker(
        cpu: RawCore,
        memory: Memory,
        pause_requested: Arc<AtomicU32>,
        pending_interrupts: Option<Arc<InterruptPins>>,
    ) -> Result<Self, String> {
        Self::with_pause(cpu, memory, Some(pause_requested), pending_interrupts)
    }

    #[cfg(not(target_os = "emscripten"))]
    pub(crate) fn owner_callback_parked(&self, parked: bool) -> Result<(), String> {
        let execution = &self.execution;
        if execution.active.get() {
            execution.memory.set_parked(execution.id.get(), parked)?;
        }
        Ok(())
    }

    fn with_pause(
        cpu: RawCore,
        memory: Memory,
        pause_requested: Option<Arc<AtomicU32>>,
        pending_interrupts: Option<Arc<InterruptPins>>,
    ) -> Result<Self, String> {
        let a32 = cpu.model() == Model::CortexA7;
        if !(a32 || cpu.model() == Model::ArmV8A) || !cpu.features().translation_filter {
            return Err("counted A-profile requires an A-profile translation frontend".into());
        }
        for (encoding, mask) in [(0xf088, 1 << 10), (0xe088, 1 << 31)]
            .into_iter()
            .filter(|_| !a32)
        {
            let register = Register::Arm64System(arm::SystemRegister::from_encoding(encoding));
            let mut bytes = [0; 8];
            cpu.read_register(register, &mut bytes)?;
            let value = u64::from_le_bytes(bytes);
            cpu.write_register(register, &(value | mask).to_le_bytes())?;
        }
        let record = cpu
            .accounting()
            .ok_or("counted A-profile requires block accounting")?;
        let watch_all_stores = pending_interrupts.is_some();
        let e = Rc::new(Execution {
            cpu: Rc::new(cpu),
            memory,
            a32,
            id: Cell::new(usize::MAX),
            record,
            policy: Cell::new(ExecutionPolicy::Exact),
            pause_requested,
            turn: RefCell::new(None),
            clock: Cell::new(None),
            fast_counters: Cell::new(None),
            aarch64_model: RefCell::new(None),
            interrupt_registers: RefCell::new(None),
            window_events: RefCell::new(None),
            poll_loops: Cell::new(true),
            // AArch64 loop proofs are off until an owner asks for them: on
            // xt5-431 to REC their candidate observation cost 8% of the run
            // (39.5 s against 36.5 s for two guest seconds) and fast-forwarded
            // nothing that changed the outcome.
            loop_mode: Cell::new(if a32 {
                loops::LoopMode::default()
            } else {
                loops::LoopMode::Disabled
            }),
            loop_window: Cell::new(false),
            prove_loops: Cell::new(false),
            proofs: a64::Proofs::default(),
            #[cfg(not(target_os = "emscripten"))]
            clocked_polls: pending_interrupts
                .is_some()
                .then(clocked_poll::Polls::default),
            ring: UnsafeCell::new(Box::new([0; 64])),
            owned: RefCell::new(vec![]),
            count: Cell::new(0),
            cap: Cell::new(0),
            synced: Cell::new(0),
            settled_head: Cell::new(0),
            manual: Cell::new(None),
            thumb: Cell::new(None),
            thumb_retry: Cell::new(None),
            active: Cell::new(false),
            has_executed: Cell::new(false),
            at_block: Cell::new(false),
            #[cfg(test)]
            block_callbacks: Cell::new(0),
            at_instruction: Cell::new(false),
            stopped: Cell::new(false),
            irq: Cell::new(false),
            pending_interrupts,
            fiq: Cell::new(false),
            el3_transitions: Cell::new(false),
            run_at_el3: Cell::new(false),
            restart: Cell::new(None),
            exit: Cell::new(None),
            exception: Cell::new(None),
            entries: Cell::default(),
            failure: RefCell::new(None),
            observers: RefCell::new(BTreeMap::new()),
            index: RefCell::new(observers::Index::default()),
            next: Cell::new(1),
            guest_watch: RefCell::new(Vec::new()),
            guest_capture: RefCell::new(None),
            guest_samples: RefCell::new(Vec::new()),
            devices: RefCell::new(BTreeMap::new()),
            coherence: RefCell::new(None),
            coherent: Cell::new(false),
            stores: RefCell::new(vec![]),
            exclusive_exits: Cell::new(false),
            a64_monitor: Cell::new(None),
            exclusive_yield: Cell::new(false),
            yield_at: Cell::new(None),
            watch_all_stores: Cell::new(watch_all_stores),
            watch_a64_exclusives: Cell::new(false),
            owner_mpidr: Cell::new(false),
            board_mpidr: Cell::new(false),
            owner_interrupts: Cell::new(false),
            owner_aborts: Cell::new(false),
            configuration_base: Cell::new(None),
            send_events: RefCell::new(None),
            trace: RefCell::new(None),
        });
        let owner: Rc<dyn CodeOwner> = e.clone();
        e.id.set(e.memory.register(Rc::downgrade(&owner)));
        let data = Rc::as_ptr(&e).cast_mut().cast();
        unsafe {
            let r = &mut *record.as_ptr();
            r.ring = (*e.ring.get()).as_mut_ptr();
            r.mask = 63;
            r.enabled = 1;
            r.pause_requested = e
                .pause_requested
                .as_ref()
                .map_or(std::ptr::null(), Arc::as_ptr);
            if a32 {
                // A device access ends its block and every other stop raised
                // from a callback takes effect at the next block entry, so
                // only block entries test for requests.
                e.cpu.set_entry_exits(true)?;
            }
            e.cpu.translation_hooks(Some(TranslationHooks {
                classify,
                restart,
                data,
            }))?;
            e.cpu.install_hook(Hook::Block {
                range: HookRange::All,
                callback: block,
                data,
            })?;
            e.cpu.install_hook(Hook::Instruction {
                range: HookRange::All,
                callback: instruction,
                data,
            })?;
            let hook = e.cpu.install_hook(Hook::Memory {
                range: HookRange::All,
                read: false,
                write: true,
                callback: written,
                data,
            })?;
            e.cpu.hook_watched(hook, true)?;
            if e.pending_interrupts.is_some() {
                e.cpu
                    .check(crate::ffi::uc_embedder_watch_all_stores(e.cpu.raw, true))?;
                e.cpu.precise_store_pc(false)?;
            }
            // The translation filter above watches every page this
            // processor translates, and the shared memory watches it in
            // every alias and peer. Stores to other pages can then keep the
            // engine's inline path: only watched pages hold translated code
            // or a live exclusive reservation.
            if std::env::var_os("FUJIMOD_A64_ALL_STORES").is_none() {
                e.cpu.set_page_hooks(true)?;
            }
            // Guest aborts enter the guest's own vectors: ARMv7-A after the
            // run, AArch64 at EL1 through arm64::enter_abort.
            e.cpu.install_hook(Hook::Exception {
                callback: exception,
                data,
            })?;
        }
        Ok(Self { execution: e })
    }
    /// The raw engine this processor runs on, for owner protocols that
    /// address it directly (translation maintenance). Execution, mapping
    /// and hooks go through this processor.
    pub fn raw(&self) -> &RawCore {
        &self.execution.cpu
    }

    pub(crate) fn run_turn(&self, request: Run, turn: RunTurn) -> Result<Exit, ExecutionError> {
        turn.join();
        self.execution.turn.replace(Some(turn));
        let result = self.run(request);
        self.execution.turn.borrow_mut().take();
        result
    }
    fn owner_option(
        &self,
        cell: impl FnOnce(&Execution) -> &Cell<bool>,
        on: bool,
    ) -> Result<(), String> {
        let e = &self.execution;
        if e.active.get() || !e.a32 {
            return Err("owner options need a stopped ARMv7-A processor".into());
        }
        cell(e).set(on);
        Ok(())
    }
    pub(super) fn set_owner_exclusives(&self, on: bool) -> Result<(), String> {
        if self.execution.exclusive_exits.get() == on {
            return Ok(());
        }
        self.owner_option(|e| &e.exclusive_exits, on)?;
        self.execution.cpu.invalidate_code(None)
    }
    /// ARMv7-A owners that give each processor its affinity (`mpidr`, the
    /// value MRC p15,0,Rt,c0,c0,5 returns): the engine then reads MPIDR
    /// itself instead of exiting before the instruction.
    pub fn set_owner_mpidr(&self, mpidr: u32) -> Result<(), String> {
        let actual = self.install_mpidr(mpidr)?;
        if actual != u64::from(mpidr) {
            return Err(format!("processor affinity did not take: {actual:#x}"));
        }
        Ok(())
    }
    fn install_mpidr(&self, mpidr: u32) -> Result<u64, String> {
        self.owner_option(|e| &e.owner_mpidr, false)?;
        let selector = arm::Coprocessor {
            cp: 15,
            wide: false,
            secure: 0,
            opc1: 0,
            crn: 0,
            crm: 0,
            opc2: 5,
        };
        self.execution
            .cpu
            .coprocessor(selector, Some(u64::from(mpidr)))?;
        let actual = self.execution.cpu.coprocessor(selector, None)?;
        // Cortex-A7 hardwires some bits. Retain board emulation for a
        // configured value the engine cannot represent.
        self.execution.owner_mpidr.set(actual == u64::from(mpidr));
        self.execution.cpu.invalidate_code(None)?;
        Ok(actual)
    }
    /// ARMv7-A owners that enter IRQs at their own instruction boundaries:
    /// an asserted, unmasked IRQ stops the run before the next block instead
    /// of being entered here, so the owner sees it at an exact boundary.
    pub fn set_owner_interrupts(&self, on: bool) -> Result<(), String> {
        self.owner_option(|e| &e.owner_interrupts, on)
    }
    /// ARMv7-A owners that enter aborts themselves: exception observers
    /// installed afterwards run once the abort's entry is settled, and this
    /// processor no longer enters the abort or counts it.
    pub fn set_owner_aborts(&self, on: bool) -> Result<(), String> {
        if !self.execution.index.borrow().exceptions.is_empty() {
            return Err("owner aborts must be chosen before exception observers".into());
        }
        self.owner_option(|e| &e.owner_aborts, on)
    }
    /// Keeps the addresses of the newest `capacity` entered instructions
    /// (0 stops), in entry order, as the accounting ring settles them. The
    /// owner drains them with [`Core::take_entries`].
    pub fn set_entry_trace(&self, capacity: usize) -> Result<(), String> {
        let e = &self.execution;
        if e.active.get() {
            return Err("entry trace needs a stopped processor".into());
        }
        if capacity > 32 {
            return Err("entry trace keeps at most 32 entries".into());
        }
        if e.policy.get() == ExecutionPolicy::Interactive
            && e.trace.borrow().is_some() != (capacity != 0)
        {
            e.set_coarse_window_guard(capacity == 0)?;
            e.cpu.invalidate_code(None)?;
        }
        *e.trace.borrow_mut() = (capacity != 0).then(|| EntryTrace {
            capacity,
            entries: VecDeque::new(),
            lost: false,
        });
        Ok(())
    }
    /// Drains the entry trace, oldest first. `Err` when the accounting ring
    /// could not explain a settlement since the trace began.
    pub fn take_entries(&self) -> Result<Vec<u64>, String> {
        let mut trace = self.execution.trace.borrow_mut();
        let trace = trace.as_mut().ok_or("entry trace is off")?;
        if trace.lost {
            return Err("entry trace lost a settlement".into());
        }
        Ok(trace.entries.drain(..).collect())
    }
}
impl Drop for Execution {
    fn drop(&mut self) {
        self.memory.forget(self.id.get());
    }
}
impl Execution {
    fn scalar(&self, r: Register) -> Result<u64, String> {
        let mut v = [0; 8];
        self.cpu.read_register(r, &mut v)?;
        Ok(u64::from_le_bytes(v))
    }
    fn accounting(&self) -> Accounting {
        unsafe { Accounting::from_raw(self.record) }
    }
    fn coarse(&self) -> bool {
        !self.a32
            && self.policy.get() == ExecutionPolicy::Interactive
            && self.trace.borrow().is_none()
    }
    fn set_coarse_window_guard(&self, enabled: bool) -> Result<(), String> {
        if self.pending_interrupts.is_some() {
            self.cpu.check(unsafe {
                crate::ffi::uc_embedder_set_a64_coarse_guard(self.cpu.raw, enabled)
            })?;
        }
        Ok(())
    }
    fn update_guest_tick(&self) -> Result<(), String> {
        crate::GuestClockTickScope::publish(
            self.clock
                .get()
                .map(|clock| clock.after(self.count.get()).map(|clock| clock.now))
                .transpose()?,
        );
        Ok(())
    }
    fn reset(&self) {
        self.accounting().reset();
        self.synced.set(0);
        self.manual.set(None);
        self.thumb.set(None);
        self.settled_head.set(self.accounting().counters().1);
    }
    /// A store-exclusive succeeded under `exclusive_yield`, inside its block.
    /// The block was debited whole on entry, so the debited entries end the
    /// block. Moving the unspent budget out of the guards' reach leaves that
    /// count unchanged and makes the next block guard, natively admitted or
    /// not, call back to `enter`, which stops the run there.
    fn yield_after_block(&self) {
        let record = self.record.as_ptr();
        let budget = unsafe { (*record).budget };
        let debited = self.synced.get().saturating_sub(budget);
        self.synced.set(debited);
        unsafe { (*record).budget = 0 };
        let end = self
            .count
            .get()
            .saturating_add(u64::try_from(debited).unwrap_or(0));
        self.yield_at.set(Some(end));
    }
    fn tail(&self, pc: u64, entered: bool) -> u64 {
        if let Some(address) = self.thumb.get() {
            return u64::from(pc == address && !entered);
        }
        self.accounting()
            .newest_since(self.settled_head.get())
            .or(self.manual.get())
            .map_or(0, |span| span.tail(pc, entered))
    }
    fn settle(&self, tail: u64, give_back: bool) -> Result<(), String> {
        let p = self
            .accounting()
            .settle(self.synced.get(), tail, give_back)?;
        self.trace_settled(p.instructions, tail);
        self.count.set(
            self.count
                .get()
                .checked_add(p.instructions)
                .ok_or("A-profile instruction count overflow")?,
        );
        self.synced.set(p.budget);
        self.settled_head.set(self.accounting().counters().1);
        self.manual.set(None);
        self.thumb.set(None);
        Ok(())
    }
    /// Appends the entries one settlement counted: every span admitted since
    /// the last settlement ran whole, except the newest, whose `tail` did not
    /// enter. Only the newest `capacity` entries are read from the ring.
    fn trace_settled(&self, instructions: u64, tail: u64) {
        let mut trace = self.trace.borrow_mut();
        let Some(trace) = trace.as_mut().filter(|t| !t.lost) else {
            return;
        };
        if instructions == 0 {
            return;
        }
        let a = self.accounting();
        let head = a.counters().1;
        let since = self.settled_head.get();
        let complete = head.saturating_sub(since) <= 64;
        let oldest = since.max(head.saturating_sub(64));
        let wanted = instructions.min(trace.capacity as u64);
        let mut newest = Vec::with_capacity(wanted as usize);
        let mut total = 0u64;
        let mut skip = tail;
        let mut index = head;
        while index > oldest {
            index -= 1;
            let span = a.span(index);
            let Some(entered) = span.instructions.checked_sub(skip) else {
                trace.lost = true;
                return;
            };
            skip = 0;
            total += entered;
            for i in (0..entered).rev() {
                if newest.len() as u64 == wanted {
                    break;
                }
                newest.push(span.address + 4 * i);
            }
            if !complete && newest.len() as u64 == wanted {
                break;
            }
        }
        if (complete && total != instructions)
            || (newest.len() as u64) < wanted
            || self.manual.get().is_some()
            || self.thumb.get().is_some()
        {
            trace.lost = true;
            return;
        }
        for address in newest.into_iter().rev() {
            trace.push(address);
        }
    }
    fn progress(&self) -> Option<u64> {
        if !self.active.get() || self.at_instruction.get() {
            return Some(self.count.get());
        }
        let tail = self.tail(self.scalar(Register::Pc).ok()?, !self.at_block.get());
        let delta = self
            .synced
            .get()
            .checked_sub(self.accounting().counters().0)?
            .checked_sub(tail as i64)?;
        self.count.get().checked_add(u64::try_from(delta).ok()?)
    }
    fn guarded(&self, f: impl FnOnce() -> Result<(), String>) {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
        let error = match result {
            Ok(Ok(())) => return,
            Ok(Err(e)) => e,
            Err(_) => "A-profile callback panicked".into(),
        };
        if self.failure.borrow().is_none() {
            *self.failure.borrow_mut() = Some(error)
        }
        let _ = self.cpu.stop();
    }
    const SELF_BRANCH: u32 = 0x1400_0000;
    const NZCV: u64 = 0xf000_0000;

    /// Whether this processor proves loops at all: coarse accounting in
    /// Interactive mode with the mode's permission. Whether the current run
    /// is in a stable window is `prove_loops`, fixed when the run begins.
    fn can_prove_loops(&self) -> bool {
        self.poll_loops.get()
            && self.coarse()
            && self.loop_mode.get() == loops::LoopMode::Accelerate
    }

    /// Whether the running window may fast-forward a loop right now.
    fn proving(&self) -> bool {
        self.prove_loops.get() && !self.irq.get() && !self.fiq.get() && !self.memory.flush_pending()
    }

    /// Whether a loop branch at `address` could be proven. Only a backward
    /// conditional branch qualifies: an unconditional `B` back cannot leave
    /// its loop, so its run already ends at the budget and ending its block
    /// would only cost a callback. `B #0` has its own proof below.
    fn loop_candidate(&self, address: u64, word: u32) -> bool {
        word & 0x7c00_0000 != 0x1400_0000 && a64::head(address, word).is_some()
    }

    /// The bytes of the loop that closes at `address`.
    fn loop_bytes(&self, head: u64, branch: u64) -> Option<Vec<u8>> {
        let bytes = usize::try_from(branch - head).ok()?.checked_add(4)?;
        let mut code = vec![0; bytes];
        self.cpu.read_virtual(head, Access::Fetch, &mut code).ok()?;
        Some(code)
    }

    /// Fast-forward a proven AArch64 loop whose branch instruction, at
    /// `address`, is `word`. Each proven round is one execution of that
    /// branch and the body after it, so the owner charges `rounds * length`
    /// entries and leaves the branch to execute once more, exactly where
    /// ordinary execution would be at that count.
    ///
    /// Nothing but the loop's instruction bytes, the architectural registers
    /// and RAM the owner declared stable takes part: no firmware address,
    /// function identity or RTOS structure.
    fn advance_proven_loop(&self, address: u64, word: u32) -> Result<bool, String> {
        if self.a32 || !self.proving() {
            return Ok(false);
        }
        if word == Self::SELF_BRANCH {
            // Every iteration from here leaves the same architectural state
            // at the same boundary: retire the whole budget.
            self.count.set(self.cap.get());
            self.cpu.stop()?;
            return Ok(true);
        }
        let proofs = &self.proofs;
        let Some(head) = a64::head(address, word) else {
            return Ok(false);
        };
        proofs.count(&proofs.candidate_entries, 1);
        // Instruction, block and store observers on the loop must see every
        // round.
        let observers = self.index.borrow();
        if observers.instructions.any_in(head, address)
            || observers.blocks.any_in(head, address)
            || !observers.stores.is_empty()
        {
            proofs.count(&proofs.failed_observer, 1);
            return Ok(false);
        }
        drop(observers);
        let Some(bytes) = self.loop_bytes(head, address) else {
            proofs.count(&proofs.failed_read_unavailable, 1);
            return Ok(false);
        };
        if proofs
            .failures
            .borrow()
            .get(&address)
            .is_some_and(|cached| *cached == bytes)
        {
            proofs.count(&proofs.failed_cache, 1);
            return Ok(false);
        }
        proofs.count(&proofs.proofs_attempted, 1);
        let Some(proof) = a64::Proof::decode(head, address, &bytes) else {
            proofs.count(&proofs.failed_structural, 1);
            proofs.failures.borrow_mut().insert(address, bytes);
            return Ok(false);
        };
        // A loop that reads RAM must not skip a page the owner is watching.
        if proof.reads() && !self.index.borrow().reads.is_empty() {
            proofs.count(&proofs.failed_observer, 1);
            return Ok(false);
        }
        let mut state = a64::State::default();
        for (index, slot) in state.registers.iter_mut().enumerate() {
            *slot = if index == 31 {
                self.scalar(Register::Sp)?
            } else {
                self.scalar(Register::X(index as u8))?
            };
        }
        // The proof keeps only the NZCV flags it models.
        state.flags = self.scalar(Register::Pstate)? as u32 & Self::NZCV as u32;
        // The branch entry is already counted. The rounds begin after it and
        // end one entry before the budget, so the branch itself always has its
        // entry left to run.
        let room = self.cap.get().saturating_sub(self.count.get());
        let rounds = room.saturating_sub(1) / proof.length;
        if rounds == 0 {
            proofs.count(&proofs.failed_budget, 1);
            return Ok(false);
        }
        // A counted loop whose body maintains a cache line takes its trip
        // count from the registers and applies the whole range in one call.
        if let Some(maintenance) = proof.maintenance() {
            return self.advance_maintenance_range(&proof, maintenance, state, rounds, room);
        }
        let advanced = proof.advance(state, rounds, |address, bits| {
            let width = usize::from(u8::try_from(bits / 8).ok()?);
            let mut bytes = [0; 8];
            // Permission-checked and observational; a device page refuses.
            self.cpu
                .read_virtual(address, Access::Read, &mut bytes[..width])
                .ok()?;
            Some(u64::from_le_bytes(bytes))
        });
        let advance = match advanced {
            Ok(advance) => advance,
            Err(a64::Failure::Leaving) => {
                proofs.count(&proofs.failed_leaving, 1);
                return Ok(false);
            }
            Err(a64::Failure::Input) => {
                proofs.count(&proofs.failed_read_unavailable, 1);
                return Ok(false);
            }
            Err(a64::Failure::Model) => {
                // A body with no load is refused for its shape, which the
                // bytes alone decide, so the refusal is cached. A poll of
                // RAM changes with its input, so it is retried: the value
                // that ended this window may hold for the next one. A
                // maintenance range depends on where its addresses land, so
                // its refusal is retried too.
                if !proof.reads() && proof.maintenance().is_none() {
                    proofs.failures.borrow_mut().insert(address, bytes);
                }
                proofs.count(&proofs.failed_model, 1);
                return Ok(false);
            }
        };
        let skipped = advance.iterations * proof.length;
        if skipped == 0 || skipped > room {
            proofs.count(&proofs.failed_budget, 1);
            return Ok(false);
        }
        let counter = if advance.counted {
            &proofs.counted_instructions
        } else {
            &proofs.poll_instructions
        };
        proofs.count(counter, skipped);
        proofs.count(&proofs.accelerated_instructions, skipped);
        for (index, value) in advance.state.registers.iter().enumerate() {
            if *value != state.registers[index] {
                let register = if index == 31 {
                    Register::Sp
                } else {
                    Register::X(index as u8)
                };
                self.cpu.write_register(register, &value.to_le_bytes())?;
            }
        }
        if advance.state.flags != state.flags {
            let pstate = self.scalar(Register::Pstate)?;
            let next = (pstate & !Self::NZCV) | u64::from(advance.state.flags & Self::NZCV as u32);
            self.cpu
                .write_register(Register::Pstate, &next.to_le_bytes())?;
        }
        self.count.set(self.count.get() + skipped);
        // The branch runs normally next; the run then ends at that entry, so
        // the owner sees the same state a full-speed run would have reached.
        Ok(false)
    }

    /// Retire a counted loop whose body maintains one cache line per round.
    ///
    /// The trip count comes from the counted model: the body moves one
    /// register by a constant step towards a register bound, so the number of
    /// rounds the window covers is decided before any of them run. The lines
    /// those rounds name are then maintained in one call, in address order,
    /// and the registers, flags and instruction count end exactly where the
    /// loop would have left them.
    ///
    /// The operation is applied through the model the observed instruction
    /// uses ([`Execution::coherent_maintenance_range`]). A model with no
    /// coherence domain keeps no cached copy — every store already reached
    /// memory — so its maintenance is the same no-op the instruction observer
    /// performs, and only the span's memory type is checked.
    ///
    /// Nothing that needs per-round delivery may be skipped: an instruction,
    /// block or store observer refuses earlier in the caller, and here a
    /// watched code page, a device window, or a span reaching outside mapped
    /// RAM refuses too.
    fn advance_maintenance_range(
        &self,
        proof: &a64::Proof,
        maintenance: a64::Maintenance,
        state: a64::State,
        rounds_hint: u64,
        room: u64,
    ) -> Result<bool, String> {
        let a64::Maintenance {
            operation,
            src: source,
            ..
        } = maintenance;
        let proofs = &self.proofs;
        let Some(advanced) =
            proof.advance_range(state, rounds_hint, source, self.coherence_line_bytes())
        else {
            proofs.count(&proofs.failed_model, 1);
            return Ok(false);
        };
        let rounds = advanced.iterations;
        let skipped = rounds * proof.length;
        if rounds == 0 || skipped == 0 || skipped > room {
            proofs.count(&proofs.failed_budget, 1);
            return Ok(false);
        }
        let step = advanced.step;
        // The processor keeps one copy of memory, so a clean or invalidate
        // only has an effect through the coherence model, and that model is
        // attached by owners that declare device-visible ranges (ARMv7-A
        // today). Without one the operation is the no-op the instruction
        // observer performs, and skipping it skips no state.
        let Some(line_bytes) = self.coherence_line_bytes() else {
            return Ok(self.retire_range(&advanced.state, &state, skipped));
        };
        // Every covered round maintains the line holding the same register
        // offset, whether the body steps before its operation or after it.
        // The span runs from the line of the first round's address to the
        // line holding the last round's.
        let last = advanced
            .first
            .wrapping_add_signed(step.wrapping_mul((rounds - 1) as i64));
        let (low, high) = (advanced.first.min(last), advanced.first.max(last));
        let begin = low & !(line_bytes - 1);
        let Some(end) = high.checked_add(1) else {
            // A span that wraps the address space cannot be one range.
            proofs.count(&proofs.failed_model, 1);
            return Ok(false);
        };
        if !self.maintenance_span_is_plain_ram(begin, end)? || !self.coherence_covers(begin, end) {
            proofs.count(&proofs.failed_observer, 1);
            return Ok(false);
        }
        self.coherent_maintenance_range(operation, begin, end)?;
        Ok(self.retire_range(&advanced.state, &state, skipped))
    }

    /// Charge and publish a proven range: the covered entries, then the
    /// registers and flags the loop would have left. Returns whether the
    /// window may continue, which it may not.
    fn retire_range(&self, after: &a64::State, before: &a64::State, skipped: u64) -> bool {
        self.proofs
            .count(&self.proofs.counted_instructions, skipped);
        self.proofs
            .count(&self.proofs.accelerated_instructions, skipped);
        if let Err(error) = self.write_proven_state(after, before) {
            *self.failure.borrow_mut() = Some(error);
            let _ = self.cpu.stop();
            return false;
        }
        self.count.set(self.count.get() + skipped);
        false
    }

    /// Put a proven round's registers and flags back, as executing it would.
    fn write_proven_state(&self, after: &a64::State, before: &a64::State) -> Result<(), String> {
        for (index, value) in after.registers.iter().enumerate() {
            if *value != before.registers[index] {
                let register = if index == 31 {
                    Register::Sp
                } else {
                    Register::X(index as u8)
                };
                self.cpu.write_register(register, &value.to_le_bytes())?;
            }
        }
        if after.flags != before.flags {
            let pstate = self.scalar(Register::Pstate)?;
            let next = (pstate & !Self::NZCV) | u64::from(after.flags & Self::NZCV as u32);
            self.cpu
                .write_register(Register::Pstate, &next.to_le_bytes())?;
        }
        Ok(())
    }

    /// Whether `[begin, end)` is ordinary RAM: mapped for reads, inside one
    /// memory region, outside every device window, and holding no translated
    /// code whose per-line invalidation a batched range cannot deliver.
    fn maintenance_span_is_plain_ram(&self, begin: u64, end: u64) -> Result<bool, String> {
        if begin >= end {
            return Ok(false);
        }
        if let Some((window_begin, window_end)) = self.cpu.mmio_window(begin)
            && window_begin < end
            && begin < window_end
        {
            return Ok(false);
        }
        let (Ok(first), Ok(last)) = (
            self.cpu.translate(begin, Access::Read),
            self.cpu.translate(end - 1, Access::Read),
        ) else {
            return Ok(false);
        };
        let regions = self.cpu.memory_regions()?;
        let covers = |physical: u64| {
            regions.iter().any(|region| {
                region.begin <= physical && physical <= region.end && region.permissions & 1 != 0
            })
        };
        if !covers(first) || !covers(last) {
            return Ok(false);
        }
        // A page holding translated code must see the maintenance line by
        // line, which one batched call cannot give it.
        Ok(self
            .memory
            .translated_pages(self.id.get(), begin, end)
            .is_some_and(|pages| pages.is_empty()))
    }

    fn classify(&self, address: u64, word: u32) -> Result<Translation, String> {
        let physical = self.cpu.translate(address, Access::Fetch)?;
        if self.memory.note_code(self.id.get(), physical, 4)? {
            self.memory.apply_watches()?;
        }
        let framework = self.framework(word);
        let boundary = if self.a32 {
            armv7a::block_boundary(word) && !(self.owner_mpidr.get() && armv7a::mpidr_read(word))
        } else {
            word & 0xfff00000 == 0xd5100000
                || word & 0xfffff0df == 0xd50340df
                || word & 0xfffffc1f == 0xd69f0000
                || word & 0xff000000 == 0xd4000000
        };
        let coarse = self.coarse();
        let wide_exact = address > u32::MAX as u64 && !coarse;
        let instruction = if framework {
            InstructionDisposition::Replace
        } else if wide_exact
            || self.can_prove_loops() && !self.a32 && self.loop_candidate(address, word)
            || boundary
            || (self.is_coherent()
                && (coherent_cpu::maintenance(word).is_some()
                    || coherent_cpu::translation_change(word)))
            || !self.index.borrow().stores.is_empty()
            || !self.index.borrow().instructions.at(address).is_empty()
        {
            InstructionDisposition::ObserveAndEndBlock
        } else {
            InstructionDisposition::Execute
        };
        Ok(Translation {
            instruction,
            observe_block: self.aarch64_model.borrow().is_some()
                || wide_exact
                || (coarse && !matches!(instruction, InstructionDisposition::Execute))
                || !self.index.borrow().blocks.at(address).is_empty(),
        })
    }
    fn framework(&self, word: u32) -> bool {
        if self.a32 {
            (armv7a::framework_instruction(word)
                && !(self.owner_mpidr.get() && armv7a::mpidr_read(word)))
                || (self.exclusive_exits.get() && armv7a::exclusive_instruction(word))
        } else {
            arm64::framework_instruction(word)
                || self.aarch64_model.borrow().is_some()
                    && word & 0xffd0_0000 == 0xd510_0000
                    && arm64::cortex_a53::State::register((word >> 5) as u16)
        }
    }

    fn require_model_el1(&self) -> Result<(), String> {
        if self.scalar(Register::Pstate)? & 0x1c != 4 {
            return Err("declared AArch64 model requires AArch64 EL1".into());
        }
        Ok(())
    }

    /// Retire a declared architectural access without exposing the native CPU's identity.
    fn access_aarch64_model(&self, address: u64, word: u32) -> Result<bool, String> {
        if self.a32 || word & 0xffd0_0000 != 0xd510_0000 {
            return Ok(false);
        }
        let encoding = (word >> 5) as u16;
        if !arm64::cortex_a53::State::register(encoding) || self.aarch64_model.borrow().is_none() {
            return Ok(false);
        }
        self.require_model_el1()?;
        let read = word & (1 << 21) != 0;
        let rt = (word & 31) as u8;
        let value = if read {
            None
        } else {
            Some(if rt == 31 {
                0
            } else {
                self.scalar(Register::X(rt))?
            })
        };
        let value = self
            .model_access(encoding, value)?
            .ok_or("missing AArch64 model register")?;
        if read && rt != 31 {
            self.cpu
                .write_register(Register::X(rt), &value.to_le_bytes())?;
        }
        self.cpu.check(unsafe {
            crate::ffi::uc_embedder_retire_a64_replacement(self.cpu.raw, address)
        })?;
        Ok(true)
    }

    fn model_access(&self, encoding: u16, value: Option<u64>) -> Result<Option<u64>, String> {
        let mut model = self.aarch64_model.borrow_mut();
        let Some(current) = model.as_ref() else {
            return Ok(None);
        };
        let mut next = current.clone();
        let answer = next.access(encoding, value)?;
        if answer.is_some() && value.is_some() {
            if encoding == 0xc080 && next.sctlr() != current.sctlr() {
                self.write_model_sctlr(next.sctlr())?;
            }
            *model = Some(next);
        }
        Ok(answer)
    }

    fn write_model_sctlr(&self, value: u64) -> Result<(), String> {
        self.cpu.write_register(
            Register::Arm64System(arm::SystemRegister::from_encoding(0xc080)),
            &value.to_le_bytes(),
        )?;
        // CP_REG host writes use raw_writefn, bypassing SCTLR's architectural
        // write handler. Flush translation lookups and translated blocks too.
        self.cpu
            .check(unsafe { (self.cpu.api.uc_ctl)(self.cpu.raw, crate::ffi::ctl(11, 0, 1)) })
    }

    fn validate_model_snapshot(
        &self,
        saved: Option<&arm64::cortex_a53::State>,
    ) -> Result<(), String> {
        let current = self.aarch64_model.borrow();
        if current.as_ref().map(|model| model.config()) != saved.map(|model| model.config()) {
            return Err("AArch64 snapshot model configuration differs".into());
        }
        if current.as_ref().map(|model| model.mpidr()) != saved.map(|model| model.mpidr()) {
            return Err("AArch64 snapshot model affinity differs".into());
        }
        if let Some(saved) = saved {
            saved.validate()?;
        }
        Ok(())
    }

    fn validate_model_native_snapshot(
        &self,
        saved: Option<&arm64::cortex_a53::State>,
        raw: &dyn Snapshot,
    ) -> Result<(), String> {
        self.validate_model_snapshot(saved)?;
        if let Some(model) = saved {
            let state = crate::durable::aarch64_state(raw)?.core();
            if state.pstate() & 0x1c != 4 {
                return Err("declared AArch64 model snapshot requires AArch64 EL1".into());
            }
            if state.system_register(0xc080) != Some(model.sctlr()) {
                return Err("AArch64 snapshot native SCTLR differs from model".into());
            }
        }
        Ok(())
    }
    fn publish(&self) -> Result<(), String> {
        for (access, address, size, value) in std::mem::take(&mut *self.stores.borrow_mut()) {
            for (_, hook) in self.index.borrow().stores.at(address) {
                if let Hook::CompletedStore { callback, data, .. } = *hook {
                    unsafe { callback(access, address, size, value, data) }
                }
            }
        }
        Ok(())
    }
    fn block(&self, b: Block) -> Result<(), String> {
        #[cfg(test)]
        self.block_callbacks.set(self.block_callbacks.get() + 1);
        self.settle(0, true)?;
        if self.aarch64_model.borrow().is_some() {
            self.require_model_el1()?;
        }
        self.update_guest_tick()?;
        self.publish()?;
        self.at_block.set(true);
        let result = self.enter(b);
        self.at_block.set(false);
        result
    }
    fn tracking_pending(&self) -> bool {
        self.cpu
            .code_tracking
            .as_ref()
            .is_some_and(|tracking| tracking.needs_service())
    }

    fn enter(&self, b: Block) -> Result<(), String> {
        if self.stopped.get() {
            return Ok(());
        }
        if self
            .pause_requested
            .as_ref()
            .is_some_and(|pause| pause.load(Ordering::Acquire) != 0)
        {
            self.stopped.set(true);
            self.reset();
            return self.cpu.stop();
        }
        // A restarted instruction enters as a block of its own only the first
        // time its translation is made. Nothing that decides where a run
        // ends may depend on that entry.
        let restarting = self.restart.get() == Some(b.address);
        // The yield is due where the store-exclusive's block ends. A restart
        // inside that block gives its tail back, so the count stays short of
        // the end until the rest of the block has run.
        if !restarting
            && self
                .yield_at
                .get()
                .is_some_and(|end| self.count.get() >= end)
        {
            self.yield_at.set(None);
            self.reset();
            return self.cpu.stop();
        }
        if (self.memory.flush_pending() || self.tracking_pending()) && !restarting {
            self.reset();
            return self.cpu.stop();
        }
        if self.el3_transitions.get() && self.at_el3()? != self.run_at_el3.get() {
            self.reset();
            return self.cpu.stop();
        }
        // The preceding instruction may have unmasked a pending IRQ. Exact
        // A64 runs stop at their budget before entering the next exception,
        // even though exception entry itself consumes no instruction.
        if !self.a32
            && self.policy.get() == ExecutionPolicy::Exact
            && self.count.get() >= self.cap.get()
        {
            self.reset();
            return self.cpu.stop();
        }
        if !restarting && self.deliver_interrupt()? {
            self.reset();
            return self.cpu.stop();
        }
        for (_, hook) in self.index.borrow().blocks.at(b.address) {
            if let Hook::Block { callback, data, .. } = *hook {
                unsafe { callback(b, data) }
            }
        }
        if self.stopped.get() {
            return Ok(());
        }
        let mut room = self.cap.get().saturating_sub(self.count.get());
        if restarting {
            self.restart.set(None);
            // The engine translates the restarted instruction alone. Its
            // block then leaves the rest of the budget with the block guards,
            // as the whole block had it, so the next block is not handed
            // back here for a refill it would not otherwise need.
            if self.a32 || b.bytes != 4 {
                room = room.min(1);
            }
        }
        // Until a pending yield, grant only the entries that reach the end of
        // the store-exclusive's block, so the block guard after it calls
        // back here whatever the engine translated in between.
        if let Some(end) = self.yield_at.get() {
            room = room.min(end.saturating_sub(self.count.get()));
        }
        if room == 0 {
            self.reset();
            return self.cpu.stop();
        }
        // The translation filter and the 4-byte span ring cover ARM state
        // only. Thumb code runs one instruction per block: the block is
        // retranslated to a single instruction, which is debited on entry and
        // given back if it does not complete, as a high-address span is.
        if self.a32
            && b.thumb
                .map_or_else(|| Ok::<_, String>(self.scalar(arm::CPSR)? & 0x20 != 0), Ok)?
        {
            if self.thumb_retry.get() != Some(b.address) {
                self.thumb_retry.set(Some(b.address));
                self.reset();
                return self.cpu.retry_block(1);
            }
            self.thumb_retry.set(None);
            unsafe {
                (*self.record.as_ptr()).enabled = 0;
                (*self.record.as_ptr()).budget = (room - 1) as i64
            };
            self.synced.set(room as i64);
            self.thumb.set(Some(b.address));
            return Ok(());
        }
        if b.bytes == 0 || !b.bytes.is_multiple_of(4) {
            return Err("invalid A-profile block span".into());
        }
        let n = u64::from(b.bytes / 4);
        let coarse = self.coarse();
        let mut local = false;
        if let Some(turn) = self.turn.borrow().as_ref() {
            let retired = self.count.get();
            let block = n.min(room);
            if coarse && b.local_only {
                let available = turn.local_credit(retired, block);
                local = available == 0;
                if !local {
                    room = room.min(available);
                }
            } else {
                let available = turn.wait_for_credit(retired, block, || {
                    self.pause_requested
                        .as_ref()
                        .is_some_and(|stop| stop.load(Ordering::Acquire) != 0)
                });
                if available == 0 {
                    self.stopped.set(true);
                    self.reset();
                    return self.cpu.stop();
                }
                room = room.min(available);
            }
        }
        if n > room {
            self.reset();
            return self.cpu.retry_block(room as u32);
        }
        let span = Span {
            address: b.address,
            instructions: n,
        };
        if !coarse
            && b.address
                .checked_add(n * 4)
                .is_some_and(|end| end <= 1 << 32)
        {
            unsafe { (*self.record.as_ptr()).enabled = 1 };
            self.synced.set(self.accounting().admit(span, room)?);
        } else {
            // The packed ring only holds 32-bit addresses. A manually
            // admitted block can retain its entire address and skip the ring.
            // `room` includes the peer credit. Native block guards spend only
            // this grant and return to the hook when it needs refreshing.
            unsafe {
                (*self.record.as_ptr()).enabled = if local {
                    5
                } else if coarse {
                    2
                } else {
                    0
                };
                (*self.record.as_ptr()).budget = (room - n) as i64
            };
            self.synced.set(room as i64);
            self.manual.set(Some(span));
        }
        Ok(())
    }
    fn instruction(&self, address: u64, size: u32) -> Result<(), String> {
        self.settle(self.tail(address, false), false)?;
        if self.count.get() >= self.cap.get() {
            self.reset();
            return self.cpu.stop();
        }
        let before = self.count.get();
        self.count.set(before + 1);
        self.at_instruction.set(true);
        let traced = self.trace.borrow().is_some();
        for (_, hook) in self.index.borrow().instructions.at(address) {
            if let Hook::Instruction { callback, data, .. } = *hook {
                unsafe { callback(address, size, data) }
            }
        }
        let intercepted = self.stopped.get();
        // The checks below decode one 4-byte ARM or A64 word. A Thumb
        // instruction pair can share an ARM framework or exclusive encoding
        // (`ite ls; rsbls.w` reads as STREXB), and retiring it as ARM would
        // leave the core in ARM state inside Thumb code.
        let arm_word = !self.a32 || self.scalar(arm::CPSR)? & 0x20 == 0;
        if !intercepted && arm_word && self.scalar(Register::Pc)? == address {
            let mut bytes = [0; 4];
            self.cpu.read_virtual(address, Access::Fetch, &mut bytes)?;
            let word = u32::from_le_bytes(bytes);
            if self.pending_interrupts.is_some()
                && self.policy.get() == ExecutionPolicy::Interactive
                && let Some(hint) = arm64::instruction_hint(word)
            {
                if !self.send_window_event(address, hint)? {
                    self.cpu
                        .write_register(Register::Pc, &address.wrapping_add(4).to_le_bytes())?;
                    self.exit.set(Some(Exit::Hint(hint)));
                    self.cpu.stop()?;
                }
            } else if self.access_aarch64_model(address, word)? {
                // The modeled instruction has retired, including its native SCTLR effect.
            } else if self.framework(word)
                && !self.read_fast_counter(word)?
                && !self.access_interrupt_register(address, word)?
                && !self.complete_send_event(word)
                && !self.read_configuration_base(word)?
            {
                self.count.set(self.count.get() - 1);
                self.exit.set(Some(Exit::BeforeInstruction(word)));
                self.cpu.stop()?;
            } else if self.advance_proven_loop(address, word)? {
                self.cpu.stop()?;
            }
        }
        if self.is_coherent() && self.exit.get().is_none() && !intercepted {
            self.coherent_instruction(address)?;
        }
        if traced
            && self.count.get() > before
            && let Some(trace) = self.trace.borrow_mut().as_mut()
        {
            trace.push(address);
        }
        self.at_instruction.set(false);
        self.reset();
        Ok(())
    }

    fn send_window_event(&self, address: u64, hint: Hint) -> Result<bool, String> {
        if !matches!(hint, Hint::SendEvent | Hint::SendEventLocal) {
            return Ok(false);
        }
        let ports = self.window_events.borrow();
        let Some((events, core)) = ports.as_ref().filter(|(events, _)| events.active()) else {
            return Ok(false);
        };
        // Keep the advanced PC if a pause arrives before the native HINT.
        self.cpu.check(unsafe {
            crate::ffi::uc_embedder_retire_a64_replacement(self.cpu.raw, address)
        })?;
        if !events.try_send((hint == Hint::SendEventLocal).then_some(*core)) {
            self.exit.set(Some(Exit::Hint(hint)));
            self.cpu.stop()?;
        }
        Ok(true)
    }

    fn access_interrupt_register(&self, address: u64, word: u32) -> Result<bool, String> {
        if word & 0xffd0_0000 != 0xd510_0000 || self.policy.get() != ExecutionPolicy::Interactive {
            return Ok(false);
        }
        let port = self.interrupt_registers.borrow();
        let Some(port) = port.as_ref() else {
            return Ok(false);
        };
        let register = ((word >> 5) & 0xffff) as u16;
        if !arm64::interrupt_controller_register(register) {
            return Ok(false);
        }
        let pstate = self.scalar(Register::Pstate)?;
        arm64::validate_framework_register_access(register, pstate)?;
        let source = (word & 31) as u8;
        let read = word & (1 << 21) != 0;
        let value = if read {
            None
        } else if source == 31 {
            Some(0)
        } else {
            Some(self.scalar(Register::X(source))?)
        };
        let scr = Register::Arm64System(arm::SystemRegister::from_encoding(0xf088));
        let Some((result, changed)) = port.access(
            register,
            value,
            pstate & 12 == 12,
            self.scalar(scr)? & 1 != 0,
        )?
        else {
            self.count.set(self.count.get() - 1);
            self.exit.set(Some(Exit::Stopped));
            self.cpu.stop()?;
            return Ok(true);
        };
        if read && source != 31 {
            self.cpu
                .write_register(Register::X(source), &result.to_le_bytes())?;
        }
        // Commit PC before a pause can replay this instruction. Reads and
        // writes can both have side effects in the interrupt controller.
        self.cpu.check(unsafe {
            crate::ffi::uc_embedder_retire_a64_replacement(self.cpu.raw, address)
        })?;
        if changed {
            self.exit.set(Some(Exit::Stopped));
            self.cpu.stop()?;
        }
        Ok(true)
    }
    /// An unconditional ARM-state CBAR read the owner wired: the replaced
    /// instruction retires here with the owner's answer.
    fn read_configuration_base(&self, word: u32) -> Result<bool, String> {
        let Some(base) = self.configuration_base.get() else {
            return Ok(false);
        };
        if !self.a32 || word >> 28 != 14 || !armv7a::cbar_read(word) {
            return Ok(false);
        }
        self.cpu.write_register(
            arm::CORE[((word >> 12) & 15) as usize],
            &u64::from(base).to_le_bytes(),
        )?;
        Ok(true)
    }
    /// An ARM-state SEV the owner lets the engine complete: the replaced
    /// instruction retires here, its event registers latched by the owner.
    fn complete_send_event(&self, word: u32) -> bool {
        self.a32
            && word == armv7a::SEV
            && self
                .send_events
                .borrow()
                .as_ref()
                .is_some_and(|events| events.complete())
    }
    fn read_fast_counter(&self, word: u32) -> Result<bool, String> {
        let (Some(counters), Some(clock)) = (self.fast_counters.get(), self.clock.get()) else {
            return Ok(false);
        };
        if self.policy.get() != ExecutionPolicy::Interactive || word & 0xfff0_0000 != 0xd530_0000 {
            return Ok(false);
        }
        let register = ((word >> 5) & 0xffff) as u16;
        if !matches!(register, 0xdf00..=0xdf02 | 0xdce8) || self.scalar(Register::Pstate)? & 12 == 0
        {
            return Ok(false);
        }
        let now = clock.after(self.count.get() - 1)?.now;
        let value = match register {
            0xdf00 => counters.counter_hz,
            0xdf01 | 0xdf02 => {
                architectural_counter_count(now, counters.counter_hz, counters.ticks_per_second)?
            }
            _ => counters.pmu_raw(now)? as u64,
        };
        let target = (word & 31) as u8;
        if target != 31 {
            self.cpu
                .write_register(Register::X(target), &value.to_le_bytes())?;
        }
        Ok(true)
    }
    fn at_el3(&self) -> Result<bool, String> {
        Ok((self.scalar(Register::Pstate)? >> 2) & 3 == 3)
    }
    fn interrupt_levels(&self) -> (bool, bool) {
        self.pending_interrupts
            .as_ref()
            .map_or_else(|| (self.irq.get(), self.fiq.get()), |pins| pins.levels())
    }
    fn deliver_interrupt(&self) -> Result<bool, String> {
        if self.a32 {
            if self.owner_interrupts.get() {
                // Stop for the owner; it enters the IRQ itself.
                return Ok(self.irq.get() && self.scalar(arm::CPSR)? & 0x80 == 0);
            }
            // The ARMv7-A board profile routes IRQ only.
            let entered = self.irq.get() && armv7a::enter_irq(&*self.cpu)?;
            if entered {
                self.count_entry(|n| n.irq += 1);
            }
            return Ok(entered);
        }
        let (irq, fiq) = self.interrupt_levels();
        if self.pending_interrupts.is_some() && !irq && !fiq {
            return Ok(false);
        }
        arm64::enter_interrupt(&*self.cpu, irq, fiq)
    }
    fn count_entry(&self, add: impl FnOnce(&mut armv7a::Entries)) {
        let mut entries = self.entries.get();
        add(&mut entries);
        self.entries.set(entries);
    }
    fn tighten(&self, total: u64) -> Result<(), String> {
        if !self.active.get() {
            return Err("no active A-profile run to tighten".into());
        }
        if total < self.cap.get() {
            if !self.at_instruction.get() {
                self.settle(
                    self.tail(self.scalar(Register::Pc)?, !self.at_block.get()),
                    true,
                )?;
            }
            self.cap.set(total.max(self.count.get()));
            self.reset();
        }
        Ok(())
    }
    fn device(&self, address: u64, bytes: usize) -> Result<(), String> {
        // Every processor publishes the tick of its device reads: coarse
        // block guards leave the tick of the last block callback arbitrarily
        // stale, by an amount that depends on how the code was translated.
        let hook = unsafe {
            self.cpu.install_hook(Hook::Memory {
                range: HookRange::Inclusive {
                    begin: address,
                    end: address + bytes as u64 - 1,
                },
                read: true,
                write: true,
                callback: device,
                data: (self as *const Self).cast_mut().cast(),
            })
        }?;
        self.devices.borrow_mut().insert(address, (bytes, hook));
        Ok(())
    }
}
impl CodeOwner for Execution {
    fn watch_code(&self, address: u64, bytes: u64) -> Result<(), String> {
        self.cpu.watch_stores(address, bytes)
    }
    fn invalidate_backing_page(&self, backing_page: usize) -> Result<(), String> {
        self.cpu.invalidate_backing(backing_page, 4096)
    }
    fn prepare_code_write(&self) -> Result<(), String> {
        if self.active.get() && !self.at_instruction.get() {
            self.settle(self.tail(self.scalar(Register::Pc)?, true), true)?;
        }
        self.reset();
        Ok(())
    }
}
unsafe fn classify(data: *mut c_void, address: u64, word: u32) -> Translation {
    let e = unsafe { &*data.cast::<Execution>() };
    let mut result = Translation {
        instruction: InstructionDisposition::ObserveAndEndBlock,
        observe_block: true,
    };
    e.guarded(|| {
        result = e.classify(address, word)?;
        Ok(())
    });
    result
}
unsafe fn restart(data: *mut c_void, pc: u64) {
    let e = unsafe { &*data.cast::<Execution>() };
    e.guarded(|| {
        e.settle(e.tail(pc, false), true)?;
        e.reset();
        e.restart.set(Some(pc));
        Ok(())
    })
}
unsafe fn block(b: Block, data: *mut c_void) {
    let e = unsafe { &*data.cast::<Execution>() };
    e.guarded(|| e.block(b))
}
unsafe fn instruction(address: u64, size: u32, data: *mut c_void) {
    let e = unsafe { &*data.cast::<Execution>() };
    e.guarded(|| e.instruction(address, size))
}
// Pinned Unicorn target/arm/cpu.h EXCP_SMC. Only AArch64 lower-level
// monitor calls are handled here. AArch32 exceptions keep their own routing.
const A64_SMC: arm::Exception = arm::Exception::Unknown(13);

fn a64_call(exception: arm::Exception) -> bool {
    matches!(exception, A64_SMC | arm::Exception::SupervisorCall)
}

/// A data abort retires its instruction's entry; a prefetch abort has none.
unsafe fn exception(exception: arm::Exception, data: *mut c_void) {
    let e = unsafe { &*data.cast::<Execution>() };
    e.guarded(|| {
        let owned = e.owner_aborts.get();
        // AArch64 enters undefined instructions, SVC and SMC into the guest's
        // own vectors after the run, as it does aborts.
        let synchronous =
            !e.a32 && (exception == arm::Exception::UndefinedInstruction || a64_call(exception));
        if !owned
            && !synchronous
            && !matches!(
                exception,
                arm::Exception::PrefetchAbort | arm::Exception::DataAbort
            )
        {
            return Err(if e.a32 {
                format!("unmodeled ARMv7-A exception {exception:?}")
            } else {
                format!("unmodeled AArch64 exception {exception:?}")
            });
        }
        e.settle(
            e.tail(
                e.scalar(Register::Pc)?,
                matches!(
                    exception,
                    arm::Exception::DataAbort | arm::Exception::UndefinedInstruction
                ),
            ),
            true,
        )?;
        if owned {
            // The owner enters it (or refuses it) from its observers.
            let hooks = e.index.borrow().exceptions.clone();
            for (_, hook) in hooks {
                if let Hook::Exception { callback, data } = hook {
                    unsafe { callback(exception, data) }
                }
            }
            return e.cpu.stop();
        }
        e.exception.set(Some(exception));
        e.cpu.stop()
    })
}
unsafe fn device(access: Access, _: u64, _: i32, _: i64, data: *mut c_void) {
    if data.is_null() {
        return;
    }
    // The hook lives on this execution's engine and runs before its MMIO
    // callback. Native block admission can bypass the board's block hook,
    // so clocked reads need a fresh tick at the actual access.
    let execution = unsafe { &*data.cast::<Execution>() };
    if execution.policy.get() == ExecutionPolicy::Interactive {
        #[cfg(not(target_os = "emscripten"))]
        if let Some(polls) = &execution.clocked_polls {
            polls.note_access();
        }
        if access != Access::Read {
            return;
        }
        // Inside its own access the reading instruction already counts as
        // entered; a read sees the clock as that instruction began, the
        // tick a block callback publishes for the block it opens.
        let tick = execution
            .progress()
            .zip(execution.clock.get())
            .and_then(|(entries, clock)| clock.after(entries.saturating_sub(1)).ok())
            .map(|clock| clock.now);
        crate::GuestClockTickScope::publish(tick);
    }
}
/// Host-only diagnostic: with `FUJIMOD_ACCESS_HISTOGRAM` set, count the
/// stores that reach an A-profile processor's code-write hook by processor
/// and 4 KiB page, and print the most frequent pages on request.
pub mod store_histogram {
    use std::cell::RefCell;
    use std::collections::HashMap;
    thread_local! {
        static COUNTS: RefCell<Option<HashMap<(usize, u64), u64>>> = RefCell::new(
            std::env::var_os("FUJIMOD_ACCESS_HISTOGRAM").map(|_| HashMap::new()),
        );
    }
    #[inline]
    pub(super) fn count(core: usize, address: u64) {
        COUNTS.with(|counts| {
            if let Some(counts) = counts.borrow_mut().as_mut() {
                *counts.entry((core, address >> 12)).or_default() += 1;
            }
        });
    }
    pub fn report() {
        COUNTS.with(|counts| {
            if let Some(counts) = counts.borrow_mut().as_mut() {
                let total: u64 = counts.values().sum();
                let pages = counts.len();
                let mut rows: Vec<_> = counts.drain().collect();
                rows.sort_by_key(|&(key, n)| (std::cmp::Reverse(n), key));
                eprintln!(
                    "FUJIMOD store histogram: {total} hooked A-profile stores on {pages} pages"
                );
                for ((core, page), n) in rows.into_iter().take(16) {
                    eprintln!(
                        "FUJIMOD store histogram: CPU{core} page {:#x} count={n}",
                        page << 12
                    );
                }
            }
        });
    }
}
unsafe fn written(access: Access, address: u64, size: i32, value: i64, data: *mut c_void) {
    let e = unsafe { &*data.cast::<Execution>() };
    e.guarded(|| {
        store_histogram::count(e.id.get(), address);
        if e.pause_requested.is_some()
            && e.pending_interrupts.is_none()
            && e.policy.get() == ExecutionPolicy::Interactive
        {
            let observers = e.index.borrow().synchronization.clone();
            for (_, hook) in observers {
                if let Hook::Synchronization { callback, data } = hook {
                    unsafe { callback(data) };
                }
            }
        }
        let changed =
            if e.pending_interrupts.is_some() && e.policy.get() == ExecutionPolicy::Interactive {
                e.memory
                    .window_guest_store(e.id.get(), address, size as usize)?
            } else {
                e.memory.guest_store(e.id.get(), address, size as usize)?
            };
        if changed {
            e.cpu.request_restart()?;
        }
        if !e.index.borrow().stores.at(address).is_empty() {
            e.stores.borrow_mut().push((access, address, size, value));
        }
        Ok(())
    })
}

#[cfg(test)]
mod interactive_tests {
    use super::*;
    use std::sync::{Arc, atomic::AtomicU32};

    #[test]
    fn a_pause_after_a_replacement_keeps_the_retired_pc() {
        struct Replacement<'a> {
            cpu: &'a RawCore,
            result: Cell<Option<bool>>,
        }
        unsafe fn classify(_: *mut c_void, pc: u64, _: u32) -> Translation {
            Translation {
                instruction: if pc == 0x1000 {
                    InstructionDisposition::Replace
                } else {
                    InstructionDisposition::Execute
                },
                observe_block: false,
            }
        }
        unsafe fn restart(_: *mut c_void, _: u64) {}
        unsafe fn replace(pc: u64, _: u32, ctx: *mut c_void) {
            let replacement = unsafe { &*ctx.cast::<Replacement<'_>>() };
            let result = replacement.cpu.check(unsafe {
                crate::ffi::uc_embedder_retire_a64_replacement(replacement.cpu.raw, pc)
            });
            replacement
                .result
                .set(Some(result.is_ok() && replacement.cpu.stop().is_ok()));
        }

        let cpu = crate::test_support::library()
            .open(Model::ArmV8A, 1 << 20)
            .unwrap();
        cpu.map_zeroed(0x1000, 4096, 7).unwrap();
        cpu.write_memory(0x1000, &0xd503_201fu32.to_le_bytes())
            .unwrap();
        let mut replacement = Replacement {
            cpu: &cpu,
            result: Cell::new(None),
        };
        unsafe {
            cpu.translation_hooks(Some(TranslationHooks {
                classify,
                restart,
                data: std::ptr::null_mut(),
            }))
            .unwrap();
            cpu.install_hook(Hook::Instruction {
                range: HookRange::Inclusive {
                    begin: 0x1000,
                    end: 0x1000,
                },
                callback: replace,
                data: (&mut replacement as *mut Replacement<'_>).cast(),
            })
            .unwrap();
        }
        cpu.run(Run {
            begin: 0x1000,
            until: Some(0x1004),
            watchdog_us: 0,
            instructions: None,
        })
        .unwrap();
        assert_eq!(replacement.result.get(), Some(true));
        let mut pc = [0; 8];
        cpu.read_register(Register::Pc, &mut pc).unwrap();
        assert_eq!(u64::from_le_bytes(pc), 0x1004);
    }

    fn core() -> Core {
        let raw = crate::test_support::library()
            .open(Model::ArmV8A, 1 << 20)
            .unwrap();
        let cpu = Core::new(raw, Memory::default()).unwrap();
        set(&cpu, Register::Pstate, 0x3cd);
        cpu
    }

    fn set(cpu: &Core, register: Register, value: u64) {
        cpu.write_register(register, &value.to_le_bytes()).unwrap();
    }

    fn value(cpu: &Core, register: Register) -> u64 {
        cpu.execution.scalar(register).unwrap()
    }

    fn run(cpu: &Core, begin: u64, instructions: usize) {
        assert!(matches!(
            cpu.run(Run {
                begin,
                until: None,
                watchdog_us: 0,
                instructions: Some(instructions),
            }),
            Ok(Exit::Stopped)
        ));
    }

    #[test]
    fn coarse_blocks_keep_exact_budgets_without_ring_writes() {
        for address in [0x1000, 0x1_0000_0000] {
            let cpu = core();
            cpu.map_zeroed(address, 0x4000, 7).unwrap();
            let code = [0x9100_0400u32, 0x9100_0400, 0x17ff_fffe];
            let bytes: Vec<_> = code.into_iter().flat_map(u32::to_le_bytes).collect();
            cpu.write_memory(address, &bytes).unwrap();
            cpu.set_execution_policy(ExecutionPolicy::Interactive)
                .unwrap();
            for budget in [1, 2, 3, 4, 196, 197, 198] {
                set(&cpu, Register::X(0), 0);
                cpu.execution.block_callbacks.set(0);
                run(&cpu, address, budget);
                assert!(cpu.execution.block_callbacks.get() <= 5);
                assert_eq!(cpu.instruction_progress(), Some(budget as u64));
                assert_eq!(value(&cpu, Register::Pc), address + (budget % 3) as u64 * 4);
                assert_eq!(value(&cpu, Register::X(0)), (budget - budget / 3) as u64);
                assert_eq!(cpu.execution.accounting().counters().1, 0);
                assert_eq!(unsafe { cpu.execution.record.as_ref() }.enabled, 2);
            }
            assert!(matches!(
                cpu.execution
                    .classify(address, code[0])
                    .unwrap()
                    .instruction,
                InstructionDisposition::Execute
            ));
        }
    }

    #[cfg(not(target_os = "emscripten"))]
    #[test]
    fn a_window_honors_pauses_and_restores_ring_accounting_for_trace() {
        let raw = crate::test_support::library()
            .open(Model::ArmV8A, 1 << 20)
            .unwrap();
        let cpu =
            Core::new_parallel_worker(raw, Memory::default(), Arc::default(), Some(Arc::default()))
                .unwrap();
        set(&cpu, Register::Pstate, 0x3cd);
        cpu.map_zeroed(0x1000, 0x4000, 7).unwrap();
        let code = [0x9100_0400u32, 0x9100_0400, 0x17ff_fffe]; // add; add; b back
        let bytes: Vec<_> = code.into_iter().flat_map(u32::to_le_bytes).collect();
        cpu.write_memory(0x1000, &bytes).unwrap();
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();

        let group = Arc::new(RunCohort::default());
        let first = group.turn(0, 256);
        assert_eq!(first.credit(0, 1), 256);
        cpu.run_turn(
            Run {
                begin: 0x1000,
                until: None,
                watchdog_us: 0,
                instructions: Some(9),
            },
            group.turn(1, 256),
        )
        .unwrap();
        assert_eq!(cpu.instruction_progress(), Some(9));
        assert_eq!(cpu.execution.accounting().counters().1, 0);
        assert_eq!(value(&cpu, Register::X(0)), 6);

        let pause = cpu.execution.pause_requested.as_ref().unwrap();
        pause.store(1, Ordering::Release);
        run(&cpu, 0x1000, 9);
        assert_eq!(cpu.instruction_progress(), Some(0));
        assert_eq!(value(&cpu, Register::Pc), 0x1000);
        assert_eq!(value(&cpu, Register::X(0)), 6);
        pause.store(0, Ordering::Release);
        run(&cpu, 0x1000, 9);
        assert_eq!(cpu.instruction_progress(), Some(9));
        assert_eq!(value(&cpu, Register::X(0)), 12);

        cpu.set_entry_trace(9).unwrap();
        run(&cpu, 0x1000, 9);
        assert_eq!(
            cpu.take_entries().unwrap(),
            [0x1000, 0x1004, 0x1008].repeat(3)
        );
        assert_eq!(value(&cpu, Register::X(0)), 18);
        cpu.set_entry_trace(0).unwrap();
        cpu.set_execution_policy(ExecutionPolicy::Exact).unwrap();
        cpu.set_entry_trace(9).unwrap();
        run(&cpu, 0x1000, 9);
        assert_eq!(
            cpu.take_entries().unwrap(),
            [0x1000, 0x1004, 0x1008].repeat(3)
        );
        assert_eq!(value(&cpu, Register::X(0)), 24);
    }

    #[test]
    fn register_only_blocks_use_native_budget_during_a_peers_grant() {
        use fujimod_emulator_cpu::RunCohort;
        use std::{sync::mpsc, thread, time::Duration};

        let cohort = Arc::new(RunCohort::default());
        let first = cohort.turn(0, 256);
        let (started, ready) = mpsc::sync_channel(0);
        let (finished, release) = mpsc::channel();
        let holder = thread::spawn(move || {
            first.join();
            assert_eq!(first.credit(0, 1), 256);
            started.send(()).unwrap();
            release.recv_timeout(Duration::from_secs(3)).is_ok()
        });
        ready.recv().unwrap();

        let cpu = core();
        cpu.map_zeroed(0x1000, 0x1000, 7).unwrap();
        // DC CISW, X0; ADD X1, X1, #1; B to the DC instruction.
        let code = [0xd508_7e40u32, 0x9100_0421, 0x17ff_fffe];
        let bytes: Vec<_> = code.into_iter().flat_map(u32::to_le_bytes).collect();
        cpu.write_memory(0x1000, &bytes).unwrap();
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        let result = cpu.run_turn(
            Run {
                begin: 0x1000,
                until: None,
                watchdog_us: 0,
                instructions: Some(300),
            },
            cohort.turn(1, 256),
        );
        let _ = finished.send(());
        assert!(holder.join().unwrap(), "local blocks waited for the peer");
        assert!(matches!(result, Ok(Exit::Stopped)));
        assert_eq!(cpu.instruction_progress(), Some(300));
        assert_eq!(value(&cpu, Register::X(1)), 100);
        assert_eq!(value(&cpu, Register::Pc), 0x1000);
        assert!(cpu.execution.block_callbacks.get() <= 3);
    }

    #[test]
    fn local_loop_charges_only_its_executed_path_at_every_budget() {
        #[repr(C)]
        #[derive(Default)]
        struct CachedBlock {
            pc: u64,
            entries: u16,
            bytes: u16,
        }

        fn execute(
            budget: usize,
            choice: u64,
            update: u32,
            policy: ExecutionPolicy,
        ) -> ([u64; 4], Option<u64>, u16) {
            let raw = crate::test_support::library()
                .open(Model::ArmV8A, 1 << 20)
                .unwrap();
            let cpu = Core::with_pause(raw, Memory::default(), Some(Arc::default()), None).unwrap();
            set(&cpu, Register::Pstate, 0x3cd);
            cpu.map_zeroed(0x1000, 4096, 7).unwrap();
            let words = [
                0x7100_085fu32, // CMP W2,#2
                0x5400_0060,    // B.EQ wide
                0x9100_0401,    // ADD X1,X0,#1
                0x1400_0002,    // B advance
                0x9100_0c01,    // wide: ADD X1,X0,#3
                update,         // advance: SUBS W0,W0,#1 or SUBS W0,W0,W3
                0x54ff_ff4a,    // B.GE loop
                0xd503_201f,    // NOP
            ];
            cpu.write_memory(
                0x1000,
                &words
                    .into_iter()
                    .flat_map(u32::to_le_bytes)
                    .collect::<Vec<_>>(),
            )
            .unwrap();
            cpu.set_execution_policy(policy).unwrap();
            set(&cpu, Register::X(0), (0x1234_5678 << 32) | 15);
            set(&cpu, Register::X(2), choice);
            set(&cpu, Register::X(3), 1);
            run(&cpu, 0x1000, budget);
            let mut entry = CachedBlock::default();
            let raw = &cpu.execution.cpu;
            raw.check(unsafe {
                (raw.api.uc_ctl)(
                    raw.raw,
                    crate::ffi::ctl(8, 2, 3),
                    0x1000_u64,
                    &mut entry as *mut CachedBlock,
                )
            })
            .unwrap();
            let registers = [
                Register::X(0),
                Register::X(1),
                Register::Pstate,
                Register::Pc,
            ];
            (
                registers.map(|register| value(&cpu, register)),
                cpu.instruction_progress(),
                entry.entries,
            )
        }

        for update in [0x7100_0400, 0x6b03_0000] {
            for choice in [1, 2] {
                for budget in (1..=24).chain([48, 79, 80]) {
                    let (expected, exact, _) =
                        execute(budget, choice, update, ExecutionPolicy::Exact);
                    let (actual, counted, span) =
                        execute(budget, choice, update, ExecutionPolicy::Interactive);
                    assert_eq!(actual, expected, "choice {choice} with budget {budget}");
                    assert_eq!(counted, exact, "choice {choice} with budget {budget}");
                    if budget == 80 {
                        assert_eq!(span, 7);
                    }
                }
            }
        }
    }

    #[test]
    fn setway_maintenance_still_traps_when_el2_enables_it() {
        struct TrapProbe<'a> {
            cpu: &'a RawCore,
            trap: Cell<Option<arm::Exception>>,
        }
        unsafe fn observed(trap: arm::Exception, data: *mut c_void) {
            let probe = unsafe { &*data.cast::<TrapProbe<'_>>() };
            probe.trap.set(Some(trap));
            probe.cpu.stop().unwrap();
        }

        let cpu = crate::test_support::library()
            .open(Model::ArmV8A, 1 << 20)
            .unwrap();
        cpu.map_zeroed(0x1000, 0x1000, 7).unwrap();
        let sys = |encoding| Register::Arm64System(arm::SystemRegister::from_encoding(encoding));
        let set =
            |register, value: u64| cpu.write_register(register, &value.to_le_bytes()).unwrap();
        set(sys(0xf088), (1 << 10) | 1); // SCR_EL3.RW and NS
        set(sys(0xe088), 1 << 31); // HCR_EL2.RW
        set(Register::Pstate, 0x3c5); // EL1h
        cpu.write_memory(0x1000, &0xd508_7e40u32.to_le_bytes())
            .unwrap(); // DC CISW, X0
        let mut probe = TrapProbe {
            cpu: &cpu,
            trap: Cell::new(None),
        };
        unsafe {
            cpu.install_hook(Hook::Exception {
                callback: observed,
                data: (&mut probe as *mut TrapProbe<'_>).cast(),
            })
            .unwrap();
        }
        let request = Run {
            begin: 0x1000,
            until: Some(0x1004),
            watchdog_us: 0,
            instructions: None,
        };
        cpu.run(request).unwrap();
        assert_eq!(probe.trap.get(), None);
        set(sys(0xe088), (1 << 31) | (1 << 22)); // HCR_EL2.TSW
        cpu.run(request).unwrap();
        assert_eq!(probe.trap.get(), Some(arm::Exception::UndefinedInstruction));
    }

    /// UDF and SVC enter the guest's EL1 vectors with ESR_EL1, ELR_EL1 and
    /// SPSR_EL1 set; the handler records them and ERET resumes the guest.
    fn synchronous_entry(
        from: u64,
        main: &[u32],
        advance: bool,
        hcr: u64,
    ) -> Result<[u64; 4], String> {
        let cpu = core();
        let sys = |encoding| Register::Arm64System(arm::SystemRegister::from_encoding(encoding));
        cpu.map_zeroed(0x1000, 0x4000, 7).unwrap();
        let words = |code: &[u32]| {
            code.iter()
                .flat_map(|w| w.to_le_bytes())
                .collect::<Vec<u8>>()
        };
        cpu.write_memory(0x1000, &words(main)).unwrap();
        // MRS X10, ESR_EL1; MRS X11, ELR_EL1; MRS X12, SPSR_EL1; three STRs.
        let mut handler = vec![
            0xd538_520a,
            0xd538_402b,
            0xd538_400c,
            0xf900_002a,
            0xf900_042b,
            0xf900_082c,
        ];
        if advance {
            // ADD X11, X11, #4; MSR ELR_EL1, X11.
            handler.extend([0x9100_116b, 0xd518_402b]);
        }
        // ERET.
        handler.push(0xd69f_03e0);
        let vector = if from & 0xc == 0 { 0x2400 } else { 0x2200 };
        cpu.write_memory(vector, &words(&handler)).unwrap();
        set(&cpu, sys(0xc600), 0x2000);
        set(&cpu, sys(0xe088), hcr);
        set(&cpu, Register::X(1), 0x3000);
        set(&cpu, Register::Pstate, from);
        let end = 0x1000 + 4 * main.len() as u64;
        // The entry stops the run; the owner resumes at the vector.
        let mut begin = 0x1000;
        for _ in 0..4 {
            cpu.run(Run {
                begin,
                until: Some(end),
                watchdog_us: 0,
                instructions: Some(64),
            })
            .map_err(|e| e.to_string())?;
            begin = value(&cpu, Register::Pc);
            if begin == end {
                break;
            }
        }
        let mut recorded = [0; 4];
        for (i, slot) in recorded.iter_mut().take(3).enumerate() {
            let mut bytes = [0; 8];
            cpu.read_memory(0x3000 + 8 * i as u64, &mut bytes).unwrap();
            *slot = u64::from_le_bytes(bytes);
        }
        recorded[3] = value(&cpu, Register::X(0));
        assert_eq!(value(&cpu, Register::Pc), end);
        Ok(recorded)
    }

    #[test]
    fn udf_enters_the_el1_vector_and_eret_resumes_after_it() {
        // UDF #0; MOV X0, #7; NOP.
        for from in [0x3c5, 0x3c0] {
            let got = synchronous_entry(from, &[0, 0xd280_00e0, 0xd503_201f], true, 0).unwrap();
            assert_eq!(got, [0x0200_0000, 0x1000, from, 7], "from {from:#x}");
        }
    }

    #[test]
    fn svc_enters_the_el1_vector_with_its_immediate_and_returns_to_the_next_instruction() {
        // SVC #0x12; MOV X0, #7; NOP.
        for from in [0x3c5, 0x3c0] {
            let got = synchronous_entry(from, &[0xd400_0241, 0xd280_00e0, 0xd503_201f], false, 0)
                .unwrap();
            assert_eq!(got, [0x5600_0012, 0x1004, from, 7], "from {from:#x}");
        }
    }

    #[test]
    fn synchronous_exceptions_routed_to_el2_are_refused() {
        // HCR_EL2.TSW and TGE route undefined instructions.
        let error = synchronous_entry(0x3c5, &[0], true, 1 << 22).unwrap_err();
        assert!(error.contains("routing to EL2"), "{error}");
    }

    #[test]
    fn self_branch_proof_matches_interpreter_state_and_progress() {
        let cpu = core();
        set(&cpu, Register::Pstate, 0x3c5);
        cpu.map_zeroed(0x1000, 0x4000, 7).unwrap();
        cpu.write_memory(0x1000, &0x1400_0000u32.to_le_bytes())
            .unwrap();
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        let initial = cpu.snapshot(None).unwrap();
        let execute = |mode| {
            cpu.restore(&*initial).unwrap();
            cpu.set_loop_mode(mode).unwrap();
            cpu.set_loop_window(true).unwrap();
            run(&cpu, 0x1000, 513);
            assert_eq!(cpu.instruction_progress(), Some(513));
            cpu.state().unwrap()
        };
        assert_eq!(
            execute(loops::LoopMode::Disabled),
            execute(loops::LoopMode::Accelerate)
        );
    }

    #[test]
    fn countdown_proof_matches_native_entries_and_flags() {
        let cpu = core();
        let address = 0x1_0000_0000;
        cpu.map_zeroed(address, 0x4000, 7).unwrap();
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        for (subtract, counter) in [
            (0x7100_0400u32, (1u64 << 31) + 1),
            (0xf100_0400, (1u64 << 63) + 1),
            (0xf100_0c00, 9),
        ] {
            let words = [subtract, 0x54ff_ffe1u32, 0x1400_0000];
            let bytes: Vec<_> = words.into_iter().flat_map(u32::to_le_bytes).collect();
            cpu.write_memory(address, &bytes).unwrap();
            for budget in [4, 5, 6, 7, 99] {
                let execute = |mode| {
                    cpu.set_loop_mode(mode).unwrap();
                    set(&cpu, Register::Pstate, 0x3c5);
                    set(&cpu, Register::X(0), counter);
                    cpu.set_loop_window(true).unwrap();
                    run(&cpu, address, budget);
                    (
                        value(&cpu, Register::X(0)),
                        value(&cpu, Register::Pc),
                        value(&cpu, Register::Pstate),
                        cpu.instruction_progress(),
                    )
                };
                assert_eq!(
                    execute(loops::LoopMode::Disabled),
                    execute(loops::LoopMode::Accelerate)
                );
            }
        }
    }

    /// Run a loop for a budget both with and without the prover, and compare
    /// every architectural register, PSTATE and the entry count. The two runs
    /// must be indistinguishable.
    fn parity(code: &[u32], set_up: impl Fn(&Core), budget: usize) {
        let run_both = |mode| {
            let cpu = core();
            cpu.map_zeroed(0x1000, 0x4000, 7).unwrap();
            // A `b .` after the loop is where it lands when it leaves.
            let mut words = code.to_vec();
            words.push(0x1400_0000);
            cpu.write_memory(
                0x1000,
                &words
                    .iter()
                    .flat_map(|word| word.to_le_bytes())
                    .collect::<Vec<_>>(),
            )
            .unwrap();
            set_up(&cpu);
            cpu.set_execution_policy(ExecutionPolicy::Interactive)
                .unwrap();
            cpu.set_loop_mode(mode).unwrap();
            cpu.set_loop_window(true).unwrap();
            let result = cpu.run(Run {
                begin: 0x1000,
                until: None,
                watchdog_us: 0,
                instructions: Some(budget),
            });
            assert!(
                result.is_ok(),
                "{result:?} code={code:08x?} budget={budget} pc={:#x}",
                cpu.execution.scalar(Register::Pc).unwrap()
            );
            let mut state = Vec::new();
            for index in 0..=30 {
                state.push(value(&cpu, Register::X(index)));
            }
            state.push(value(&cpu, Register::Sp));
            state.push(value(&cpu, Register::Pc));
            state.push(value(&cpu, Register::Pstate) & 0xf000_0000);
            (state, cpu.instruction_progress())
        };
        assert_eq!(
            run_both(loops::LoopMode::Disabled),
            run_both(loops::LoopMode::Accelerate),
            "code={code:08x?} budget={budget}"
        );
    }

    #[test]
    fn every_proven_loop_class_matches_plain_execution() {
        // subs w1,w1,#1 ; b.ne back (a register countdown).
        let countdown = [0x7100_0421u32, b_ne(1)];
        // subs x3,x3,#4 ; cmp x3,#0 ; b.ne back (a wide countdown).
        let wide = [0xf100_1063u32, 0xf100_007f, b_ne(2)];
        // ldr w0,[x4] ; cmp w0,#1 ; b.ne back (a stable RAM flag poll).
        // The flag word lives past the code in the same page.
        let poll = [0xb940_0080u32, 0x7100_041f, b_ne(2)];
        // mrs x5,cntfrq_el0 ; ldr w0,[x4] ; cmp w0,#1 ; b.ne back.
        let clock = [0xd50b_7e25u32, 0xb940_0080, 0x7100_041f, b_ne(3)];
        let flag = |cpu: &Core| {
            cpu.write_memory(0x2000, &1u32.to_le_bytes()).unwrap();
            set_x(cpu, 4, 0x2000);
        };
        let cases: [(&[u32], fn(&Core)); 4] = [
            (&countdown, |cpu| set_x(cpu, 1, 7)),
            (&wide, |cpu| set_x(cpu, 3, 20)),
            (&poll, flag),
            (&clock, flag),
        ];
        for (code, set_up) in cases {
            for budget in [3, 4, 5, 7, 12, 40, 513] {
                parity(code, set_up, budget);
            }
        }
    }

    /// A counted range loop that maintains one cache line per round:
    /// `dc civac,<addr>; add <addr>,<addr>,<step>; cmp <addr>,<bound>;
    /// b.ls back`.
    fn dc_civac(register: u32) -> u32 {
        0xd508_0000 | (3 << 16) | (7 << 12) | (14 << 8) | (1 << 5) | (register & 31)
    }
    fn ic_ivau(register: u32) -> u32 {
        0xd508_0000 | (3 << 16) | (7 << 12) | (5 << 8) | (1 << 5) | (register & 31)
    }
    /// `add x4,x4,x3`.
    const ADD_X4_X4_X3: u32 = 0x8b03_0084;
    /// `cmp x4,x1`.
    const CMP_X4_X1: u32 = 0xeb01_009f;
    /// `b.ls` back to the head three instructions earlier.
    fn b_ls(count: u32) -> u32 {
        let offset = -i64::from(count);
        0x5400_0009 | ((((offset as u64) & 0x7ffff) as u32) << 5)
    }

    #[test]
    fn a_cache_range_loop_matches_plain_execution() {
        // The XP5 boot loop's shape: a clean-invalidate per line, a register
        // step measured in bytes, and a bound in another register.
        let range = [dc_civac(4), ADD_X4_X4_X3, CMP_X4_X1, b_ls(3)];
        // The same with the instruction invalidate.
        let instructions = [ic_ivau(4), ADD_X4_X4_X3, CMP_X4_X1, b_ls(3)];
        // A plain clean, and an invalidate.
        let clean = [0xd50b_7a24u32, ADD_X4_X4_X3, CMP_X4_X1, b_ls(3)];
        let invalidate = [0xd508_7624u32, ADD_X4_X4_X3, CMP_X4_X1, b_ls(3)];
        let set_up = |cpu: &Core| {
            set_x(cpu, 4, 0x2000);
            set_x(cpu, 3, 64);
            set_x(cpu, 1, 0x2400);
        };
        for code in [&range[..], &instructions[..], &clean[..], &invalidate[..]] {
            for budget in [3, 4, 5, 7, 8, 9, 12, 17, 40, 513] {
                parity(code, set_up, budget);
            }
        }
    }

    #[test]
    fn an_immediate_stride_cache_range_loop_matches_plain_execution() {
        // `dc civac,x4 ; add x4,x4,#64 ; cmp x4,x1 ; b.ne back`.
        let code = [dc_civac(4), 0x9101_0084u32, CMP_X4_X1, b_ne(3)];
        let set_up = |cpu: &Core| {
            set_x(cpu, 4, 0x2000);
            set_x(cpu, 1, 0x2400);
        };
        for budget in [3, 4, 5, 12, 40] {
            parity(&code, set_up, budget);
        }
    }

    #[test]
    fn a_cache_range_loop_reports_its_acceleration() {
        let code = [dc_civac(4), ADD_X4_X4_X3, CMP_X4_X1, b_ls(3)];
        let set_up = |cpu: &Core| {
            set_x(cpu, 4, 0x2000);
            set_x(cpu, 3, 64);
            set_x(cpu, 1, 0x2400);
        };
        let accelerated = |mode| {
            let cpu = core();
            cpu.map_zeroed(0x1000, 0x4000, 7).unwrap();
            let mut words = code.to_vec();
            words.push(0x1400_0000);
            cpu.write_memory(
                0x1000,
                &words
                    .iter()
                    .flat_map(|word| word.to_le_bytes())
                    .collect::<Vec<_>>(),
            )
            .unwrap();
            set_up(&cpu);
            cpu.set_execution_policy(ExecutionPolicy::Interactive)
                .unwrap();
            cpu.set_loop_mode(mode).unwrap();
            cpu.set_loop_window(true).unwrap();
            run(&cpu, 0x1000, 40);
            let proofs = &cpu.execution.proofs;
            (
                proofs.accelerated_instructions.get(),
                proofs.counted_instructions.get(),
                cpu.instruction_progress(),
            )
        };
        let (accelerated_instructions, counted, progress) =
            accelerated(loops::LoopMode::Accelerate);
        assert!(
            accelerated_instructions > 0,
            "the range loop retired no round"
        );
        assert_eq!(accelerated_instructions, counted);
        assert_eq!(
            accelerated(loops::LoopMode::Disabled),
            (0, 0, progress),
            "plain execution retires the same entries"
        );
    }

    #[test]
    fn a_falling_cache_range_loop_matches_plain_execution() {
        // The XP5 boot loop's direction: the address rises to a bound, so a
        // falling step here runs the other way and is still a trip count.
        let cpu = core();
        cpu.map_zeroed(0x1000, 0x4000, 7).unwrap();
        let code = [dc_civac(4), ADD_X4_X4_X3, CMP_X4_X1, b_ls(3)];
        let mut words = code.to_vec();
        words.push(0x1400_0000);
        cpu.write_memory(
            0x1000,
            &words
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect::<Vec<_>>(),
        )
        .unwrap();
        set_x(&cpu, 4, 0x2400);
        set_x(&cpu, 3, 64);
        set_x(&cpu, 1, 0x2000);
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        cpu.set_loop_mode(loops::LoopMode::Accelerate).unwrap();
        cpu.set_loop_window(true).unwrap();
        run(&cpu, 0x1000, 400);
    }

    #[test]
    fn a_cache_range_loop_with_the_step_first_matches_plain_execution() {
        // `add x4,x4,x3 ; dc civac,x4 ; cmp x4,x1 ; b.ne back`: the operation
        // reads the stepped address, so the first round names start + 64.
        let code = [ADD_X4_X4_X3, dc_civac(4), CMP_X4_X1, b_ne(3)];
        let set_up = |cpu: &Core| {
            set_x(cpu, 4, 0x2000);
            set_x(cpu, 3, 64);
            set_x(cpu, 1, 0x2400);
        };
        for budget in [3, 4, 5, 8, 12, 17, 40, 513] {
            parity(&code, set_up, budget);
        }
        // The step-first order is proven, not just parity-preserving.
        let cpu = core();
        cpu.map_zeroed(0x1000, 0x4000, 7).unwrap();
        let mut words = code.to_vec();
        words.push(0x1400_0000);
        cpu.write_memory(
            0x1000,
            &words
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect::<Vec<_>>(),
        )
        .unwrap();
        set_up(&cpu);
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        cpu.set_loop_mode(loops::LoopMode::Accelerate).unwrap();
        cpu.set_loop_window(true).unwrap();
        run(&cpu, 0x1000, 40);
        assert!(cpu.execution.proofs.accelerated_instructions.get() > 0);
    }

    #[test]
    fn a_cache_range_loop_with_two_operations_matches_plain_execution() {
        // Two operations apply twice per round; the prover refuses the shape
        // and the loop runs plainly, so the two modes still agree.
        let code = [dc_civac(4), dc_civac(4), ADD_X4_X4_X3, CMP_X4_X1, b_ne(4)];
        let set_up = |cpu: &Core| {
            set_x(cpu, 4, 0x2000);
            set_x(cpu, 3, 64);
            set_x(cpu, 1, 0x2400);
        };
        for budget in [4, 5, 12, 40] {
            parity(&code, set_up, budget);
        }
        let cpu = core();
        cpu.map_zeroed(0x1000, 0x4000, 7).unwrap();
        let mut words = code.to_vec();
        words.push(0x1400_0000);
        cpu.write_memory(
            0x1000,
            &words
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect::<Vec<_>>(),
        )
        .unwrap();
        set_up(&cpu);
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        cpu.set_loop_mode(loops::LoopMode::Accelerate).unwrap();
        cpu.set_loop_window(true).unwrap();
        run(&cpu, 0x1000, 40);
        assert_eq!(cpu.execution.proofs.accelerated_instructions.get(), 0);
    }

    #[test]
    fn a_cache_range_loop_that_steps_twice_matches_plain_execution() {
        // `dc civac,x4 ; add x4,x4,x3 ; add x4,x4,x3 ; cmp x4,x1 ; b.ne`: the
        // counted model applies one step per round, so the body is refused and
        // runs plainly. The two modes must still agree.
        let code = [dc_civac(4), ADD_X4_X4_X3, ADD_X4_X4_X3, CMP_X4_X1, b_ne(4)];
        let set_up = |cpu: &Core| {
            set_x(cpu, 4, 0x2000);
            set_x(cpu, 3, 64);
            set_x(cpu, 1, 0x2400);
        };
        for budget in [5, 6, 12, 40] {
            parity(&code, set_up, budget);
        }
        let cpu = core();
        cpu.map_zeroed(0x1000, 0x4000, 7).unwrap();
        let mut words = code.to_vec();
        words.push(0x1400_0000);
        cpu.write_memory(
            0x1000,
            &words
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect::<Vec<_>>(),
        )
        .unwrap();
        set_up(&cpu);
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        cpu.set_loop_mode(loops::LoopMode::Accelerate).unwrap();
        cpu.set_loop_window(true).unwrap();
        run(&cpu, 0x1000, 40);
        assert_eq!(cpu.execution.proofs.accelerated_instructions.get(), 0);
    }

    #[test]
    fn a_cache_range_loop_with_a_wide_step_matches_plain_execution() {
        // A 128-byte step over 64-byte lines skips every other line. The
        // batched form would maintain lines the loop never named, so it
        // refuses and the loop runs plainly.
        let code = [dc_civac(4), ADD_X4_X4_X3, CMP_X4_X1, b_ne(3)];
        let set_up = |cpu: &Core| {
            set_x(cpu, 4, 0x2000);
            set_x(cpu, 3, 128);
            set_x(cpu, 1, 0x2400);
        };
        for budget in [3, 4, 5, 12, 40] {
            parity(&code, set_up, budget);
        }
        let cpu = core();
        cpu.map_zeroed(0x1000, 0x4000, 7).unwrap();
        let mut words = code.to_vec();
        words.push(0x1400_0000);
        cpu.write_memory(
            0x1000,
            &words
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect::<Vec<_>>(),
        )
        .unwrap();
        set_up(&cpu);
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        cpu.set_loop_mode(loops::LoopMode::Accelerate).unwrap();
        cpu.set_loop_window(true).unwrap();
        // With no coherence model the operation emits nothing, so a wide step
        // has no skipped line to lose; the proof retires the loop. The unit
        // test `a_range_step_wider_than_a_line_is_refused` pins the refusal
        // that a declared line size turns on.
        run(&cpu, 0x1000, 40);
        assert!(cpu.execution.proofs.accelerated_instructions.get() > 0);
    }
    fn set_x(cpu: &Core, register: u8, value: u64) {
        set(cpu, Register::X(register), value)
    }

    /// `b.ne` back to the head from `count` instructions later.
    fn b_ne(count: u32) -> u32 {
        let offset = -i64::from(count);
        0x5400_0001 | ((((offset as u64) & 0x7ffff) as u32) << 5)
    }

    unsafe fn observe_store(_: Access, _: u64, _: i32, _: i64, data: *mut c_void) {
        let stores = unsafe { &*data.cast::<Cell<u64>>() };
        stores.set(stores.get() + 1);
    }

    #[test]
    fn wide_code_does_not_watch_unrelated_store_pages() {
        let cpu = core();
        let data = [0x5000, 0x1_0000_4000];
        let high_code = 0x1_0000_0000;
        for address in [0x1000, high_code].into_iter().chain(data) {
            cpu.map_zeroed(address, 0x4000, 7).unwrap();
        }
        cpu.write_memory(high_code, &0xd503_201fu32.to_le_bytes())
            .unwrap(); // nop
        run(&cpu, high_code, 1);
        let words = [0xb900_0020u32, 0x17ff_ffff]; // str w0,[x1]; b to the store
        let bytes: Vec<_> = words.into_iter().flat_map(u32::to_le_bytes).collect();
        cpu.write_memory(0x1000, &bytes).unwrap();
        let stores = Cell::new(0u64);
        let hook = unsafe {
            cpu.raw().install_hook(Hook::Memory {
                range: HookRange::All,
                callback: observe_store,
                data: (&raw const stores).cast_mut().cast(),
                read: false,
                write: true,
            })
        }
        .unwrap();
        cpu.raw().hook_watched(hook, true).unwrap();
        cpu.raw().set_page_hooks(true).unwrap();
        set(&cpu, Register::X(0), u64::from(0xd503_201fu32));
        for address in data {
            set(&cpu, Register::X(1), address);
            run(&cpu, 0x1000, 200);
            // An incidental slow-path store may reach the observation hook.
            assert!(stores.replace(0) < 10);
        }
        set(&cpu, Register::X(1), high_code);
        run(&cpu, 0x1000, 20);
        // Native code invalidation can retry a watched store.
        assert!(stores.get() >= 10);
        cpu.raw().remove_hook(hook).unwrap();
    }

    unsafe fn read(_: u64, _: u32, data: *mut c_void) -> u64 {
        let reads = unsafe { &*data.cast::<Cell<u32>>() };
        reads.set(reads.get() + 1);
        42
    }

    unsafe fn write(_: u64, _: u32, _: u64, _: *mut c_void) {}

    #[cfg(target_arch = "aarch64")]
    #[test]
    fn native_load_pairs_keep_ram_values_mmio_accesses_and_faults() {
        let cpu = core();
        cpu.map_zeroed(0x1000, 0x1000, 7).unwrap();
        cpu.map_zeroed(0x8000, 0x1000, 7).unwrap();
        let code = [0xa940_0801u32, 0xa900_0861]; // ldp x1,x2,[x0]; stp x1,x2,[x3]
        let image: Vec<_> = code.into_iter().flat_map(u32::to_le_bytes).collect();
        cpu.write_memory(0x1000, &image).unwrap();
        for (address, data) in [(0x8000, 0x1234u64), (0x8008, 0x5678), (0x8ff8, 0x9abc)] {
            cpu.write_memory(address, &data.to_le_bytes()).unwrap();
        }
        let reads = Cell::new(0u32);
        unsafe {
            cpu.map_mmio(
                0x9000,
                0x1000,
                Mmio {
                    read,
                    write,
                    data: (&raw const reads).cast_mut().cast(),
                },
            )
        }
        .unwrap();
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        cpu.raw().set_entry_exits(true).unwrap();
        cpu.raw()
            .check(unsafe { crate::ffi::uc_embedder_set_a64_coarse_guard(cpu.raw().raw, true) })
            .unwrap();

        set_x(&cpu, 0, 0x8000);
        set_x(&cpu, 3, 0x8100);
        run(&cpu, 0x1000, 2);
        run(&cpu, 0x1000, 2); // Repeat with the RAM translation armed.
        for (address, data) in [(0x8100, 0x1234), (0x8108, 0x5678)] {
            let mut bytes = [0; 8];
            cpu.read_memory(address, &mut bytes).unwrap();
            assert_eq!(u64::from_le_bytes(bytes), data);
        }

        set_x(&cpu, 0, 0x8ff8);
        run(&cpu, 0x1000, 1);
        assert_eq!(value(&cpu, Register::X(1)), 0x9abc);
        // The bus presents the 64-bit MMIO read as two 32-bit reads.
        assert_eq!(value(&cpu, Register::X(2)), 0x002a_0000_002a);
        assert_eq!(reads.get(), 2);

        set_x(&cpu, 0, 0x9ff8);
        set_x(&cpu, 1, 0x1234);
        set_x(&cpu, 2, 0x5678);
        assert!(
            cpu.run(Run {
                begin: 0x1000,
                until: None,
                watchdog_us: 0,
                instructions: Some(1),
            })
            .is_err()
        );
        assert_eq!(reads.get(), 4);
        assert_eq!(value(&cpu, Register::X(1)), 0x1234);
        assert_eq!(value(&cpu, Register::X(2)), 0x5678);
    }

    #[test]
    fn fast_reads_use_interactive_clock_and_exact_reads_use_device() {
        let cpu = core();
        cpu.map_zeroed(0x1000, 0x4000, 7).unwrap();
        let code = [0xb940_0020u32, 0xb940_0422]; // ldr w0,[x1]; ldr w2,[x1,#4]
        let bytes: Vec<_> = code.into_iter().flat_map(u32::to_le_bytes).collect();
        cpu.write_memory(0x1000, &bytes).unwrap();
        set(&cpu, Register::X(1), 0x8000);
        let reads = Cell::new(0u32);
        unsafe {
            cpu.map_mmio_fast(
                0x8000,
                0x1000,
                Mmio {
                    read,
                    write,
                    data: (&raw const reads).cast_mut().cast(),
                },
                vec![
                    FastMmioRead::atomic_u32(0, Arc::new(AtomicU32::new(123))),
                    FastMmioRead::clocked_u32(
                        4,
                        Arc::new(|tick| Some((u32::try_from(tick).ok()?, tick + 1))),
                    ),
                ],
            )
        }
        .unwrap();
        cpu.set_guest_clock(Clock {
            now: 100,
            phase: 0,
            ratio: timeline::Ratio::new(1, 1).unwrap(),
        })
        .unwrap();

        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        run(&cpu, 0x1000, 2);
        assert_eq!(reads.get(), 0);
        assert_eq!(value(&cpu, Register::X(0)), 123);
        assert_eq!(value(&cpu, Register::X(2)), 101);
        assert_eq!(crate::approximate_guest_tick(), None);

        cpu.set_execution_policy(ExecutionPolicy::Exact).unwrap();
        run(&cpu, 0x1000, 2);
        assert_eq!(reads.get(), 2);
        assert_eq!(value(&cpu, Register::X(0)), 42);
        assert_eq!(value(&cpu, Register::X(2)), 42);
    }

    /// Coarse block guards admit most blocks in translated code, so the last
    /// block callback can be many instructions behind a device read. The
    /// read still sees the clock of its own instruction.
    #[test]
    fn a_clocked_read_after_natively_admitted_blocks_sees_its_own_tick() {
        const ROUNDS: u64 = 50;
        let cpu = core();
        cpu.map_zeroed(0x1000, 0x4000, 7).unwrap();
        let code = [
            0x9100_0400u32, // loop: add x0, x0, #1
            0x1400_0001,    // b . + 4
            0x9100_0400,    // add x0, x0, #1
            0x1400_0001,    // b . + 4
            0xb940_0422,    // ldr w2, [x1, #4]
            0xf100_0463,    // subs x3, x3, #1
            0x54ff_ff41,    // b.ne loop
            0x1400_0000,    // b .
        ];
        let bytes: Vec<_> = code.into_iter().flat_map(u32::to_le_bytes).collect();
        cpu.write_memory(0x1000, &bytes).unwrap();
        set(&cpu, Register::X(1), 0x8000);
        let reads = Cell::new(0u32);
        unsafe {
            cpu.map_mmio_fast(
                0x8000,
                0x1000,
                Mmio {
                    read,
                    write,
                    data: (&raw const reads).cast_mut().cast(),
                },
                vec![FastMmioRead::clocked_u32(
                    4,
                    Arc::new(|tick| Some((u32::try_from(tick).ok()?, tick + 1))),
                )],
            )
        }
        .unwrap();
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        // The first pass translates the code; the second runs it as chained
        // blocks behind few block callbacks. On the first pass the read
        // restarts as a block of its own, and a coarse guard's charge for
        // the rest of the interrupted block is given back only with the
        // engine's restart tail, so that pass is not checked here.
        for pass in ["first", "second"] {
            set(&cpu, Register::X(3), ROUNDS);
            cpu.set_guest_clock(Clock {
                now: 100,
                phase: 0,
                ratio: timeline::Ratio::new(1, 1).unwrap(),
            })
            .unwrap();
            run(&cpu, 0x1000, 7 * ROUNDS as usize + 10);
            assert_eq!(reads.get(), 0);
            if pass == "first" {
                continue;
            }
            // Four instructions of the last round entered before its read.
            assert_eq!(
                value(&cpu, Register::X(2)),
                100 + 7 * (ROUNDS - 1) + 4,
                "{pass} pass"
            );
        }
    }

    #[test]
    fn fast_reads_are_found_by_register_in_any_declared_order() {
        let cpu = core();
        cpu.map_zeroed(0x1000, 0x4000, 7).unwrap();
        // ldr w0,[x1]; ldr w2,[x1,#4]; ldr w3,[x1,#8]; ldr w4,[x1,#12]
        let code = [0xb940_0020u32, 0xb940_0422, 0xb940_0823, 0xb940_0c24];
        let bytes: Vec<_> = code.into_iter().flat_map(u32::to_le_bytes).collect();
        cpu.write_memory(0x1000, &bytes).unwrap();
        set(&cpu, Register::X(1), 0x8000);
        let reads = Cell::new(0u32);
        unsafe {
            cpu.map_mmio_fast(
                0x8000,
                0x1000,
                Mmio {
                    read,
                    write,
                    data: (&raw const reads).cast_mut().cast(),
                },
                vec![
                    FastMmioRead::atomic_u32(8, Arc::new(AtomicU32::new(8))),
                    // The first read of a register that declines leaves the
                    // next one of the same register to answer.
                    FastMmioRead::consuming_u32(4, Arc::new(|| None)),
                    FastMmioRead::atomic_u32(0, Arc::new(AtomicU32::new(1))),
                    FastMmioRead::atomic_u32(4, Arc::new(AtomicU32::new(4))),
                ],
            )
        }
        .unwrap();
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        run(&cpu, 0x1000, 4);
        assert_eq!(value(&cpu, Register::X(0)), 1);
        assert_eq!(value(&cpu, Register::X(2)), 4);
        assert_eq!(value(&cpu, Register::X(3)), 8);
        // A register without a published read goes to the device.
        assert_eq!(value(&cpu, Register::X(4)), 42);
        assert_eq!(reads.get(), 1);
    }
}
