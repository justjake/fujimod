# Fujifilm Bluetooth protocol

`fujimod-fuji-bluetooth` is a runtime-independent async GATT protocol library.
The caller implements `GattClient` using its platform BLE adapter and optionally
`workflow::BlePlatform` for discovery/connection orchestration, handles OS bond confirmation, enforces I/O timeouts,
and owns persistence of legacy tokens and secure advertised identities. The
library performs no scans, environment reads, hardware access or runtime setup.

Implemented built-in operations:

- Parse manufacturer advertisements (company ID included or stripped), distinguish
  basic registration/standby and secure registration/reconnect, and match the
  complete saved secure identity without lossy text filtering.
- Register/reconnect with a saved four-byte basic token or an OS secure bond,
  acknowledge the fresh secure status and identify the client on each connection.
- Subscribe to available camera notifications, launch Wi-Fi image viewing/import
  or remote shooting, wait for AP readiness, and read fresh SSID/password values.
- Press/release the shutter and focus button; send validated calendar time,
  UTC geolocation and a location synchronization interval.
- Download settings with bounded allocation, sequence checks, mandatory terminal
  checksum and exact expanded file-size validation; restore settings with acknowledged
  framing, MTU preflight, ready/start/per-frame/final state checks and cleanup.

`Camera` operations use exclusive mutable access. Adapters must not let another
session consume the same characteristic notification queues. Subscription errors
propagate; only absent optional registration characteristics are skipped. Set
`Options` to bound pairing retries, notification count, per-event timeout and
wire size (`max_file_size`) and expanded size (`max_expanded_size`). Dropping a future cancels host work but cannot undo camera writes;
reconnect before another operation after cancellation. An acknowledged restore
transfer is not a read-back verification of every applied setting.

Movie, zoom, standby/wake commands and activity/vitals are **profile-driven**:
`RemoteProfile`, `ActivityProfile` and `VitalsProfile` accept caller-qualified
UUIDs/bytes/schema limits. No built-in wire encodings are claimed for these
operations. An absent command returns `Unsupported` before I/O. The public fffw
README reports these capabilities but explicitly identifies its `ffbt` tool as
unpublished; its public GATT tables alone do not specify those command encodings
or record formats. Basic standby advertisements are recognized; recognizing an
advertisement does not establish that the sleeping body is connectable.

Protocol references are pinned in [THIRD_PARTY.md](THIRD_PARTY.md). The built-in
flows follow fuji-bridge, furble and FujiKit public implementations. Source
reports include X100VI secure firmware 1.32 and basic firmware 1.10/1.11; this
crate has **scripted transport qualification, not physical-camera qualification**.
Availability varies by firmware. The GPS reserved field remains zero, as in
furble; it is not interpreted as speed. Settings payloads remain opaque and
should be restored only to their originating body and compatible firmware.

Run `cargo test -p fujimod-fuji-bluetooth` and
`cargo clippy -p fujimod-fuji-bluetooth --all-targets -- -D warnings`.
Tests cover fresh reconnect status, pairing retries, exact command ordering,
Wi-Fi readiness/timeout, calendar/GPS vectors, framing, MTU refusal, checksum
failure, missing terminal chunks and early restore completion.

Settings transfers preserve two representations. `Backup.data` contains expanded
settings; `Backup.wire_data` retains exactly the bytes received. The transport
checksum covers the wire bytes. Downloads detect RFC 1950 zlib headers by default,
or `backup_settings_with_format` can require a known format. `FILE_INFORMATION`
reports expanded size on the compressed X100VI captures, so it is checked after
decompression. Plain transfers still require exact size agreement. Dictionary
streams, damaged/truncated streams, trailing data and expansion beyond the
configured limit are rejected; gzip is not treated as zlib.

Use `restore_backup` for an unchanged download: it checks both representations
and the saved transport checksum, then uploads the exact original wire bytes.
Restore file information carries the **wire length**, and framing checksums cover
those same bytes. `restore_with_format` takes expanded data and an explicit
`Plain` or `Zlib` format. New zlib output uses level 6 with header `78 9C` and is
round-trip checked before any GATT request. This encoding is grounded in the
public X100VI observations; it does not establish arbitrary edited settings as
acceptable to every body. `restore_settings` is the lower-level exact-wire-byte
API, not an implicit plain-settings upload. The caller remains responsible for
body identity, settings-file internal checksums and application read-back.

