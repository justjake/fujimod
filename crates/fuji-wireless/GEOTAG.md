# Legacy Wi-Fi location writes

`geotag::LegacyLocation` encodes the legacy Camera Remote D500 string.
`geotag::write` is an explicit, single `SetDevicePropValue(0xD500)` call on an
already prepared session. It accepts `Profile::Legacy` or `LegacyRemote` and
rejects `XApp` before I/O. It does not probe, change modes, retry, schedule
updates, change socket options or interact with PC AUTO SAVE.

```rust,ignore
let location = geotag::LegacyLocation::from_degrees(
    latitude, longitude, "2024:02:29 12:34:56.789",
)?;
geotag::write(&mut session, gallery::Profile::LegacyRemote, &location).await?;
```

The caller supplies the timestamp and its time zone. The public transcript does
not establish UTC versus local time. It also does not establish accuracy, fix
validity, altitude reference, speed semantics or expiration. Accordingly, the
recorded `00000.00,M 000.0,K` fields are fixed and are not exposed as altitude or
speed parameters. Passing these zeros reproduces the recorded format; it does
not assert that the camera interprets them as absent measurements.

Coordinates use degrees followed by minutes with six fractional digits, plus
N/S and E/W. The builder rounds to the nearest millionth of a minute, including
carry into the next degree. It rejects nonfinite/out-of-range coordinates. The
parser accepts only the fixed ASCII grammar, valid coordinate ranges and a
Gregorian timestamp with milliseconds; seconds are 0–59. It rejects nonzero M/K
fields, extra text and embedded NULs. The payload is a PTP string: count 72,
71 UTF-16LE characters, and a terminating NUL (145 bytes). The resulting data
container is 157 bytes, matching the transcript's `0x9d` length.

Callers of `write` must establish the legacy geotagging mode and apply
transport deadlines. A successful write is a PTP acknowledgment, not proof that
a future photograph contains GPS data. There is no inferred reset/cleanup
operation or clear-location value. If a write is interrupted, use the session's
normal recovery rules; this API does not automatically repeat it.

## Public evidence

Independently implemented from the public packet transcript in
[hkr/fuji-cam-wifi-tool, pinned commands.cpp lines 83–92](https://github.com/hkr/fuji-cam-wifi-tool/blob/c597fc42151f0e4c726714e63dd13552b9fad3aa/lib/src/commands.cpp#L83-L92).
It records the property command, UTF-16 string, decimal formatting and complete
data length. Synthetic tests compare every payload byte with that transcript
and verify command/data phases, refusal propagation and XApp rejection.

[Earlier commented packets](https://github.com/hkr/fuji-cam-wifi-tool/blob/c597fc42151f0e4c726714e63dd13552b9fad3aa/lib/src/commands.cpp#L34-L65)
mention geo mode 10 and DF31 negotiation. They do not establish a complete
validated session lifecycle, so the following sequence remains experimental.

## One-shot session

After joining the camera Wi-Fi network, open a fresh Camera Remote connection
with `Purpose::Geotag`, verify the intended peer, and call
`CameraSession::send_location` once. Always call `close` afterward. The
operation bounds access polling and I/O, checks the detected profile, refuses
transfer offers and XApp, sets DF01 to 10, reads DF31 and accepts only a
four-byte version 2 before echoing it. The callback can still decline the
single D500 write. No location is sent during discovery or PC AUTO SAVE.
This combines the recorded mode and version with the SDK access sequence.
Check on hardware by reading GPS from a new original after disconnecting
with camera GEOTAGGING enabled. An imported asset may have its own location.
