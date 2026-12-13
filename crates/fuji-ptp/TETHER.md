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

`Tether::release` attempts button release, preview shutdown and camera
priority restoration in order. A `ReleaseError` keeps the PTP error from
each failed step in `shutter`, `preview` and `priority`. Inspect all three
before deciding how to recover. A successful priority change alone does
not confirm that the shutter closed. On an interrupted transaction, reconnect
and inspect camera state before requesting another action.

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

A camera refusal of OpenCapture leaves live view off. The caller can retry
or release without terminating a preview it never acquired. An interrupted
start or stop leaves the preview state unresolved, as does a refused stop.
Until a stop succeeds, the tether rejects starts and preview reads. Release
attempts cleanup and reports an unresolved shutdown in `ReleaseError.preview`.
An unfinished PTP transaction requires reconnection.

## Tethered file delivery

Both sequence methods require an empty volatile store. They check again
before subsequent exposures and after an initial delay or control change.
A late file stops the sequence before another shot. Inspect the pending
queue and save its files separately. PTP handles alone cannot prove which
exposure produced a file arriving after the last check.

If cancellation arrives during autofocus, the sequence releases its half
press before firing and returns the number of completed exposures. A
refused release returns an error. Call `release` to retry cleanup.

A cancellation request during delivery takes effect after the current
exposure's expected files have been saved. For RAW+JPEG, pass two files
per frame. Each file is published and released independently. If a second
file fails to publish, the first can already be durable and deleted from
the camera. The streamed receiver drains the failed file's data and
response after a local write error. It leaves that file on the camera and
does not trigger another exposure. Call `release` even after an error.

If a streamed file's declared payload length differs from `ObjectInfo`,
the destination receives no bytes. The SDK drains the data and response
for shorter lengths and up to 64 KiB of excess. A successful drain allows
`release` on the same session. Larger excesses, unknown USB lengths and
interrupted drains require reconnection. No mismatch triggers publication,
deletion or an automatic retry.

## Returning camera priority

Starting `release` ends shooting and settings changes on that tether.
If the camera refuses the priority change while files are pending, use
`pending` and `save` or `save_streamed` before retrying `release`. Once
camera priority is confirmed, retries only close outstanding buttons or
previews. They cannot take priority back from a later host.

Both USB and wireless tether sessions return control to the camera even
when they began in host priority. A failed acquisition readback only
triggers a restoration write if a fresh read confirms host priority.
If a priority transaction is interrupted, reconnect and inspect the
current state before taking further action.

## Destination-paced capture

Use `capture_paced` for repeated, individually triggered exposures when a
destination queue has limited capacity. Specify a positive frame limit and
the expected number of files per exposure. The method keeps one frame and
at most one reservation in memory. It uses the existing tether controls
and leaves the camera's drive and file settings alone.

The `reserve(index)` callback must **never block**. Reserve enough space
for the entire exposure, including both files for RAW+JPEG. Return
`Ok(None)` when full. The SDK waits `Timing.poll` between checks, up to
`Timing.attempts` per frame. Exhaustion returns `Backpressure` without
pressing the shutter. A reservation is passed by mutable reference to
`open` for each file. Release unused capacity in its destructor. A sink
must finish durable publication before returning success.

Cancellation during delivery drains the current exposure. On failure,
`PacedFailure` reports completed exposures, published files and confirmed
camera deletions separately. If the counts differ, reconcile the durable
receipts with pending objects before any retry. A lost reply may mean the
camera already completed a deletion. Reconnect after an interrupted PTP
transaction. No file or shutter command is replayed automatically.

The tether remains with the caller. Inspect any pending files and call
`release` when finished, including after cancellation or error. A dropped
future releases the local reservation but cannot send camera commands.