Compression behavior follows [FujiKit's protocol sections 3.6–3.7](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/docs/FUJIFILM-PROTOCOL.md#36-settings-backup-download)
and `BLEBackupPayload.swift` at the same revision. Synthetic tests cover a
70,524-byte expanded payload, compressed wire length/checksum, exact unchanged
restore, dictionary refusal, trailing/concatenated streams and separate wire
and expanded limits. No camera captures were included.

### Activity and vitals payloads

`decode_activity(wire, PayloadLimits)` decodes one gzip member, verifies its
checksum and size trailer, rejects trailing bytes or concatenated members, and
bounds compressed and expanded bytes independently. It returns UTF-8 text
without rewriting activity records. `Vitals::parse(expanded_json, max_bytes)`
accepts a bounded JSON object, preserves unknown and nested fields, and provides
checked unsigned-integer access through `counter(name)`. The JSON parser retains
its default nesting limit. These are offline payload decoders: acquiring these
files still requires a caller-qualified command profile. Vitals compression is
not inferred, and gzip is not added to settings restore formats.

The public [fffw Bluetooth notes](https://github.com/tiredboffin/fffw/wiki/Notes-on-Bluetooth#file-operations)
state that activity logs use gzip and share file-transfer framing with backups
and vitals. The [public vitals example](https://github.com/tiredboffin/fffw/blob/ccee949884a6dad10095231441e4d608c10e59f0/ffbt/camera/vitals.json)
contains `total_shot_count`, `electronic_shutter_count`, nested `battery_age`,
and `error_log`. The SDK does not require all models to expose these fields.
No sample camera identity is included in tests.

### Movie mode and standby reconnect

The community [slr-remote implementation](https://github.com/iinde/slr-remote/blob/78d0130ee5dc7967cfe729cc266dc16d22826e2c/firmware/lib/core/src/modes.cpp#L705-L714)
implements its VIDEO action as an ordinary shutter pulse. Its
[instructions](https://github.com/iinde/slr-remote/blob/78d0130ee5dc7967cfe729cc266dc16d22826e2c/README.md#L66-L68)
require switching the camera to movie mode first. The existing `shutter(Press)`
and `shutter(Release)` operations expose those writes; callers supply pulse timing.
This is a toggle dependent on camera mode, not an explicit start/stop command or
recording-state acknowledgment. Do not automatically retry an uncertain press.

The [fffw standby notes](https://github.com/tiredboffin/fffw/wiki/Notes-on-Bluetooth#standby-state)
describe an initial rejected connection followed by temporary ordinary XApp
advertising. The caller may need to rediscover and reconnect, register the saved
identity, then promptly request its operation. Keep rediscovery and retries
bounded in the adapter. The SDK recognizes standby advertisements but does not
infer a power-off command from them. These observations describe the public
sources' cameras; they do not establish identical behavior on every firmware.

### Portable reconnect and Wi-Fi handoff

`workflow::connect_registered` consumes an explicit `ConnectRequest`, client
name, `Options` and `WorkflowLimits`. A `BlePlatform` adapter provides bounded
scan observations, connection creation, actual bond identity and disconnection.
The SDK does not import a scanner, OS Bluetooth API, timer runtime or persistence
backend. Save the returned `Registered.saved` using the application's storage.

- `RegisterBasic` selects an exact complete local name and an advertised pairing
  token; `RegisterSecure` selects an exact raw secure pairing tag. These variants
  explicitly permit initial registration. They never silently replace a saved profile.
- `Reconnect(Basic)` matches the complete saved local name and rejects a different
  token when one is advertised. Registration always writes the saved token.
- `Reconnect(Secure)` matches all saved tag bytes. The adapter receives the saved
  opaque bond handle and must refuse new/replacement pairing. After encryption,
  the SDK checks the actual bond handle before reading/writing registration status.
  A changed bond produces `BondMismatch` and disconnects.
- `Connection::Rediscover` means the adapter classified a temporary connection
  failure and already released its partial link. Only this result retries. Scan
  observation count, connection attempts and caller-enforced operation deadlines
  bound the workflow. An ended scan returns `NotFound`; exhausted budgets return
  `Exhausted`. Ordinary transport failures are not classified as temporary.

`workflow::prepare_wifi_handoff` performs that connection flow, immediately calls
`wake_wifi`, waits for AP readiness and reads fresh credentials. It returns a
`WifiHandoff` containing the registered BLE link and SSID/password. The caller
then joins that network and opens its chosen Wi-Fi protocol sockets. The BLE
link stays open on success so the platform can retain or close it as required;
there is no implicit network switch or assumed socket address. Registration or
launch failures disconnect and preserve both the original error and any cleanup
failure. Persist `WorkflowError.saved` if present. It preserves the completed
registration when the subsequent Wi-Fi launch fails. Wi-Fi launch is never
replayed automatically. After canceled work,
adapters must release their link when the owned GATT handle is dropped.

Profile/request/candidate/result `Debug` implementations redact identifiers,
tokens, bond handles and credentials. `WorkflowError` formatting includes the
phase/reason and cleanup-failure presence, but never raw OS error strings. The
raw cause is available for explicit inspection; applications control its logging.
Advertisement matching locates a body and does not authenticate legacy broadcasts.

This orchestration uses the existing documented registration and AP primitives;
it adds no wire commands. The [fffw standby observations](https://github.com/tiredboffin/fffw/wiki/Notes-on-Bluetooth#standby-state)
describe connection rejection followed by temporary normal XApp advertising.
The adapter classifies such failures; the SDK does not assume every rejection
is standby behavior. [furble's registration description](https://github.com/gkoh/furble/wiki/Protocol-Documentation#subsequent-repeat-connection)
uses the saved legacy token on reconnect. Secure status/bonding and full identity
matching follow the pinned fuji-bridge/furble sources in `THIRD_PARTY.md`;
[FujiKit AP state decoding](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/Sources/FujiKit/BLE/FujiBLE.swift#L187-L200)
provides the starting/up/queued-transfer states. Scripted tests cover initial
registration, identity/token filtering, standby rediscovery, secure bond mismatch
before writes, fresh credentials, exhausted budgets, registration/launch failure,
cleanup failure and redacted diagnostics.

### Camera-bound backup and reviewed restore

`Registered::backup_bound(BindingChecks)` downloads a `BoundBackup` tied to the
exact immutable registration that established the link. `Registered::saved()`
exposes that identity read-only; `into_parts()` consumes the binding when the
application needs low-level `Camera` access. The wrapper cannot be assembled by
substituting another connected camera or changing its saved token/bond.

Opt into model, serial and/or firmware checks through `BindingChecks`. Each
selected standard Device Information characteristic must exist and return a
nonempty bounded value; a missing field fails rather than silently weakening the
binding. Restore rereads those fields and compares the exact original bytes.
This is a conservative host equality policy, not a claimed firmware-compatibility
matrix. Firmware or identity changes require a fresh backup/review decision.
The public [FujiKit protocol characteristic table](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/docs/FUJIFILM-PROTOCOL.md#33-gatt-services-and-characteristics)
identifies standard model `2a24`, serial `2a25` and firmware `2a26` reads.
Its [restore implementation](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/Sources/FujiKit/BLE/FujiBLERestore.swift)
reports rejection of files from another body or incompatible firmware; it does
not define a general compatibility test for arbitrary settings bytes.

Persist with `BoundBackup::to_bytes(limits)` and reopen with
`BoundBackup::from_bytes(bytes, saved, limits)` using the separately stored
registration. The versioned binary container preserves exact wire bytes,
compression format, reported length, transport checksum and optional observations.
Reopening reconstructs the expanded settings under the caller's size limit. It rejects truncated/trailing
records, unknown versions/formats, excessive lengths, invalid observations,
checksum failure and inconsistent representations. A SHA-256 fingerprint covers
the registration and record. The SDK stores neither an extra copy of the pairing
token nor the platform bond handle in the record. Keep the file in trusted
storage. Its settings can contain secrets, and the fingerprint detects mix-ups
without authenticating the file. A platform bond handle must still refer to the same OS bond when reopened.

Call `artifact.review(limits)` for an unchanged restore.
Inspect `review.artifact()` and ask the application/user to review these exact
bytes and camera identity. Only then call `review.approve()`. This consumes the
review and produces immutable `ApprovedRestore`; approvals are not serialized.
`registered.restore_approved(&approval)` checks registration identity and validates
metadata before any I/O, compares selected remote observations before restore
writes, then uploads the approved wire bytes through the existing checked
restore protocol. A later edit to a source buffer cannot change an approval.
Camera-internal settings checksums and edit compatibility remain the caller's
responsibility. Transport acceptance does not verify every resulting setting.

`BoundBackup`, review, approval and `BoundError` diagnostics redact their data.
`BoundError.0` gives explicit access to the underlying error for applications
that need it; raw adapter errors can contain sensitive details. Scripted tests
cover cross-session reopening, exact firmware checks, registration mismatch with
zero restore I/O, approved-byte ownership, corrupted/truncated metadata and
redacted diagnostics. These tests use synthetic settings, not camera captures.
