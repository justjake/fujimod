//! Messages between a device domain and its owner.
use fujimod_emulator_cpu::Clock;
use std::any::Any;

/// The owner's requests to a domain that runs on its processor's thread.
pub(super) enum Request {
    Access {
        at: Clock,
        core: usize,
        pc: u64,
        address: u64,
        size: u8,
        value: Option<u64>,
        published: bool,
    },
    FireDue {
        at: Clock,
    },
    WakeInbound {
        at: Clock,
        source: usize,
    },
    /// Hand the device list to the owner for one board-side operation.
    Detach,
    /// Take the device list back after that operation.
    Attach(Box<dyn Any + Send>),
}

/// What the domain's thread answers with.
pub(super) enum Reply {
    Unit,
    Access(u64, bool),
    Domain(Box<dyn Any + Send>),
}

/// A notice the owner posts without reading a reply.
pub(super) enum Notice {
    QuietReads { address: u64, size: u8, count: u64 },
}
