# Clock and location synchronization

`background_sync::Service` owns an existing XApp-profile camera link. Use
`from_registered` to retain its exact registration. `saved()` exposes it for
persistence and `into_registered()` returns it after `stop`. Invalid configuration
returns the original registration alongside the error. `new` accepts a low-level
Camera instead. Both constructors perform no I/O.

During first secure registration, `workflow::connect_registered` subscribes to
the clock and geotag notifications if both exist. The [emulated X-E5](../emulator-parts-bluetooth/README.md#repeating-a-pairing-run)
left the confirmation screen after both subscriptions. Registration sends
no time, position or location setting. The low-level `Camera::register` leaves
this step to the caller. Use `Camera::subscribe_pairing_prompts` explicitly
there and reconnect on partial failure.

Supply a `Provider` and a `SyncClient`. Both the native and simulated adapters
implement this trait. Enable clock and location independently, set a nonzero
prompt timeout and configure a maximum fix age. `start(canceled)` subscribes to
enabled features. It also reads and, if needed, enables the camera location
setting when location sharing is enabled. Give the service exclusive ownership
of those subscriptions and queues. A low-level caller can instead use
`Camera::subscribe_sync_request` and `next_sync_request` directly.

Call `step(provider, canceled)` for one iteration. It waits for either enabled
prompt, alternates priority after servicing a request and sends at most one
update. The native and simulated clients share one deadline across both
characteristics. Adapters using the default implementation must support
concurrent waits. A timeout with no prompt returns `Idle`. Each notification
requests an update regardless of its payload.

For periodic updates, the host calls `sync_now(request, provider, canceled)`
on its own schedule. It sends only an enabled value and leaves both camera
prompt queues intact. It applies the same permission and age checks as `step`.
The caller owns scheduling, connection discovery and reconnection.

Provider methods return synchronous current platform snapshots. Clock prompts
fetch a fresh UTC/time-zone value. Location prompts first check authorization,
then fetch a fix with its monotonic measurement time and measured speed in cm/s.
Missing fixes/speed, old fixes and future-dated monotonic timestamps do not write.
Coordinates, UTC date and signed speed representation are validated. Permission
and age are checked again immediately before the write, with no intervening
await. The provider must report current OS permissions and use the same
monotonic clock for measurements and age checks. The service never
logs or caches coordinates. Once a write has been submitted, later permission
revocation cannot retract its bytes.

Cancellation is checked before polling any operation. Queue waits must be
independently cancel-safe. Dropping an unready wait cannot consume a prompt.
All GATT operations, including cleanup, need finite native deadlines. A failed
or canceled start, step or sync_now leaves CleanupRequired.
The service never retries an uncertain write. Keep the owner and call `stop()` with its
own cleanup lifetime. Stop attempts both owned unsubscriptions even if one
fails, returns each raw error, and retains failed obligations for another stop.
It sends no guessed camera-side location-disable command. Change feature flags
by stopping and constructing a new service. Drop cannot run asynchronous cleanup.
If native cancellation makes a link unusable, discard/disconnect it through the
platform adapter. The service does not independently close a registered link.

## Public evidence

[FFSync at 886c61be52ae4693df9c82f56b93c7fe55cb2f29](https://github.com/mwgo/FFSync/tree/886c61be52ae4693df9c82f56b93c7fe55cb2f29)
(MIT) documents these XApp operations.

- [FujifilmGeo.kt](https://github.com/mwgo/FFSync/blob/886c61be52ae4693df9c82f56b93c7fe55cb2f29/app/src/main/java/pl/mwgo/ffsync/FujifilmGeo.kt)
  identifies clock request F9150137, location request AD06C7B7, UTC/time-zone
  destination C52EDBCE and the location speed field in cm/s.
- [CameraLinkService.kt](https://github.com/mwgo/FFSync/blob/886c61be52ae4693df9c82f56b93c7fe55cb2f29/app/src/main/java/pl/mwgo/ffsync/CameraLinkService.kt)
  subscribes to both requests in `prepare`. The `subscribe` method selects notification or
  indication from the discovered characteristic properties.
  The `asked` method sends current time or a fresh location on the respective notification.

The host selects the periodic schedule. Both paths use the same SDK encoders.
Freshness/permission limits, fair queue scheduling and explicit cleanup are SDK
policy. Verification used scripted GATT peers.

The selected request characteristics support reads and notifications in [fffw's secure-profile
GATT table](https://github.com/tiredboffin/fffw/blob/ccee949884a6dad10095231441e4d608c10e59f0/ffbt/cfg/gatt-ad14d4.yaml),
which supports `subscribe(id, false)` here. This service does not infer CCCD
properties for an unknown alternate profile.
