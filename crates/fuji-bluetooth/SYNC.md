# Prompt-driven companion synchronization

`background_sync::Service` owns an existing XApp-profile camera link. Use
`from_registered` to retain its exact registration; `saved()` exposes it for
persistence and `into_registered()` returns it after `stop`. Invalid configuration
returns the original registration alongside the error. `new` accepts a low-level
Camera instead. Both constructors perform no I/O.

Implement `SyncClient` (the existing GattClient plus `unsubscribe`) and `Provider`.
Configure clock/location independently, a nonzero prompt wait timeout and maximum
fix age. `start(canceled)` subscribes only enabled features using notifications;
location also uses the existing location-enable read/write. Ordinary registration
no longer subscribes to either prompt UUID. Low-level users can explicitly call
`Camera::subscribe_sync_request` and `next_sync_request` instead. Subscriptions
and their queues must be dedicated to this owner; do not share them with another
consumer or let this service unsubscribe another owner's subscription.

Call `step(provider, canceled)` for one iteration. It races the enabled prompt
queues, alternates priority after servicing a request, and sends at most one
update. Each wait uses the supplied timeout and the adapter must enforce it.
A timed-out pair returns Idle. No prompt payload encoding is inferred: the
source responds to arrival of either notification irrespective of its bytes.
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
await. The provider owns OS permission truth and monotonic epoch consistency;
it must not label cached or synthetic measurements as fresh. The service never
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
(MIT) is the source for this explicit XApp profile:

- [FujifilmGeo.kt](https://github.com/mwgo/FFSync/blob/886c61be52ae4693df9c82f56b93c7fe55cb2f29/app/src/main/java/pl/mwgo/ffsync/FujifilmGeo.kt)
  identifies clock request F9150137, location request AD06C7B7, UTC/time-zone
  destination C52EDBCE and the location speed field in cm/s.
- [CameraLinkService.kt](https://github.com/mwgo/FFSync/blob/886c61be52ae4693df9c82f56b93c7fe55cb2f29/app/src/main/java/pl/mwgo/ffsync/CameraLinkService.kt)
  `prepare` subscribes to both requests; `subscribe` selects notification or
  indication from the discovered characteristic properties;
  `asked` sends current time or a fresh location on the respective notification.

The host selects the periodic schedule. Both paths use the same SDK encoders.
Freshness/permission limits, fair queue scheduling and explicit cleanup are SDK
policy. Scripted tests verify behavior; this service has not been hardware-tested.

The selected request characteristics are notify-only in [fffw's secure-profile
GATT table](https://github.com/tiredboffin/fffw/blob/ccee949884a6dad10095231441e4d608c10e59f0/ffbt/cfg/gatt-ad14d4.yaml),
which supports `subscribe(id, false)` here. This service does not infer CCCD
properties for an unknown alternate profile.
