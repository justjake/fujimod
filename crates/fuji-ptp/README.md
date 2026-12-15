# Fujifilm PTP

Use this crate on top of a caller-owned `fujimod_ptp::Session`. The mode
selected on the camera determines the available stores and properties.
[Media](MEDIA.md) covers browsing and delivery. [Settings](SETTINGS.md)
describes recipe and native backup operations.

## Camera control

Read `Session::device_info` and use `controls::advertised(&info)` for the
recognized controls in camera order, without additional requests. For example,
to inspect just the focus controls on the active connection:

```rust
use fujimod_fuji_ptp::controls::{self, Group};

let info = session.device_info().await?;
let focus: Vec<_> = controls::advertised(&info)
    .filter(|control| control.group() == Group::Focus)
    .collect();
let observed = controls::inspect(&mut session, &info, &focus).await?;
```

`Control::ALL` lists the whole catalog. Use `Control::resolve(&info, code)`
for a descriptor or a PTP `DevicePropChanged` event from a known body.
`Control::from_code` omits model-dependent codes. Keep the raw code when
the result is `None`. Re-read the descriptor to see what changed.
A control missing from the advertised list is unknown.
Some bodies expose a value even when the descriptor request fails. A refused descriptor leaves support unknown.
Read the returned property for its type, current value, writable flag and range
or possible values. `controls::change` refreshes that descriptor and checks
the actual value after a write. Physical dials can constrain exposure controls.
The codes are documented in [libfuji](https://github.com/petabyt/libfuji/blob/59034fb7aa26a7a62f9c20e2f5f9442454753c1f/lib/fujiptp.h)
and [libgphoto2](https://github.com/gphoto/libgphoto2/blob/29e59e2d03620cb65da0ebde4ea4113a697757ca/camlibs/ptp2/ptp.h).
Live recipe names follow the [live shooting property map](https://github.com/zgrimz/fujifilm-ptp-reference/blob/d78c79b7558169bace8cace483daf6975eb148aa/docs/02-properties.md#live-shooting-properties),
including D029 (Color Chrome) and D104 (monochrome warm/cool). Use
[settings](SETTINGS.md) for per-model value encodings and custom slots.
For legacy wireless aperture, shutter speed and exposure compensation steps,
use [Shooting::step](../fuji-wireless/REMOTE.md).

For a complete inventory in the active mode, use `controls::visit_descriptors`.
It visits each advertised code once, including vendor controls without names.
The visitor receives a typed property, a camera refusal or an opaque payload.
Stop by returning false. Transport failures, busy responses and mismatched
codes stop the walk. Avoid logging descriptor values, which can contain
camera-specific information. Recheck capabilities when priority or mode changes.
After acquiring host priority, call `Tether::inspect` for selected controls or
`Tether::visit_descriptors` for a new inventory on that session.

[Polling selected controls](MONITOR.md) works without camera events. Use
`Tether::poll_controls` while holding host priority. [Battery observations](BATTERY.md)
are available via `Tether::batteries`. The field count of the D36B string
varies by body, so the SDK preserves the values without assigning battery slots.

On GFX100RF 1.12, [the measured SDK setter](https://github.com/Junsudo/fuji-ptp-notes/blob/4cb8503f48e9739dda8f1589d1b79a33b1cc9f2c/TETHER.md#6-exposure-focus-and-the-af-grid)
identifies D028 as the depth-of-field scale. The [tether descriptor](https://github.com/Junsudo/fuji-ptp-notes/blob/4cb8503f48e9739dda8f1589d1b79a33b1cc9f2c/data/gfx100rf_tether_propdesc.tsv)
confirms a writable UINT16 with choices 1 (pixel basis) and 2 (film format
basis). The generic command dial label conflicts with this measurement.
`Tether::set_depth_of_field_scale` and `controls::change` require the measured
model, firmware, advertised operations, tether mode and both enum choices.
The SDK leaves D028 unnamed for other combinations.

For live view, `focus::FocusGrid` maps a point on the displayed image to an AF
cell and clips the selected region to the visible crop. Supply the sensor origin,
cell pitch, direction and current bounds. Remove letterboxing and account for
display rotation before passing normalized coordinates. The
[GFX100RF measurements](https://github.com/Junsudo/fuji-ptp-notes/blob/main/TETHER.md#6-exposure-focus-and-the-af-grid)
illustrate why bounds must follow the current aspect ratio. Use the returned cell together
with a size code from `Tether::focus_area`. On bodies exposing D395,
`set_focus_area` checks all three axes against fresh string ranges, writes
the signed horizontal and vertical positions and size, then checks readback.
The [GFX100RF descriptor table](https://github.com/Junsudo/fuji-ptp-notes/blob/4cb8503f48e9739dda8f1589d1b79a33b1cc9f2c/data/gfx100rf_tether_propdesc.tsv)
records these ranges and [libgphoto2](https://github.com/gphoto/libgphoto2/blob/29e59e2d03620cb65da0ebde4ea4113a697757ca/camlibs/ptp2/config.c#L4158)
writes the focus area as a PTP string. Re-read the grid after changing crops.

`Tether::autofocus` runs a focus cycle without exposing a frame. It selects
the [gesture pair for the model and current focus mode](https://github.com/gphoto/libgphoto2/blob/29e59e2d03620cb65da0ebde4ea4113a697757ca/camlibs/ptp2/config.c#L4034)
only if both gestures are advertised. Manual focus uses instant AF. The X-Pro2
skips status polling and reports `Unconfirmed`. Other models return `Locked`
only on AF status 2. The cycle releases the focus lock before returning,
including after a reported failure or timeout. Use `half_press` instead to
hold focus for a shot. Tests use scripted camera replies.

## Tethered capture

1. Select USB tether shooting, open PTP and call `Tether::usb`. For a
   negotiated wireless tether session use `Tether::wireless`. Host priority
   can disable physical controls. Keep the owner alive through teardown.
2. Choose the recording destination deliberately. In HostOnly mode the
   volatile capture may be the only copy. Use `pending` to find outstanding
   frames before shooting. A full buffer can prevent priority changes.
3. Use `shoot` for one exposure. For a series, provide `sequence` with each
   frame's delay and desired exposure or focus changes, and the expected
   number of files per exposure. Cancellation stops between exposures.
   Settings remain at their final values. Check readback before continuing.
4. Pass each handle to `save`. Its callback must persist the complete
   photograph before returning success. Only then does the SDK release the
   volatile object. On a write failure the frame remains pending.
5. Call `release` on success and failure. It releases the held button, stops
   live view and requests camera priority. If priority is refused, inspect
   pending frames and retry. Dropping a future cannot send USB commands.

`start_live_view`, `preview` and `stop_live_view` use the tether preview
store. Camera Remote Wi-Fi uses independent event and video connections
instead. The shutter sequence and stores follow the public
[X-T5 protocol observations](https://github.com/mikefsq/ptp/blob/main/fuji/capture.go)
and [operating notes](https://github.com/mikefsq/ptp/blob/main/fuji/OPERATION.md).
These workflows have scripted Rust tests. [Movie and bulb actions](TETHER.md) are
model-dependent. In particular the reference X-T5 did not support host bulb.
A successful action response does not establish that a file was recorded.

### Manual focus and exposure diagnostics

`Tether::focus_position` reads signed D171 in native lens units.
`set_focus_position` checks the fresh descriptor, writes at most once and
samples the reported position using the tether's settling delay and poll budget.
Check `reached()` before advancing a focus stack. A mismatch may indicate
motion or lens clamping. The SDK leaves the focus mode unchanged and keeps
the requested and observed values separate.

For [star focus](STAR_FOCUS.md), decode each settled preview to linear
luminance and call `star_focus::measure` on an isolated star. Supply the
reported position with each measurement to `Sweep::observe` to keep the
sharpest valid sample. The analysis itself never moves the lens.

For focus stacks, select manual focus first so half-press does not refocus.
Use `(Control::FocusPosition, Value::I16(target))` in each frame's changes.
Both sequence methods wait for that position and stop before the exposure
if the camera fails to report it. A reported position alone cannot confirm
optical sharpness.

`Tether::histogram` reads a [four-channel live histogram](HISTOGRAM.md)
without changing the current live view state. Use numbered channels until
the color order is established.

### Typed tether controls and release verification

`controls::ShutterMicros` represents Fujifilm tether exposure time as an exact
nonzero 32-bit microsecond count (8,000 means 1/125 s); it rejects fractional
microseconds and overflow. `ApertureHundredths` uses f-number × 100 (280 means
f/2.8), and `CompensationMilliEv` uses signed EV × 1,000. Typed setters for these,
ISO, exposure program, focus mode and drive mode still obtain a fresh property
descriptor, enforce its type/range/enumeration, and read back the write. They do
not round to a nearby advertised speed or override a physical dial.

Priority acquisition and release are read back. Release skips redundant writes
when camera priority is already restored, attempts all cleanup steps, and remains
retryable when a shutter/live-view cleanup fails. It never drains unsaved stills
merely to regain camera priority. A missing descriptor yields unknown support,
not a claim that direct property reads are unavailable.

These units and enum facts follow the public MIT-licensed
[mikefsq/ptp Fujifilm capture implementation](https://github.com/mikefsq/ptp/blob/main/fuji/capture.go)
and [settings implementation](https://github.com/mikefsq/ptp/blob/main/fuji/settings.go).
The [GFX100RF notes](https://github.com/Junsudo/fuji-ptp-notes/blob/main/README.md)
distinguish its live state from the stored-slot cursor and describe physical-dial
constraints. Neither source establishes portable XY focus-coordinate packing;
`Control::FocusPoint` and `Control::FocusArea` therefore retain descriptor-typed
raw values rather than inventing a coordinate conversion. These are synthetic
protocol tests, not new physical-camera qualification.

### Large tethered files

On USB and streaming TCP sessions, use `Tether::save_streamed` for a pending
handle or `sequence_streamed` for new exposures. Open one `CaptureSink` per
file. The callback receives ObjectInfo before GetObject, so it can reject a
filename or size without transferring the file. Write into unpublished storage.
Commit it durably in `finish`, which runs only after the full expected data
phase and an OK camera response. The [USB example](../fujimod/examples/camera_usb.rs)
uses temporary files and refuses to replace an existing destination.

A local write error drains the remaining bytes and response without further
sink calls. A malformed length or interrupted transfer requires reconnection.
A failed write or publication leaves the camera object pending. Both collected
and streamed saves recheck ObjectInfo after publication before deleting a
volatile object. If that check or deletion fails, reconcile the saved file with
the pending queue before retrying. A reused handle with identical metadata
cannot be distinguished by this check.
