# One-shot shutter actions

With `camera-sdk`, `camera::shutter` provides one capture-trigger action over an
already-selected concrete camera link:

- `bluetooth(&mut registered_buttons, pulse_timing)` borrows a
  `RemoteButtons` created from `Registered`. It requires idle buttons, runs the
  caller-timed focus/press/release pulse, and retains registration for return to
  other BLE workflows. It does not switch the camera's still/movie mode.
- `legacy_wifi(&mut shooting, timeout)` borrows a started legacy `Shooting`
  session and requests one still. XApp shooting is not synthesized. The pending
  capture stays owned by `Shooting`; no preview is consumed or file discarded.
- `tether(&mut tether)` borrows an existing USB or negotiated wireless tether,
  rejects already-held buttons, shoots and explicitly attempts button release.
  It leaves host priority, live view and pending files under the caller's control.

Each constructor returns `Action<F>` with `fire(&mut self)`. The generic future
preserves `Send` where the concrete transport allows it, without imposing a Send
requirement on mobile/platform adapters. No public transport abstraction or
source-selection policy is introduced.

```rust,ignore
let mut buttons = bluetooth::remote::RemoteButtons::from_registered(
    registered, std::time::Duration::from_secs(1),
).map_err(|failure| failure.0)?;
let mut action = shutter::bluetooth(&mut buttons, timing)?;
let trigger = action.fire().await;
drop(action); // return the borrow to the caller-owned buttons
// Inspect trigger/error before deciding what the application should do next.
// On interrupted/failed cleanup, explicitly release or disconnect; do not retry.
```

`Triggered` means the underlying trigger workflow acknowledged completion. It is
**not** proof of one exposure, a new object, a saved SD card file, or a durable
host file. Camera mode and drive settings remain caller choices. For tether,
continue through `pending` and `save`/`save_streamed`, and eventually `release`.
After an acknowledged legacy Wi-Fi trigger, drop the action and call
[`shooting.finish_photo(&mut streams.events, max_preview, timeout, canceled)`](../fuji-wireless/REMOTE.md#legacy-still-capture-and-preview)
to receive the preview without a second exposure. Drain
`take_capture_notifications()` before the next shot. Use `capture_photo` to
start a new exposure and receive its preview in a single operation.

`Action` moves to Attempted before polling camera I/O, removes its operation,
and cannot fire again after success, failure or a dropped in-flight `fire`
future. No fallback transport, retry or corrective exposure is attempted.
Creating a new action is a new explicit request, not recovery of the old one.
`Failure` retains concrete cause and cleanup errors with redacted formatting;
`action_may_have_run` is conservative, not a recording/exposure status.

Errors follow the underlying owner: BLE pulse attempts release; tether attempts
`let_go`; Wi-Fi keeps its pending-capture latch. Dropping an in-flight future
cannot perform asynchronous cleanup. After dropping the action, explicitly use
`RemoteButtons::release`, tether `let_go`/`release`, or Wi-Fi `stop`/disconnect as
appropriate. A poisoned transport may require disconnection. Do not release
priority, close streams, or discard pending files merely to enable another shot.

No new wire commands are introduced. Existing concrete implementations cite:
[libfuji BLE shutter](https://github.com/petabyt/libfuji/blob/59034fb7aa26a7a62f9c20e2f5f9442454753c1f/lib/bluetooth.c#L186-L217),
[libgphoto2 tether gestures](https://github.com/gphoto/libgphoto2/blob/29e59e2d03620cb65da0ebde4ea4113a697757ca/camlibs/ptp2/config.c#L3983-L4023),
and the wireless crate's [remote protocol references](../fuji-wireless/GALLERY.md#remote-photography).
Synthetic tests exercise registered BLE pulse/release, dropped futures, failure
cleanup, single-use behavior, legacy capture ownership, XApp rejection, and
preservation of tether image stores. No hardware result is claimed.
