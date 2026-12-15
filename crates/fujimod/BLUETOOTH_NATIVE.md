# Native Bluetooth setup

The optional `camera-ble` feature exposes `camera::ble_native` using btleplug
0.13.5 and Tokio. Keep its asynchronous work on a running Tokio runtime and
keep that runtime alive for notifications. The application owns permissions,
Bluetooth availability and lifecycle recovery. Building an adapter does not
qualify a camera model, firmware, connection mode or platform workflow.

## Shared central

After permission and runtime setup, call `ble_native::adapters(timeout).await`
and select the application's adapter. Use one owner per adapter.
`Platform::new(adapter, Limits::default())` implements
[`BlePlatform`](../fuji-bluetooth/src/workflow.rs) for basic registration and
reconnection. For secure cameras supply an OS verifier through
`Platform::with_bonds(adapter, limits, verifier)`. Pass the platform to
`workflow::connect_registered` and persist the returned camera registration.
The platform's `GattClient` also works with the SDK's existing shutter,
settings and Wi-Fi workflows.

The native client implements [clock and location synchronization](../fuji-bluetooth/SYNC.md).
It waits for either prompt under one deadline. Canceling this wait leaves
queued values intact. Subscribing again to the same service, characteristic
and mode reuses the subscription. Cleanup removes queued values for that
characteristic after the platform confirms unsubscription. The adapter
drains buffered traffic before subscribing again. The platform supplies
no subscription generation identifier, so a delayed event can still arrive
after a new subscription starts.

The scanner drops pre-scan events and keeps one discovery session open
across nonmatching observations. Scans stop on a match, timeout or error.
It checks the reported power state before discovery. Android may report an
unknown state, so check permission and power in the shell too.

Use one operation at a time. The adapter checks successful service discovery,
requires unambiguous characteristics and subscription modes, routes notifications
by service and characteristic, and bounds retained values across all queues.
Writes use a response and fit a single ATT payload. An oversized name is rejected
before registration writes. A canceled or failed transport operation requires
reconnection. Never retry a write with unknown outcome automatically.
Call `BlePlatform::disconnect` explicitly. Dropping a connection or scan schedules
best-effort cleanup on its Tokio runtime. Keep that runtime alive. Failed or abandoned
cleanup retires the adapter owner. A backend reporting that a connection
is already closed must also confirm disconnection before the owner is reusable.

Match `Error::PermissionDenied`, `PoweredOff`, `Disconnected` and
`AdapterRetired` when handling native failures. If a scan or connection
attempt fails and cleanup also fails, the adapter returns
`Error::OperationAndCleanup`. Registration exposes these separately as
`WorkflowError::cause` and `WorkflowError::cleanup_error`. The
[lifecycle tests](tests/ble_native/lifecycle.rs) exercise cancellation,
shutdown and reconnect with scripted peripherals.

On a desktop with Bluetooth permission the following example scans once and
prints only the advertisement kind. It makes no camera connection.

```sh
cargo run -p fujimod --features camera-ble --example camera_ble -- 0
```

## Apple platforms

Include `NSBluetoothAlwaysUsageDescription` in the application Info.plist with
an explanation of the Bluetooth use. Deployment targets earlier than iOS 13
also need `NSBluetoothPeripheralUsageDescription`. A sandboxed macOS app needs
`com.apple.security.device.bluetooth`. Handle denied permission and powered-off
Bluetooth before starting a workflow. See Apple's [usage-string requirements](https://developer.apple.com/documentation/bundleresources/information-property-list/nsbluetoothalwaysusagedescription)
and [Bluetooth entitlement](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.device.bluetooth).

