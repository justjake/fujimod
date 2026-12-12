# TG-BT1 accessory role

`grip` is an independent protocol implementation for a host acting as a Bluetooth
**peripheral**, with the camera acting as central. It cannot use `GattClient` or
the camera's shutter characteristic. `Session<P>` owns button state and requires
a caller implementation of `Peripheral::notify_state`; there are no platform
Bluetooth APIs, background tasks, environment reads or new dependencies.

## Caller-owned platform integration

1. Create a single-peer GATT server advertising `grip::SERVICE`
   (`C6470001-B82B-4DFB-B0E4-964A62B0E1D6`). Expose `grip::STATE` (`…0002…`)
   as READ/NOTIFY with initial value `00 00 00`, and `grip::CONTROL` (`…0003…`)
   as WRITE/WRITE WITHOUT RESPONSE. The referenced implementation also exposes
   standard Device Information service 180A and manufacturer/model/firmware/
   hardware strings. Identity strings are caller supplied; this SDK does not
   claim to be manufactured by Fujifilm.
2. The adapter owns advertising, explicit first-pairing approval, saved peer/bond
   matching, encryption and disconnect. The reference uses Secure Connections,
   Just Works bonding, no-input/no-output capability and encryption/identity key
   distribution. Only call `connected()` for the admitted peer. Route callbacks
   from that peer and connection generation exclusively; reject other peers and
   invalidate stale callbacks after disconnect. No peer identifiers or keys are
   stored in the protocol session.
3. Forward subscription changes to `subscription()` and CONTROL writes to
   `control()`. First-byte 01 means handshake started and 02 ready; repetitions
   are accepted without regressing ready. Unknown codes and empty/over-20-byte
   values return errors without advancing state. The 20-byte limit is an SDK
   bound, not a discovered exact protocol length. Trailing bytes are opaque.
4. `notify_state` must replace STATE's readable value and notify the admitted
   peer, with a finite native timeout and no automatic retry/replay of button
   packets. Its success establishes transport submission, not camera action.
   Send `release().await` after subscription, then wait for ready before `press`.
5. Run `advance(elapsed).await` from a reliable timer, including while UI input
   stops. Pass actual elapsed durations; choose a finite nonzero maximum hold
   appropriate to the application. The same hold budget covers focus followed
   by shutter. Repeated identical press calls do not extend it. Explicitly call
   release when a button/pulse ends. Use a caller-selected shorter pulse timer
   for Movie; it toggles a button and does not track recording status.
6. On shutdown, cancellation or uncertainty, call release while subscribed.
   An action transport error attempts one release and returns both errors plus
   `action_may_have_run`; failed release remains owed. Dropping a pending future
   leaves `ReleaseRequired`, blocking new actions. Dropping the session cannot
   perform async cleanup. If the link is lost, reset the adapter's readable
   value to zero, discard queued notifications and callbacks, disconnect the
   peer, and call `disconnected()`. Reconnection never restores a held command.
   A lost link cannot prove the camera received release.

The session permits one action at a time; focus may transition to shutter without
release. Other action changes require release. Encodings are `00 00 XX`: released
00, focus 10, shutter 30, movie 40, tele fast/slow 01/03, wide fast/slow 04/0C.
These are hexadecimal bytes. No camera power, activity, vitals or recording-state
interpretation is inferred from this accessory protocol. An adapter that stops
scheduling cannot guarantee the software hold limit; hardware/application
watchdogs and disconnection policy remain its responsibility.

## Public evidence and qualification

Protocol facts were independently implemented from
[bruuno-studio/cyd-fuji-power-zoom at 3ff0dfb39a5dc040b52b8485e64bbefc26c6921b](https://github.com/bruuno-studio/cyd-fuji-power-zoom/tree/3ff0dfb39a5dc040b52b8485e64bbefc26c6921b):

- [README protocol table and reported hardware test](https://github.com/bruuno-studio/cyd-fuji-power-zoom/blob/3ff0dfb39a5dc040b52b8485e64bbefc26c6921b/README.md#verified-fujifilm-tg-bt1-ble-protocol): X-S20 with XF18–120mm F4 PZ. Broader compatibility is not established here.
- [GATT server and security setup](https://github.com/bruuno-studio/cyd-fuji-power-zoom/blob/3ff0dfb39a5dc040b52b8485e64bbefc26c6921b/src/fuji_tgbt1_ble.cpp#L155-L195).
- [Button encoding](https://github.com/bruuno-studio/cyd-fuji-power-zoom/blob/3ff0dfb39a5dc040b52b8485e64bbefc26c6921b/src/fuji_tgbt1_ble.cpp#L380-L394), [notification packet](https://github.com/bruuno-studio/cyd-fuji-power-zoom/blob/3ff0dfb39a5dc040b52b8485e64bbefc26c6921b/src/fuji_tgbt1_ble.cpp#L642-L645), and [CONTROL handler](https://github.com/bruuno-studio/cyd-fuji-power-zoom/blob/3ff0dfb39a5dc040b52b8485e64bbefc26c6921b/src/fuji_tgbt1_ble.cpp#L770-L816).

The reference README describes duplicated 01/02 writes, but its handler accepts
02 directly; this implementation likewise does not invent a required message
count. Its watchdog and pulse durations are application policies, not protocol
constants. The source has no declared license at this revision; no implementation
code was copied. This module has synthetic transport/state tests, not hardware
validation. Host support for BLE peripheral advertising and bonding must be
provided separately.
