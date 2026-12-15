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
  or remote shooting, wait for AP readiness, and read the current SSID and authentication details.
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

When the phone acts as a GATT client, movie, zoom, standby/wake commands
and activity/vitals require a caller-supplied profile.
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
Availability varies by firmware. The default `sync_location` keeps the GPS
reserved field zero as in furble. Settings payloads remain opaque and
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
  On first secure registration, the workflow subscribes to both [pairing prompts](SYNC.md)
  when both exist. A subscription failure disconnects the link.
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

For a new pairing, call `connect_registered`, save `registered.saved()`, then
call `registered.launch_wifi`. This preserves pairing if the app cancels
during launch. Retrieve the exact BLE name from `registered.client_name()`.
The [combined SDK](../../SDK.md#from-bluetooth-to-a-camera-network) can
manage the Wi-Fi session and cleanup.

`workflow::prepare_wifi_handoff` performs that connection flow, immediately calls
`wake_wifi`, waits for AP readiness and reads fresh credentials. It returns a
`WifiHandoff` containing the registered BLE link, SSID and authentication details. The caller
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

### Optional device reads and XApp time/location synchronization

The `device` module adds explicit, independently callable operations:

- `sync_xapp_time(XAppTime)` writes the 12-byte UTC/time-zone format to
  `c52edbce-1fe2-4ecc-9483-907e6592be9e`. Supply UTC calendar fields, the **standard**
  zone offset in minutes and a separate DST flag. Fractional offsets are exact:
  +05:30 encodes as signed little-endian 550, -03:30 as -350, +05:45 as 575.
  Host validation accepts quarter-hour offsets from -12:00 through +14:00; these
  validation bounds are not a claim about the camera's descriptor. Legacy
  `sync_time` remains a separate seven-byte operation; no fallback guesses a zone.
- Opt in with `subscribe_sync_request`. Then `next_sync_request(SyncRequest::Clock, timeout)` or
  `SyncRequest::Location` consumes a single camera prompt. Use a zero timeout
  to poll. The app decides whether to respond and checks location permission
  and fix freshness before sending coordinates.
- `sync_xapp_location(fix, speed_cm_per_sec)` uses the FFSync XApp layout.
  Supply measured ground speed in centimeters per second, encoded as a
  nonnegative signed 32-bit value in bytes 12–15 of the UTC fix. Use this
  only when the profile and speed are known and the user permits sharing both.
- `enable_xapp_location_sync()` explicitly reads
  `aab609c4-94dd-4d89-bc60-665d5090b828` and writes `01 00` only when its first byte
  is zero. It returns whether a write occurred, rejects empty/excessive replies,
  and does not infer a disable command or interpret other flag bits.
- `read_wifi_bssid()` reads `49a12959-dfaa-4eb2-89ce-62548ad948f3` as the observed
  hyphen-separated ASCII address, returning six bytes for platform network
  selection. It does not scan or join Wi-Fi. Read after AP readiness when using
  the address for a handoff.
- `read_lens_name(max_bytes)` and `read_lens_firmware(max_bytes)` read
  `68887a7a-10a7-4a4a-aadd-6f9db1abaa0e` and
  `621a98d8-6314-4c3e-a683-eea1d6166606`, respectively, as NUL-terminated UTF-8.
- `read_power_key_state(max_bytes)` reads
  `f90f7d3a-3b64-45c6-ab21-933900184837` and returns uninterpreted bytes. It does
  not assert that any value means power-on, standby or power-off.

Missing characteristics fail explicitly. Adapter reads must themselves bound
allocation; these helpers check returned lengths before parsing/copying. BSSID
and raw power-state `Debug` output is redacted. Operations do not write an XApp
application-identification version.

UTC/time-zone layout, location enablement, BSSID and raw power reads follow
[FFSync's FujifilmGeo.kt](https://github.com/mwgo/FFSync/blob/886c61be52ae4693df9c82f56b93c7fe55cb2f29/app/src/main/java/pl/mwgo/ffsync/FujifilmGeo.kt)
and actual call sites in
[CameraLinkService.kt](https://github.com/mwgo/FFSync/blob/886c61be52ae4693df9c82f56b93c7fe55cb2f29/app/src/main/java/pl/mwgo/ffsync/CameraLinkService.kt).
Lens reads follow
[FrameWinder's CameraBLESession.swift](https://github.com/ggfplanet/FrameWinder/blob/921cda9e4a5271bb14b4a30bb6618d8439aa1c8c/Sources/FrameWinderCore/CameraBLESession.swift#L104-L105)
and `CameraBLEUUIDs.swift` at the same revision. These are public implementation
references, not independent hardware validation of this crate or universal
support across models. Synthetic tests cover fractional zones/DST, location
read-before-write, address parsing, read limits and raw value preservation.

### Owned shutter pulses and movie-mode toggles

`remote::RemoteButtons` owns a connected `Camera` and its remote button state.
Create it with a nonzero caller-selected maximum timed hold. Use
`pulse(PulseTiming { focus_hold, shutter_hold })` for optional focus, full press
and release, or call `focus()`, `press()` and `release()` explicitly. Timing is
validated before any I/O; a focus delay is not an autofocus-completion signal.
Manual holds remain the caller's responsibility; the configured limit bounds
timed pulse delays. Do not share the underlying link with another controller.

`toggle_movie_in_camera_movie_mode(hold)` performs one ordinary shutter pulse
without a focus step. The user must first select movie mode on the body. This
returns neither a recording-state estimate nor a claim of start versus stop.
It follows [slr-remote's VIDEO dispatch](https://github.com/iinde/slr-remote/blob/78d0130ee5dc7967cfe729cc266dc16d22826e2c/firmware/lib/core/src/modes.cpp#L705-L714)
and [movie-mode instructions](https://github.com/iinde/slr-remote/blob/78d0130ee5dc7967cfe729cc266dc16d22826e2c/README.md#L66-L68).
All button writes use the existing furble-derived command preamble and
focus/press/release values; no new movie or power opcode is inferred. FFSync's
shutter naming differs, so its half-press name is not substituted for the
existing furble focus value.

Keep the controller alive outside each operation future. State changes to
`ReleaseRequired` **before** an awaited command or hold. If an operation future
is dropped, the controller retains that state and refuses another focus/press/
pulse until `release()` succeeds. Rust future cancellation cannot perform an
asynchronous release in a destructor. Explicitly call `release()` during task
cancellation/shutdown; dropping the entire controller is not release cleanup.
`into_camera()` refuses while buttons are held or release is uncertain, returning
the controller so recovery remains possible.

Command/delay errors attempt one release and retain both the original and cleanup
errors. A failed release is not automatically retried; the caller chooses a
recovery attempt or reconnect. `RemoteError::action_may_have_run` remains true
for uncertain actions even when release cleanup succeeds. Never automatically
retry a failed capture or movie toggle: it may already have happened. State is
host-side ownership, not a read of the camera's physical buttons or recording
status. `Debug` output hides raw adapter error strings. Tests cover owned holds,
exact pulse ordering, validation without I/O, cleanup failure, movie pulses and
cancellation during the preamble, press, delay and release.

### TG-BT1 accessory mode

The separate [`grip` peripheral API](GRIP.md) provides typed zoom, movie, focus
and shutter button states with caller-owned GATT server integration and bounded
hold/release state. It is distinct from the camera-client Bluetooth workflow.

### Open and protected camera access points

`Camera::wake_wifi` and `workflow::prepare_wifi_handoff` take a `WifiRequest`
containing the launch `function` and `OpenNetworkPolicy`. Choose `Reject` unless
an application has deliberately opted in to an open camera network. Rejection
occurs before the launch write. `Allow` permits an open network only when
successful GATT discovery affirmatively reports that the password characteristic
is absent. `GattClient::has` must return an error for incomplete or failed
discovery. A present characteristic requires a successful, nonempty fresh
password read after AP readiness; read errors and empty values never downgrade
to open access.

`WifiCredentials::authentication` distinguishes `WifiAuthentication::Open` from
`Passphrase(String)`. Credential Debug output is redacted. The returned
`WifiHandoff` also retains the exact `function` and BLE `client_name`; use that
same name for the wireless introduction and retain the registered BLE link
through startup. Handoff Debug remains fully redacted.

The open-network distinction follows [FujiKit section 3.8](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/docs/FUJIFILM-PROTOCOL.md#38-wi-fi-launch),
which reports an absent password characteristic and open AP on basic X100VI
firmware, while secure firmware uses a passphrase. The same-name requirement
comes from its section 5.3. The SDK still waits for readiness before reading
credentials; it does not cache a previous passphrase or infer security from the
SSID, model name or empty strings. Application opt-in is SDK policy, not an
additional camera command. Synthetic tests cover absence, discovery failure,
empty/failed reads, protected credentials and retained handoff intent.

### Background clock and GPS prompts

Use the opt-in [`background_sync::Service`](SYNC.md) for independently enabled
XApp clock/location prompts, fair bounded waiting, fresh caller snapshots and
permission/freshness checks. Subscribing to prompts during initial
secure pairing does not authorize the SDK to share time or location.

### Registered remote ownership and graceful cancellation

`RemoteButtons::from_registered(registered, max_hold)` preserves the exact saved
camera identity/bond and client name without cloning those secrets. Invalid
limits return the original registration. After release, `into_registered()`
returns it for another workflow. A held or uncertain button keeps the
controller in charge of release. `saved()` borrows the binding. Debug does not expose it. `into_camera()`
is still an explicit way to discard the registration and return to low-level I/O.

`pulse_cancellable(timing, canceled)` and
`toggle_movie_in_camera_movie_mode_cancellable(hold, canceled)` accept a caller's
`Future<Output = ()>` cancellation signal. Cancellation wins if ready before an
action is polled. If action I/O may have started, the method drops that operation
and attempts release, reporting `Error::Canceled`, uncertainty and any release
error. Cleanup is not canceled by the already-fired signal. The adapter must
finish or cancel dropped GATT operations before subsequent writes and bound
all I/O. Disconnect if the adapter cannot guarantee this ordering. Dropping the whole
method during I/O or cleanup still requires explicit `release()` or disconnect.
No asynchronous cleanup runs from Drop.

A canceled or failed movie pulse does not establish whether recording changed.
Successful release confirms completion of the button command. No pulse is automatically retried. The user must select
movie mode on the body first.

These additions compose the existing documented shutter commands, without new
wire values. The current public [libfuji shutter implementation](https://github.com/petabyt/libfuji/blob/59034fb7aa26a7a62f9c20e2f5f9442454753c1f/lib/bluetooth.c#L186-L217)
independently uses the same focus, full-press and release pairs. Its command
handler supplies no dedicated movie/zoom/standby command. The existing pinned
slr-remote movie-mode evidence above remains the basis for movie pulses.
Synthetic tests cover each focus/press/hold/release cancellation window, cleanup
failure and cancellation during cleanup, plus registration ownership/privacy.

### Read back a reviewed restore after reconnect

After `restore_approved` succeeds, retain its `ApprovedRestore`, disconnect and
reconnect through the normal registration workflow, then explicitly call
`registered.verify_restored(&approval).await`. This requests a fresh bound backup
and returns `VerifiedReadback`. Its `verification()` reports expected and observed
expanded byte lengths, the count of unequal positions (including unmatched bytes
at the end), and `is_exact()`. Its `artifact()`/`into_artifact()` exposes the fresh
`BoundBackup` for protected persistence using the existing artifact format.

The exact saved registration must match before any I/O. The approved artifact
must fit the new session's wire/expanded limits and pass its existing checksum
and representation validation. Every optional model/serial/firmware observation
selected for the approved backup is required again and compared exactly before
the download request. Missing or changed observations are errors, without a
silent downgrade. The downloaded representation is also validated before the
comparison. No restore, settings, or inferred repair command is issued: only the
existing backup request/transfer acknowledgments used to read settings.

`approval.verify_readback(&fresh_bound_backup, limits)` performs the same local
comparison for separately downloaded or reopened artifacts. It requires the same
registration and exact observation set. Local comparison cannot establish that
an artifact is fresh; the registered-session method establishes a new download,
but the caller remains responsible for reconnecting after the restore.

Comparison covers **all expanded settings bytes**. Compression/framing, file
names and transport checksums do not determine equality. No presumed volatile
range is masked, and no byte is interpreted as a camera setting. Exact equality
verifies this backup representation, not that a restore caused it, that every
setting is active in the current camera mode, or that it persisted across an
unobserved power cycle. Differences are reported without settings bytes, byte
values, hashes or identity strings; no automatic corrective restore follows.
The report and wrapper's Debug are safe to log; the explicitly accessed artifact
still contains sensitive settings and must be protected.

This is readback policy over the already documented backup protocol; it adds no
wire encoding. Scripted tests cover post-reconnect downloads, compressed/plain
equivalence, changed bytes and lengths, persisted readback, binding/observation
mismatch, session limits and redacted diagnostics. No hardware result is claimed.

## Testing with a virtual phone

Run `cargo test -p fujimod-fuji-bluetooth --test virtual_controller` to exercise
basic registration and a GPS update through a simulated Bluetooth controller.
The [test](tests/virtual_controller.rs) reads the token from a legacy advertisement.
A scripted camera host reads the SDK requests from the UART, verifies their bytes
and writes the replies. The [controller guide](../emulator-parts-bluetooth/README.md)
describes the board configuration. The [firmware example](../emulator-parts-bluetooth/README.md#repeating-a-pairing-run)
also runs Secure Connections, SDK registration, prompt delivery, synthetic
clock and location updates and bonded reconnect against emulated X-E5 1.12
firmware. It checks the synchronization flag separately from the write
acknowledgment.

`att::Client::discover` takes an exclusive connected `att::Bearer`, the requested
MTU (23–517) and a per-request timeout (up to 30 seconds). It implements
`GattClient` on the fixed ATT channel. Run it on the simulation worker since
each call advances the bearer synchronously. An emulator driver supplies a
monotonic virtual clock and bounded send and receive operations. Keep one
client per connection and rediscover after reconnecting.

Discovery assumes a static database. It walks characteristic declarations
across the handle space and rejects ambiguous UUID lookups. The client reads
long values, writes up to the smaller of MTU minus three and 512 bytes per
acknowledged request, finds client configuration descriptors, confirms indications
and queues up to 128 pending events by handle. A failed exchange requires a
new connection. The [bearer](src/att.rs) owns security. Its default implementation
refuses pairing. A secure session requires explicit confirmation on the current
link. The [virtual phone](../emulator-camera/examples/bluetooth/phone.rs)
uses the controller and SMP for that confirmation. Long writes and service
caching remain unsupported.
The emulator dependencies are confined to tests.
