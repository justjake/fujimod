//! A device domain that runs on the thread that executes its processor.
//!
//! The processor backend owns the channel to that thread; the execution owner
//! supplies the domain itself. Everything here is expressed in physical
//! addresses, guest entries and opaque requests so the device models stay out
//! of the backend crates.
use crate::{Clock, Cpu, Exit, FastMmioRead, MProfileAction, MProfileObservation};
use std::any::Any;

/// Where a domain on a processor thread places its clock.
#[derive(Clone, Copy, Debug)]
pub struct DomainAnchor {
    /// The processor's own guest clock.
    pub clock: Clock,
    /// Processor entries at that clock.
    pub entries: u64,
    /// Whether the owner allows published reads at the domain's current time.
    pub published: bool,
    /// How this turn handles a processor waiting for an interrupt.
    pub wait: DomainWait,
}

#[derive(Clone, Copy, Debug)]
pub enum DomainWait {
    /// Return control to the board at WFI.
    Yield,
    /// Service local deadlines within the turn's budget, starting at `asleep`.
    Advance { asleep: bool },
}

pub enum DomainWake {
    Ready,
    Deadline(Option<u64>),
    /// Stop at this position so the owner can publish shared effects.
    Publish,
}

/// One mapped peripheral page that a domain serves from the processor thread.
pub struct DomainWindow {
    /// The address the processor accesses.
    pub address: u64,
    /// The physical address of the same byte.
    pub physical: u64,
    pub bytes: u64,
    /// Published reads declared for this mapping, relative to its physical base.
    pub published: Vec<FastMmioRead>,
}

/// One access the processor made to a domain window.
pub struct DomainAccess {
    /// The domain's guest time for this access.
    pub at: Clock,
    pub core: usize,
    pub pc: u64,
    pub address: u64,
    pub size: u8,
    /// None reads; some value writes.
    pub value: Option<u64>,
    /// Whether the owner's policy allows a published read at this time.
    pub published: bool,
}

/// What the domain accumulated since the owner last looked.
#[derive(Default)]
pub struct DomainReport {
    /// Board effects the owner applies at its next synchronization.
    pub effects: Vec<Box<dyn Any + Send>>,
    /// Devices whose change wakes a device on another bus.
    pub wakes: Vec<usize>,
    /// The domain's next queued event as a time and token pair.
    pub next_event: Option<(u64, u64)>,
    /// The domain's guest time after the last service.
    pub now: u64,
    /// Physical RAM ranges the domain thread wrote. The code tracker already
    /// saw them; the owner applies page and cache notifications.
    pub written: Vec<(u64, usize)>,
}

/// A device domain serviced on the processor thread that owns it.
///
/// Requests and effects are opaque boxes because the device models live above
/// this crate; the execution owner defines both ends.
pub trait DomainService: Send {
    /// Whether the domain owns this physical access.
    fn owns(&self, address: u64, size: u8) -> bool;
    /// Move the domain's clock to the given time and fire every due event.
    fn advance(&mut self, at: Clock) -> Result<(), String>;
    /// Service local clocks at a waiting processor's position and report its
    /// next possible wake or an effect that needs the board owner.
    fn check_wait(&mut self, at: Clock) -> Result<DomainWake, String>;
    /// Serve one access. Reads return the device word; writes return zero.
    fn access(&mut self, cpu: &dyn Cpu, access: DomainAccess) -> Result<u64, String>;
    /// Settle the local architectural controller and bound the next native
    /// batch by the first deadline on this thread.
    fn prepare_batch(&mut self, cpu: &dyn Cpu, at: Clock, cap: u64) -> Result<(u64, u64), String>;
    /// Handle an architectural observation on the processor thread.
    fn observe(
        &mut self,
        cpu: &dyn Cpu,
        at: Clock,
        observation: MProfileObservation,
    ) -> Result<MProfileAction, String>;
    /// Apply local architectural exits and report a processor wait.
    fn finish_batch(&mut self, cpu: &dyn Cpu, exit: Exit) -> Result<Exit, String>;
    /// Invalidate reservations for a guest store when the owner only needs
    /// the store observer to maintain the exclusive monitors.
    fn note_store(&mut self, address: u64, size: usize) -> Result<(), String>;
    /// Take the effects, wakes and position accumulated so far.
    fn report(&mut self) -> DomainReport;
    /// Run one owner request and return its reply.
    fn request(&mut self, request: Box<dyn Any + Send>) -> Result<Box<dyn Any + Send>, String>;
    /// Apply an owner notice that has no reply.
    fn notice(&mut self, notice: Box<dyn Any + Send>) -> Result<(), String>;
}
