# App-driven PC AUTO SAVE selection

Enable `camera-sdk` and import `fujimod::camera::selection::{Bridge, Picker,
Page, Responder, Action}`. `Item`, `Limits`, `Page`, `Picker`, and `Action` are
reexports of the wireless selection API. The receiver owns selection and transfer policy.

`Bridge::new(callback)` implements `Picker`. Each `choose` call gives the callback
an owned page snapshot and a single-use `Responder`. Enqueue those in your app's
UI message system and return promptly. When the user acts, call
`responder.respond(Action::Toggle(handle))`, `Next`, `Previous`, `Download`, or
`Done`. The receiver validates the action against its current selection state.
Use the bridge with the same approval, cancellation and progress hooks as automatic import.

```rust
use fujimod::camera::selection::{Bridge, Limits};

let mut picker = Bridge::new(move |page, reply| {
    // Dropping a failed enqueue also drops the reply and cancels the offer.
    let _ = ui_queue.send((page, reply));
});
let outcome = receiver.receive_with_picker(
    &mut destination, approve, &canceled, Limits::default(), &mut picker, progress,
)?;
```

See [receiver behavior](../fuji-wireless/RECEIVER.md#interactive-import) for
the action rules, limits, deadlines and embedded preview option.

A responder can move to another thread. Its reply wakes the awaiting future
through a single-use channel. Dropping the responder makes `choose` return `wireless::Error::Canceled`.
Dropping the `choose` future closes that request's receiver. A subsequent reply
returns `Err(action)` to the app and cannot affect any later page or camera offer.
Each request has its own channel, even if page indexes repeat. Apps should remove
obsolete prompts from their UI when their surrounding receiver task is canceled.

Use `bridge.with_items(callback)` to receive `(camera, page_index, item,
optional_thumbnail)` as the wireless receiver publishes items. Thumbnail bytes
are borrowed only for that callback. Copy them if your UI needs to retain them.
The callback returns `wireless::Result<()>`, so dispatch failures can stop the
receiver. Without it, item notifications are ignored. The page callback still
receives complete item descriptions. Neither callback should block its caller.

`Bridge` and `Responder` debug output contains no camera identity, filenames,
thumbnail data, or callback state. Page snapshots contain the information needed
by the app. The app controls its own logging and retention. The bridge imposes
no `Send` bounds on callbacks and can run with local UI state. Thread safety
follows the concrete callback types.

Synthetic tests cover owned page snapshots, immediate and delayed replies,
responder cancellation, abandoned requests and stale replies across pages and
offers, and independent thumbnail callbacks including errors. No camera is used.
