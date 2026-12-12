# Live-view resolution and bounded previews

`Tether::set_live_view_size(LiveViewSize::{Xga,Vga,Qvga})` uses D174 UINT16
codes 1/2/3. Each change checks the descriptor before writing and reads back the result.
A held camera button prevents size changes. Priority is unchanged. See
[libgphoto2's table](https://github.com/gphoto/libgphoto2/blob/29e59e2d03620cb65da0ebde4ea4113a697757ca/camlibs/ptp2/config.c#L3146-L3151)
and [X-T3 confirmation](https://github.com/gphoto/libgphoto2/blob/29e59e2d03620cb65da0ebde4ea4113a697757ca/camlibs/ptp2/library.c#L399).
The [GFX100RF measurements](https://github.com/Junsudo/fuji-ptp-notes/blob/4cb8503f48e9739dda8f1589d1b79a33b1cc9f2c/TETHER.md#5-liveview-and-shooting)
report a frame-rate ceiling independent of size/quality.

After `start_live_view`, `preview_frame(limits, canceled)` uses the existing
Fujifilm tether preview store `0x10000002`. It bounds the handle list and JPEG
payload before allocation, rejects duplicate/wildcard handles and foreign
stores, verifies the selected object's identity after reading, and returns a
`PreviewFrame`. The last listed handle remains the selected frame, matching the
existing API. A handle carries no timestamp.
The SDK checks JPEG boundary markers and reported length. This API does not implement libgphoto2's alternate fixed preview handle.

Reading never deletes. Call `release_preview(&mut frame, canceled)` explicitly
when the objects can be released. Tokens belong to their originating tether and most recent read. Either preview
API invalidates previous tokens on a new read attempt. Stop also invalidates
tokens, even if termination fails. Release before another read or stop.
All pending identities are checked before any deletion and each is rechecked
immediately before deletion. Successful releases are removed from the token.
Cancellation or failure retains remaining release obligations. A failed delete
may have reached the camera. Reconnect and examine the current state before retrying. Identity checks cannot detect reuse with
identical metadata or prevent a camera-side change between check and delete.
Dropping a token performs no I/O. Debug exposes only lengths and counts.

The existing `preview()` retains its eager-release behavior for buffered
transports, now validating all preview-store identities before reading and
rechecking each before deletion. Use `preview_frame` for bounded allocations
and explicit ownership. Cancellation callbacks operate between transactions.
Transport timeouts bound in-flight operations. A canceled streaming transaction
requires session recovery/reconnection according to the PTP transport contract.
Stopping live view and returning camera priority remain explicit tether cleanup.