btleplug shares its CoreBluetooth backend across macOS and iOS. Its macOS
command-line examples may depend on the terminal application's Bluetooth
permission. CoreBluetooth uses opaque peripheral identities. Keep those
identities platform-local. Background scanning and reconnection require
separate application lifecycle design and testing. See the pinned
[btleplug platform notes](https://github.com/deviceplug/btleplug/blob/1af8299c291f24fca68dfb6b7ef1b5c0475892e1/README.md).

## Android

Rust compilation alone does not package the Java classes required by JNI.
Build and include the Android library from the same btleplug revision. The
[pinned Gradle module](https://github.com/deviceplug/btleplug/blob/1af8299c291f24fca68dfb6b7ef1b5c0475892e1/src/droidplug/java/build.gradle)
uses compileSdk 34, minSdk 24 and Java 8 source/target compatibility. Its
[settings](https://github.com/deviceplug/btleplug/blob/1af8299c291f24fca68dfb6b7ef1b5c0475892e1/src/droidplug/java/settings.gradle)
select Android Gradle Plugin 8.7.3 with Google and Maven Central repositories.
Use the matching Gradle wrapper and an AGP-compatible JDK. The `testJar` task
produces a classes-only JNI jar. Packaging an AAR also carries the manifest.

Include both `com.nonpolynomial.btleplug` classes and the vendored
`io.github.gedgygedgy` support classes from that module's
[Java sources](https://github.com/deviceplug/btleplug/tree/1af8299c291f24fca68dfb6b7ef1b5c0475892e1/src/droidplug/java/src/main/java).
Version 0.13.5 vendors this support code and uses Rust `jni` 0.22. Preserve
both package trees in R8/ProGuard with the upstream keep rules. Call
`btleplug::platform::init(&mut jni::Env)` before creating the adapter, from a
thread whose context class loader can see the application classes. A native-
attached thread must first receive the application class loader. See the
[pinned initializer](https://github.com/deviceplug/btleplug/blob/1af8299c291f24fca68dfb6b7ef1b5c0475892e1/src/droidplug/mod.rs)
and [JNI loader](https://github.com/deviceplug/btleplug/blob/1af8299c291f24fca68dfb6b7ef1b5c0475892e1/src/droidplug/jni/mod.rs).

Request runtime `BLUETOOTH_SCAN` and `BLUETOOTH_CONNECT` permissions on Android
12 and later. Older Android scanning requires the legacy Bluetooth permissions
and applicable location permission. The library manifest does not request
runtime consent. Use `neverForLocation` only when the application can make that
assertion, as it can filter advertisements. Geotagging needs its own location
permission. Follow the [Android permission guide](https://developer.android.com/develop/connectivity/bluetooth/bt-permissions).

## Linux

Run BlueZ with a usable, powered adapter and access to its system D-Bus service.
The Linux backend depends on `bluez-async` and `dbus`. The feature
builds the bundled D-Bus client library with a target C compiler. Grant the
application access to the system bus.
See the [pinned dependencies](https://github.com/deviceplug/btleplug/blob/1af8299c291f24fca68dfb6b7ef1b5c0475892e1/Cargo.toml).

BlueZ combines discovery filters across clients. Post-filter advertisements in
the application even when supplying service UUIDs to scanning. The upstream
[Linux caveat](https://github.com/deviceplug/btleplug/blob/1af8299c291f24fca68dfb6b7ef1b5c0475892e1/README.md#scan-filtering-on-linux-bluez)
also notes that UUID filtering can omit service-data advertisements.

### Test without a radio

On Debian with `dbus-daemon`, `libglib2.0-bin`, `python3-dbusmock` and
`python3-gi`, run the example against a simulated BlueZ service. The script
starts its own bus, checks the powered-off case, presents a cached device,
publishes a fresh advertisement and verifies discovery cleanup.

```sh
cargo build --locked -p fujimod --features camera-ble --example camera_ble
sh crates/fujimod/tests/bluez.sh target/debug/examples/camera_ble
```

## Secure camera connections

btleplug 0.13.5's portable [Peripheral API](https://github.com/deviceplug/btleplug/blob/1af8299c291f24fca68dfb6b7ef1b5c0475892e1/src/api/mod.rs)
has no explicit pairing, bond-state or encryption-verification operation.
A successful GATT connection does not establish those properties. OS pairing
prompts or a platform-specific bond adapter may be necessary. Preserve
unverified security state and refuse workflows that require a confirmed bond.
Do not infer authentication from a camera name, address or successful read.

Fuji Bridge's [shared protocol](https://github.com/Th0rgal/fuji-bridge/blob/66721e82345b637f8c1e045cc381708189dcf859/crates/fuji-core/src/ble.rs)
recognizes insufficient encryption/authentication as pairing pending. Its
[Linux adapter](https://github.com/Th0rgal/fuji-bridge/blob/66721e82345b637f8c1e045cc381708189dcf859/crates/fuji-daemon/src/ble_linux.rs)
queries BlueZ's `Paired` property directly. These are useful integration
boundaries, and do not supply a portable btleplug bond guarantee. Native
platform adapters remain responsible for OS consent and security evidence.
