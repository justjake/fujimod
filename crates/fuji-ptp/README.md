# Fujifilm PTP

Use this crate on top of a caller-owned `fujimod_ptp::Session`. The mode
selected on the camera determines the available stores and properties.
[Media](MEDIA.md) covers browsing and delivery. [Settings](SETTINGS.md)
describes recipe and native backup operations.

## Camera control

Read `Session::device_info` and pass the controls of interest to
`controls::inspect`. A control missing from the advertised list is unknown.
A descriptor refusal specifically reporting unsupported marks it unsupported.
Read the returned property for its type, current value, writable flag and range
or possible values. `controls::change` refreshes that descriptor and checks
the actual value after a write. Physical dials can constrain exposure controls.
The codes are documented in [libfuji](https://github.com/petabyt/libfuji/blob/master/lib/fujiptp.h)
and [libgphoto2](https://github.com/gphoto/libgphoto2/blob/master/camlibs/ptp2/ptp.h).
The [legacy wireless protocol](https://github.com/hkr/fuji-cam-wifi-tool)
uses relative steps for aperture, shutter and exposure compensation.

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
These workflows have scripted Rust tests. Movie and bulb actions are
model-dependent. In particular the reference X-T5 did not support host bulb.
A successful action response does not establish that a file was recorded.
