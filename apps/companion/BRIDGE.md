# Shared companion bindings

## Current decision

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

## What we changed from Crux

The [app](core/src/lib.rs) implements Crux's `App` and uses a
`Core<Companion>`. Crux runs the update and produces effects. Our wrapper
calls `Core::process_event`, collects platform operations and calls
`Core::view` under one lock. It releases that lock before native callbacks.
`dispatch_json` encodes the result as a single `Frame { view, effects }`.

Crux's [standard Bridge](https://docs.rs/crux_core/0.17.0/crux_core/bridge/struct.Bridge.html)
also wraps a Core. It returns serialized requests, exposes a separate view
read and routes responses to waiting requests by ID. It defaults to bincode
and supports a custom format. Choosing a format, grouping a view with
effects and generating native types are separate decisions.

| Concern | Current implementation | What to try with Bridge |
| --- | --- | --- |
| Ordering | A worker can dispatch during a UI interaction. A lock prevents another update between processing an event and reading its view. | Give one owner the event queue. Process each event or response and read the requested view before admitting another event. Execute slow work outside the queue. |
| Asynchronous results | `Command::notify_shell` emits a list of operations. The app handles results as new inputs and matches run numbers. | Use a typed request and response for a camera write. Keep camera identity and cancellation rules in the model. A framework request ID alone cannot decide whether a result is still relevant. |
| Event types | Only `Input` crosses the boundary into Rust. Worker progress and errors also enter the internal `Event` enum. | Separate shareable events from worker details. Check how to feed SDK observations through the same owner without exporting private payloads. |
| Large views | A revision lets the shell retain unchanged receipts. | Measure full view reads while transferring. If needed, expose summaries and pages so progress updates stay small. |

JSON made the custom frame straightforward to use with the existing
decoders. The app maintains corresponding Swift and Kotlin definitions
by hand. A new field or enum case can be missed by one binding. Switching
the bytes to bincode alone would leave that maintenance burden in place.

## Proposed experiment for the redesign

Try the standard Bridge and generated bindings early, before adding more
handwritten screen types. This is a proposal. The current app still uses
the interface above.

1. Exercise [Set as Current](README.md#5-migrate-one-complete-workflow-at-a-time)
   with one small public event, a view, a typed write request and a simulated
   response. Use the same Rust decision logic for both shells.
2. Generate Swift and Kotlin types using the pinned Crux 0.17
   [Facet generator](https://docs.rs/crux_core/0.17.0/src/crux_core/type_generation/facet.rs.html).
   It needs reflected event and view types and exportable effects. The
   [Serde generator](https://docs.rs/crux_core/0.17.0/src/crux_core/type_generation/serde.rs.html)
   targets Swift and Java for these platforms. Verify actual builds and
   round trips in Swift and Kotlin. Native entry points and OS adapters
   are still needed.
3. Test success, rejection, timeout, disconnection and switching cameras
   mid-write. Interleave worker progress with a tap. Check that each
   operation runs once and the screen reflects the intended camera.
4. Replay the receiver cases. Measure bytes per update and time to update
   a view with 1,200 photos while progress events arrive. Compare both
   approaches under the same workload.
5. Prefer the standard path if it preserves behavior and responsiveness.
   Move one workflow at a time, keeping one owner of live state and one
   executor for each effect. Retire obsolete codecs and types as their
   callers move. Document a specific failing case before retaining any
   customization.

## Cost and rollout

There is no checked-in binding generator. A new event, operation or view
field requires updating the corresponding native types, adapters and
affected tests. A new row made of existing controls needs only a core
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

[receiver.json](contracts/receiver.json) is a shared test fixture specific to this app.
Crux requires no such file. It records an ordered input stream with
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
