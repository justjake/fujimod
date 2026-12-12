# Shared companion bindings

## Decision

Keep one Crux 0.17 application for the lifetime of a running companion. Use
its Rust model and effects directly. Encode a shell input and a single reply
as UTF-8 JSON. The reply holds the view and ordered operations produced by
the same update. A tap sends the opaque action from the current control.
Changing a row's title, order or action using an existing operation requires
no native policy change.

[Swift](apple/Sources/Session.swift) uses the C ABI and frees each returned
frame. [Kotlin](android/src/main/kotlin/com/fujimod/companion/CompanionCore.kt)
uses byte arrays over JNI. Both call
[Application::dispatch_json](core/src/lib.rs). A native owner serializes
events, retains the latest view and executes each operation once. Rendering
never replays operations. A missing receipts field means to retain the
previous library. An empty array replaces it. Photos and pairing secrets
stay out of this transport.

A receive request has a run number. The platform echoes it in the permission
result. Crux starts a worker only for a grant matching the pending run.
Stopping invalidates a pending grant. While stopping an active worker the
primary action is disabled until the matching worker exits. This is one
[update function](core/src/app.rs) for all shells.

## Alternatives

* Crux's [standard bridge](https://docs.rs/crux_core/0.17.0/src/crux_core/bridge/mod.rs.html)
  serializes requests in update and provides a separate view call. It supports
  replies tied to framework request IDs. Here the SDK also posts events from
  the worker, so a separate read could see a newer update. The existing
  single locked update and snapshot preserves ordering, keeps internal SDK
  events private and supports revision-based omission of the library.
* Crux 0.17's [Serde generator](https://docs.rs/crux_core/0.17.0/src/crux_core/type_generation/serde.rs.html)
  registers deserializable events and views and exports Swift and Java.
  The [Facet generator](https://docs.rs/crux_core/0.17.0/src/crux_core/type_generation/facet.rs.html)
  includes Kotlin and requires reflected event and view types. Both would
  require a new boundary for the private event enum, worker results and
  custom operations. Generated bindings could reduce drift as the number
  of platform types grows. Reconsider them when both shells consume the
  full projection, with the same contract tests as the migration gate.
* Two native state machines would each need to handle a grant arriving
  after Stop, receipt restoration and camera identity. Those decisions
  already live in Rust.

## Cost and rollout

There is no checked-in binding generator. A new event, operation or view
field requires updating the corresponding native types, adapters and
contract cases. A new row made of existing controls needs only a core
change and updated expectations. Shells must ship with their matching
native library. Unknown effects are decoding errors.

The Apple app uses this path for its screens and platform adapters. The
Android library currently projects navigation, camera controls, settings,
receipt summaries and photo sources. Its host tests call real Rust via JNI.
The Android UI, worker callbacks, secure storage, location and media adapters
remain to be built. Extend the typed projection as each screen is ported,
then add device tests for its platform effects. Do not split decisions
between Compose and SwiftUI.

## Verification

[receiver.json](contracts/receiver.json) is one ordered input stream with
expected effects, primary actions, menu order, destinations, errors and
history. A tap indexes the previous view's controls, without naming an
action. The scenario includes a non-BMP camera name, cancellation, denial,
retry, stale and repeated grants, late worker exit and a refresh without
resending receipts.

Use these checks for a binding change. The commands are manual until a CI
job has the Apple and Android SDKs. Set `UDID` to a test iPhone or iPad
simulator. Generate the Xcode project as described in [Build](README.md#build).
Use the [Android prerequisites](README.md#android-library). From this directory run

```sh
(cd core && mise exec -- cargo test --locked --all-targets --features jvm)
(cd core && mise exec -- cargo clippy --locked --all-targets --features jvm -- -D warnings)
(cd apple && xcodebuild -scheme Companion -destination "platform=iOS Simulator,id=$UDID" \
  -only-testing:CompanionTests -parallel-testing-enabled NO -jobs 2 CODE_SIGN_IDENTITY=- test)
(cd apple && xcodebuild -scheme Companion -destination 'generic/platform=iOS' \
  -jobs 2 CODE_SIGNING_ALLOWED=NO build)
(cd apple && xcodebuild -scheme CompanionMac -destination 'platform=macOS,arch=arm64' \
  -jobs 2 CODE_SIGNING_ALLOWED=NO build)
(cd android && gradle --max-workers=2 assembleRelease testDebugUnitTest)
```

Require all three contract tests to pass. Check that the release AAR contains
`classes.jar` and `jni/arm64-v8a/libfujimod_companion.so` and that the native
methods declared on `CompanionCore` match the JNI exports. The contract
checks the decision to start one receiver using controlled OS replies.
[Loopback and hardware checks](README.md#repeatable-tests) cover the worker itself.
