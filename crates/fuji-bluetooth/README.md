# Fujifilm Bluetooth protocol

`fujimod-fuji-bluetooth` is a runtime-independent async GATT protocol library.
The caller implements `GattClient` using its platform BLE adapter, discovers and
connects the peripheral, handles OS bond confirmation, enforces I/O timeouts,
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
