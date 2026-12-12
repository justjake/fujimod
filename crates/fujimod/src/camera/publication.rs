//! Application callbacks for durable photo-library publication decisions.
use crate::camera::wireless;
use futures_channel::oneshot;
pub use wireless::storage::library::{Decision, Library, Pending, Publisher, Request};

/// A single reply to one publication attempt. Dropping it cancels the wait.
pub struct Responder(oneshot::Sender<Decision>);
impl Responder {
    /// Return the decision if this attempt's waiting future has been dropped.
    /// A late reply cannot acknowledge a later attempt.
    pub fn respond(self, decision: Decision) -> Result<(), Decision> {
        self.0.send(decision)
    }
}
impl std::fmt::Debug for Responder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Responder { .. }")
    }
}

/// Enqueues an owned publication request and single-use responder in an app.
///
/// The callback should return promptly. Reply `Saved` only after the application's
/// photo-library publication succeeds. Reply `NotSaved` only on definite failure. Dropping
/// the responder returns `wireless::Error::Canceled`. Dropping the waiting future
/// closes only its own channel and does not cancel an app's external publication.
/// The surrounding library workflow retains responsibility for pending attempts.
/// No threads, runtime, polling loop, or native photo-library API are created here.
pub struct Bridge<C> {
    callback: C,
}
impl<C: FnMut(Request, Responder)> Bridge<C> {
    pub fn new(callback: C) -> Self {
        Self { callback }
    }
}
impl<C> std::fmt::Debug for Bridge<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Bridge { .. }")
    }
}
impl<C: FnMut(Request, Responder)> Publisher for Bridge<C> {
    async fn publish(&mut self, request: Request) -> wireless::Result<Decision> {
        let (sender, receiver) = oneshot::channel();
        (self.callback)(request, Responder(sender));
        receiver.await.map_err(|_| wireless::Error::Canceled)
    }
}
