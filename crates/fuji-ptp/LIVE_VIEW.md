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

On transports that deliver whole replies, use
`preview_frame_buffered(limits, canceled)` for the same explicit release
workflow. The transport allocates the replies before these limits can be
checked. Configure its own memory limits too. Both frame methods keep
pending stills in the separate capture store accessible through `pending`
and `save`. Reading a frame never deletes. Call `release_preview(&mut frame, canceled)` explicitly
when the objects can be released. Tokens belong to their originating tether and most recent read. Any preview
read invalidates previous tokens when it requests the handle list.
A canceled or invalid request rejected before I/O leaves the token usable. Stop also invalidates
tokens, even if termination fails. Release before another read or stop.
All pending identities are checked before any deletion and each is rechecked
immediately before deletion. Successful releases are removed from the token.
Cancellation or a busy response leaves the remaining objects available for
retry. A changed identity or an invalid handle response revokes the entire
token, even if a later frame has identical metadata. Read a fresh frame
before releasing anything else. If a delete response is lost, reconnect
and inspect the current state before retrying. Identity checks cannot detect reuse with
identical metadata or prevent a camera-side change between check and delete.
Dropping a token performs no I/O. Debug exposes only lengths and counts.

The existing `preview()` retains its eager-release behavior for buffered
transports, now validating all preview-store identities before reading and
rechecking each before deletion. Use `preview_frame` for bounded allocations
and explicit ownership. Cancellation callbacks operate between transactions.
Transport timeouts bound in-flight operations. A canceled streaming transaction
requires session recovery/reconnection according to the PTP transport contract.
Stopping live view and returning camera priority remain explicit tether cleanup.
