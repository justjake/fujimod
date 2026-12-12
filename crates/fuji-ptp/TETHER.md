# Descriptor-qualified recording

`Tether::start_bulb` and `start_movie` now read the current D208 descriptor and
require a writable UINT16 enumeration containing both the opening and closing
gestures. The camera can still refuse a command in its current state. Existing buttons must be released
first. Neither method changes exposure mode, drive mode, ISO, or focus mode.

The bulb path uses `0500` with `000C` to close. In AF-S/AF-C it also requires
`0200` and `0004`, half-presses, waits within the tether polling budget for AF
status 2, then opens. Failed, unknown, or unsupported AF status releases the
half-press without opening. Manual focus omits that AF step. The application
must select a suitable bulb exposure mode on a qualified body beforehand.

`bulb_for(hold, maximum_hold, canceled)` validates the caller's nonzero hold
against its explicit maximum. Cancellation before starting performs no camera
I/O. Once open, cancellation interrupts the timer and closes the exposure.
The result distinguishes cancellation before start, cancellation followed by
release, and normal release. It does not claim a saved image or exact exposure
time. The hold starts after the opening command completes, so camera/USB
latency adds to the actual exposure.

Cancellation leaves in-flight PTP transactions intact. A signal
during opening/AF waits until that bounded sequence finishes and then closes.
Transport deadlines and the AF polling budget remain necessary. Dropping the
future leaves the closing obligation in the `Tether`; explicitly call `let_go`
or `release` on a usable session. A transport poisoned by interruption cannot
be repaired by this helper. An opening error triggers a close attempt. If closing fails, the caller still needs to release. No pending image is deleted.

Movie start retains the existing `0800`/`0080` pair, now checked against the
actual descriptor. Completion only acknowledges the command. Check recording status separately. There is no automatic mode switch or alternative gesture.

## Public evidence

- [libgphoto2 config.c, 29e59e2d03620cb65da0ebde4ea4113a697757ca](https://github.com/gphoto/libgphoto2/blob/29e59e2d03620cb65da0ebde4ea4113a697757ca/camlibs/ptp2/config.c#L3983-L4023)
  names `0500` Bulb On and `000C` Bulb Off and records the working AF→locked→
  bulb→close sequence. This implementation independently composes those wire
  facts using the existing transport and ownership model.
- [mikefsq/ptp capture.go, 0fe3c68516f8c0fe89c963437bbc385d68620b25](https://github.com/mikefsq/ptp/blob/0fe3c68516f8c0fe89c963437bbc385d68620b25/fuji/capture.go)
  defines `0800` movie start and `0080` stop. Its X-T5 bulb attempt explicitly
  failed with both the earlier `0500` attempt and the later `0400` path. The SDK
  no longer sends `0400` as its generic bulb opening command. It uses the
  documented working `0500` sequence only when advertised. No X-T5 support is
  inferred.
- libgphoto2's descriptor comments list `0804` and `0080` for X-T3/X-T4, without
  a movie sequence assigning `0804` that meaning. Enumeration membership alone
  does not establish command semantics. `0804` is not used as a fallback.
- [GFX100RF 1.12 notes, 4cb8503f48e9739dda8f1589d1b79a33b1cc9f2c](https://github.com/Junsudo/fuji-ptp-notes/blob/4cb8503f48e9739dda8f1589d1b79a33b1cc9f2c/TETHER.md#7-movie)
  report movie drive unavailable in PC priority and different SDK-level release
  behavior. Those SDK flags are not treated as PTP gesture bytes.

Scripted tests cover missing/read-only gesture pairs, unknown alternatives,
confirmed/failed/unconfirmed AF, cancellation, failed opening/closing and
recovery after a dropped hold. No hardware verification is claimed.
