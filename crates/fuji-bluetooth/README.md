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
  checksum and exact file-size validation; restore settings with acknowledged
  framing, MTU preflight, ready/start/per-frame/final state checks and cleanup.

`Camera` operations use exclusive mutable access. Adapters must not let another
session consume the same characteristic notification queues. Subscription errors
propagate; only absent optional registration characteristics are skipped. Set
`Options` to bound pairing retries, notification count, per-event timeout and
file size. Dropping a future cancels host work but cannot undo camera writes;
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
