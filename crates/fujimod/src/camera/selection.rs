//! Callback-driven PC AUTO SAVE selection for companion applications.
use crate::camera::wireless;
use futures_channel::oneshot;
pub use wireless::selection::{Action, Item, Limits, Page, Picker};

/// One reply to one page request. Dropping it cancels that request.
///
/// This is intentionally not cloneable. A response after the waiting `choose`
/// future was dropped is returned to the caller and cannot affect a later page.
pub struct Responder(oneshot::Sender<Action>);
impl Responder {
    /// Deliver an action, or return it if this particular request is no longer waiting.
    pub fn respond(self, action: Action) -> Result<(), Action> {
        self.0.send(action)
    }
}
impl std::fmt::Debug for Responder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Responder { .. }")
    }
}

/// A [`Picker`] that publishes owned page snapshots to an application's callback.
///
/// The callback should enqueue the snapshot and responder, then return promptly.
/// No executor, worker thread, blocking wait, or native UI is created here.
/// Keep the responder alive until the user chooses, or drop it to cancel.
/// Thumbnail bytes are borrowed only during the separate item callback.
pub struct Bridge<C, I = IgnoreItems> {
    choose: C,
    item: I,
}
/// Default item callback; page snapshots still contain the item descriptions.
pub type IgnoreItems = fn(&str, u32, &Item, Option<&[u8]>) -> wireless::Result<()>;
fn ignore_items(_: &str, _: u32, _: &Item, _: Option<&[u8]>) -> wireless::Result<()> {
    Ok(())
}
impl<C: FnMut(Page, Responder)> Bridge<C> {
    pub fn new(choose: C) -> Self {
        Self {
            choose,
            item: ignore_items,
        }
    }
}
impl<C, I> Bridge<C, I> {
    /// Publish item previews separately. Copy thumbnail bytes in this callback
    /// only if the application needs to retain them after the callback returns.
    pub fn with_items<J>(self, item: J) -> Bridge<C, J>
    where
        J: FnMut(&str, u32, &Item, Option<&[u8]>) -> wireless::Result<()>,
    {
        Bridge {
            choose: self.choose,
            item,
        }
    }
}
impl<C, I> std::fmt::Debug for Bridge<C, I> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Bridge { .. }")
    }
}
impl<C, I> Picker for Bridge<C, I>
where
    C: FnMut(Page, Responder),
    I: FnMut(&str, u32, &Item, Option<&[u8]>) -> wireless::Result<()>,
{
    fn item(
        &mut self,
        camera: &str,
        page: u32,
        item: &Item,
        thumbnail: Option<&[u8]>,
    ) -> wireless::Result<()> {
        (self.item)(camera, page, item, thumbnail)
    }
    async fn choose(&mut self, page: &Page) -> wireless::Result<Action> {
        let (sender, receiver) = oneshot::channel();
        (self.choose)(page.clone(), Responder(sender));
        receiver.await.map_err(|_| wireless::Error::Canceled)
    }
}
