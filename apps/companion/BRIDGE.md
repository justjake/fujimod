# Companion bindings

## Current decision

The companion uses the standard [Crux 0.17 Bridge](https://docs.rs/crux_core/0.17.0/crux_core/bridge/struct.Bridge.html)
and its default bincode format. [The generator](core/src/generate.rs)
registers the application with Crux's Facet type registry and emits Swift
and Kotlin types, serializers and request decoders. Generated files live
in ignored build directories. Run [the Apple generation script](apple/generate.sh)
after changing a type. Gradle generates Kotlin before building.

```text
SwiftUI or Kotlin → generated Event → Bridge.update
                                    ↓
                        Crux App::update → requests
                                    ↓
             Render → Bridge.view   |   Write → camera adapter
                       ↓            |                ↓
                   Screen           |   Bridge.resolve(id, outcome)
                                    |                ↓
                                    └──── new requests, including Render
```

[Swift](apple/Sources/AppCore.swift) passes buffers to the
[C entry points](core/src/native.rs). [Kotlin](android/src/main/kotlin/com/fujimod/companion/CompanionCore.kt)
passes byte arrays to [JNI](core/src/jvm.rs). Both use the same three Bridge
operations. The native owner processes a batch and reads the requested view
before handing work to adapters. Swift uses the main actor and Kotlin uses a
monitor. Redrawing a view never repeats a camera operation.

The standard Bridge replaces the previous JSON dispatcher, combined frame
and handwritten copies of the Rust types. Custom settings files, QR exports
and saved receipts retain their document formats. Changing the application
bridge requires no rewrite of an existing photo library.

## Set as Current

[The Rust application](core/src/application.rs) emits a typed WriteSetting
request. Crux associates a request ID with the waiting continuation. The
adapter resolves that ID with an Outcome. Crux resumes the command with its
original camera, setting and revision. Each camera keeps its own pending and
confirmed state, even if the user selects a different camera before the reply.

The first adapter is a simulation for [Design Studio](README.md#4-build-a-permanent-design-studio).
An uncertain outcome requires a read before another write. The Studio
supports success, rejection, timeout and disconnect. Production exposes no
camera write until there is a qualified adapter. The release Rust build
omits the fixture. The [Compose shell](android/app/src/main/kotlin/com/fujimod/studio/MainActivity.kt)
keeps the bridge and simulated device in an Android ViewModel. Activity
recreation keeps the selected camera and outstanding requests alive.

## Transfer services

The receiver has a separate lifetime. Rust handles camera Protobuf in
[live_protocol.rs](core/src/receiver/live_protocol.rs). The generated bridge
carries bincode views and effects to both native shells. Neither shell needs
a camera protocol decoder.

The receiver writes observations to the [transfer store](core/src/transfer.rs).
Swift and Kotlin dispatch a refresh through their existing Crux instance. The worker never drives a second Crux app or
calls the bridge concurrently. The [connection model](core/src/connection.rs)
decides when to ask for Photos access, begin a session, stop or recover.
A permission response must still match the pending attempt.

[DeliveryScreen](core/src/delivery.rs) projects current photo bytes, rates,
time remaining, queue progress, the last authenticated peer, last contact,
errors and the last 32 connection events. Depth counts the current photo.
Total includes completed photos as well. A pause resets the rate sample and
a lost receipt can be retried without counting that photo twice. PC AUTO SAVE
uses the same projection with the selected file count. Only a verified offer
can set the remembered peer. Early camera reports appear as unverified history.

One Device.Receive starts one worker. The optional stock camera name and
the paired key are independent. With both present the worker services the
paired TCP listener during discovery or direct contact, then serializes
publication through the existing inbox. The same worker accepts registration
requests and asks before remembering a new camera. Crux tracks which
camera is visible in Review. Only that camera's next playback session
opens a selection while Review is visible. The shell keeps keys outside
Crux messages.

[Activity](core/src/activity.rs) projects the current and stale notification
phases, deadlines and publication hints. [Timeline](core/src/timeline.rs)
classifies receiver and phone signals, correlates authentication failures,
and projects the shared filters and last-contact summary. The iOS log uses
an independent instance of the same Crux model to keep history out of
progress snapshots. Send TimelineInput through Event.Timeline to consume
the same view in Kotlin. Persistence, export, ActivityKit and the diagnostics
upload transport remain native.

The SwiftUI Review tab shows PC AUTO SAVE selection and import history.
The full gallery and rating controls belong to Design Studio.

The blocking publication callback uses a generated CaptureFile and a
borrowed publication handle. PhotoKit reserves the asset identifier before
the transaction commits. Rust promotes the receipt after success. Image
bytes stay in files, credentials stay out of views and the history projection
is limited to the requested page of 48 entries.

## Verification

The tests use typed events and responses directly. No shared test-file
format is required. Compare [Rust](core/src/application.rs),
[Swift](apple/Tests/BridgeTests.swift) and
[Kotlin](android/src/test/kotlin/com/fujimod/companion/BridgeTest.kt).
Exercise the same camera switch and late permission reply on every binding.
Rust also checks the serialized size of a progress view with 1,200 receipts.

Run from this directory after [Apple setup](README.md#build) and
[Android setup](README.md#android-library). Set UDID to a test simulator.

```sh
(cd core && mise exec -- cargo test --locked --all-targets --features jvm)
(cd core && mise exec -- cargo clippy --locked --all-targets --features jvm,facet_typegen -- -D warnings)
(cd apple && ./generate.sh && xcodebuild -scheme Companion -destination "platform=iOS Simulator,id=$UDID" \
  -parallel-testing-enabled NO -jobs 2 CODE_SIGN_IDENTITY=- test)
(cd apple && xcodebuild -scheme Companion -configuration Release -destination 'generic/platform=iOS' \
  -jobs 2 CODE_SIGNING_ALLOWED=NO build)
(cd apple && xcodebuild -scheme CompanionMac -destination 'platform=macOS,arch=arm64' \
  -jobs 2 CODE_SIGNING_ALLOWED=NO build)
(cd android && mise exec -- gradle --max-workers=2 :assembleRelease :testDebugUnitTest :app:connectedDebugAndroidTest)
```

[Loopback and hardware checks](README.md#repeatable-tests) cover the worker.
