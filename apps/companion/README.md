# FujiMod Companion

The iPhone, iPad and Mac app listens for PC AUTO SAVE on the same Wi-Fi network as
the camera. The initial targets are X70 1.10 and X100T 1.11. Stock cameras
start each import from playback. Paired iPhones can also receive
encrypted JPEGs directly from a paired sender. Pairing on a physical device and
shooting-mode transfers on a camera still need qualification.

The instructions below describe the current build. For the next design, see
[Moving the prototype into Crux](#moving-the-prototype-into-crux), the
[product specification](SPEC.md) and the [binding decision](BRIDGE.md).

## Build

Use an Apple silicon Mac, Xcode with the iOS 18 or newer SDK, XcodeGen,
mise and Rust via rustup. From this directory run

```sh
mise install resvg@0.51.0
mise exec -- rustup target add aarch64-apple-ios-sim aarch64-apple-ios
cd apple
mise exec github:yonaskolb/XcodeGen@2.49.1 -- xcodegen generate
open Companion.xcodeproj
```

Use Companion for iOS 18 or later and CompanionMac for macOS 15 or later.
Both schemes share the SwiftUI sources and build the Crux core for their target.
Each renders the website’s [camera SVGs](../web/src/ui/camera-illustrations)
into the app bundle and builds the Rust static library before linking Swift.
The build script uses the Rust toolchain pinned in the repository’s mise.toml.
Run the Companion tests for the app bridge, navigation, clock parsing and location matching. For a device,
select a signing team and bundle identifier. Stock broadcast discovery also
requires an approved multicast capability on the identifier, a profile that
contains it and the build setting `ENTITLEMENT_FILE=Multicast.entitlements`.
See [Apple's local network guidance](https://developer.apple.com/documentation/technotes/tn3179-understanding-local-network-privacy).
The default build accepts a directed test offer without that entitlement.

## Android library

The [Kotlin binding](android/src/main/kotlin/com/fujimod/companion/CompanionCore.kt)
uses the same Rust application. The Android build produces an arm64-v8a
library for API 26 and up. It has no launcher or device adapters yet.

Use JDK 21, Gradle 9.8.0 and mise. Set `ANDROID_HOME` to an SDK with
platform 37, build tools 37.0.0 and NDK 29.0.14206865. From this directory run

```sh
mise exec -- rustup target add aarch64-linux-android
cd android
gradle --max-workers=2 assembleRelease testDebugUnitTest
```

Gradle invokes Cargo with the locked graph for both the Android shared
object and the host JNI tests. The release AAR in `build/outputs/aar/`
contains the Kotlin classes, consumer keep rules and the native library.
The host tests exercise the JVM binding without requiring a camera or
Android emulator. See [binding decisions and test coverage](BRIDGE.md).

## Photo info

Open an imported photo and tap Info. On new JPEG imports the receiver reads
exposure, lens, dimensions and film simulation when available from the same
bounded header used to identify the camera. The app uses the shared Fujifilm
MakerNote mapping and stores only selected fields in the local receipt.
Opening Info requires no additional Photos access. A missing or unsupported
header leaves the import details available. Existing receipts keep their
original information.

## Recipes

Open Recipes without pairing to create a local recipe or import a named JSON or
JSN file. The library searches names, films and authors. Custom film documents
with a base film are available for reference and JSON sharing. Imported settings
outside the editor, including processor overrides, stay in the file.

Edit changes the local copy. Remix saves a separate file for protected recipes
and credited originals, retaining the original author and source. My Recipes
includes remixes. Share QR uses the [FujiMod recipe format](../../crates/qr/README.md)
when the document fits. Share JSON remains available for larger documents.

The library stays on this device. Registration exposes the C1–C7 positions,
but neither photo receiver reads or writes camera recipes. Unavailable slots
have no confirmed assignment.

## PC AUTO SAVE

1. Enable Personal Hotspot on the iPhone. Start registration on Camera. Allow
   local network access. In PC AUTO SAVE SETTING on the camera, select the
   phone’s hotspot and enter its password. A shared trusted Wi-Fi network
   can also be used. The app never joins a network hosted by the camera.
   The camera announces itself and the app opens the PTP connection back
   to the camera over the same network.
   Check the destination name on both screens. This protocol checks names and
   source addresses but provides no cryptographic authentication.
2. Allow Photos additions. The app remembers one registered camera and
   resumes listening on launch until stopped. To change cameras, stop the
   receiver and choose Register camera in Camera settings.
3. For geotags, match the camera clock to the phone's local time and turn on
   Geotag photos before shooting. Leave it on until the import finishes.
   The app requests approximate location by default and enables background
   updates only during this session. iOS can suspend or terminate an app.
4. In PLAYBACK MENU, select PC AUTO SAVE and the registered destination.
   By default the receiver imports all unsaved photos and listens again.

### Photos

For a selective import, open **Photos → On Camera → Choose photos** before
step 4. This applies to the next offer only. The receiver reads up to 24
entries per page, newest first. It requests advertised thumbnails and shows
filenames when no preview is available. Selections carry across pages.
Choose Import to download the selected originals or Done to leave. The
receiver aborts after two minutes without input. The camera may time out
sooner. Unselected photos remain eligible for future automatic imports.

**Imported** shows local previews and receipts. New imports store the
Apple Photos identifier when available. Viewing a full-size photo or
changing its location requires read/write permission for that asset.
The filmstrip, swipes and arrow keys select adjacent imports. Tap the
image to hide or restore the controls. Swipe while the controls are hidden
to keep browsing. Pinch or double-tap to zoom and drag to pan. With read access the viewer requests
the full image on open. Otherwise the expand action asks for that access.
Cancel loading returns to the preview and ignores late image callbacks.
Move the map to position the crosshair before saving a location. This
changes the asset in Apple Photos. The receipt keeps the import-time
geotag status.

The Crux core matches the nearest usable fix within five minutes of capture,
with a reported horizontal uncertainty up to 5 km. Samples stay in memory and
are erased when geotagging stops. A match sets the location on the Photos
asset. The original bytes and the camera's location settings are unchanged.
The activity log records session events and available battery readings.
It excludes image contents and coordinates.

## Moving the prototype into Crux

**Build one complete interaction at a time.** Keep the real SwiftUI screens
available for design work throughout the migration. As each interaction
moves into Rust, retire its prototype state and exercise the same screen
with simulated or real camera responses.

### Starting point

The current Apple app already runs one [Crux application](core/src/lib.rs)
for its lifetime. Its tabs are Camera, Photos, Settings and Recipes. The
[offline library](core/src/recipes.rs) handles search, editing, protection,
remixing and export. Camera slot assignments are still unavailable. The
[Kotlin binding](android/src/main/kotlin/com/fujimod/companion/CompanionCore.kt)
exposes part of the same model. Android still needs Compose and device adapters.

The [interactive design study](https://fujimod-companion.pages.dev/docs/design/app/)
shows the target experience using linked SwiftUI captures and sample data.
Use it to review the interactions. The [four destinations](SPEC.md#four-destinations)
below are the planned replacement for the current tabs.

| Tab | Responsibilities |
| --- | --- |
| Camera | Pair and switch cameras, inspect connections and battery, set transfer and location behavior |
| Record | Open live view directly, change drive mode, adjust exposure and shoot |
| Review | Browse one camera, rate, flag, protect, select and import photos, inspect metadata and import history |
| Settings | Manage camera settings, C1–C7, the unified Library, custom films, Packs, sync, backup and restore |

### One event loop across platforms

Give each feature its own Rust model, events, update logic and view projection.
The root coordinates navigation, camera identity, capabilities and background
work. All features participate in the same loop.

```text
Tap, keyboard command, camera event or OS result
                    ↓
         Crux update(model, event)
           ├─ view(model) → SwiftUI or Compose renders a snapshot
           └─ effect → Rust service or OS adapter → result event
```

| Owner | Decisions and work |
| --- | --- |
| Crux | Destinations and routes per window, menu order, labels, action IDs and targets, enabled states and reasons, drafts, validation, warnings, confirmations, progress, cancellation and recovery |
| Shared Rust services | Camera protocols, file formats, codecs and durable storage. Crux decides when to request work. |
| Native adapters | Request permissions, scan or paste, access secure storage and location, publish to Photos or MediaStore, present system sharing and report outcomes |
| SwiftUI and Compose | Choose native controls, icons, layout, animation and accessibility APIs. Keep focus, scroll position, text composition and gesture progress local. |

If a decision changes what the user can do, where they go or what survives
a restart, put it in Crux. Rendering a snapshot must never repeat an effect.
Keep image bytes, live frames and credentials out of the view model.

### A screen contract that leaves room for design

For example, a proposed custom setting detail would expose these values.

```rust
struct CustomSettingDetail {
    identity: SettingIdentity,
    status: SettingStatus,
    primary_actions: Vec<Control>,
    secondary_actions: Vec<Control>,
    sections: Vec<SettingSection>,
    attribution: Attribution,
    compatibility: Compatibility,
    sharing: Sharing,
}
```

Crux supplies **Set as Current** and **Assign to C1–C7** as primary actions,
then **Remix**, **Protect** or **Unprotect**, and **Hide**. Each control carries
its action, label, icon role and availability. The shell forwards the action
from the current view. Rust rechecks that it still applies.

Moving an action into the primary group changes one Rust projection. SwiftUI
can stack the buttons for large text or show the detail beside the list on
iPad and Mac. Compose can use its own menu and layout. Give specialized
screens such as live view and conflict comparison their own view types.

### State that must stay independent

- **Selection and connections.** Each window selects a camera. Three other
  cameras can keep transferring while the user edits the selected one.
  Switching tabs or closing a detail leaves those sessions running.
- **Identity and location.** Give each setting and custom film a stable ID.
  Project one library row from the phone copy, camera copy and last confirmed
  common version. Preserve unrelated files with the same name.
- **Current setting and favorites.** C1–C7 reference library entries. Applying
  a setting leaves the slot map alone. Replacing C3 preserves its old entry.
- **Editing and compatibility.** Default the editor target to the selected
  body and its FujiMod capabilities. Changing target recomputes warnings
  while retaining every draft value, including unsupported choices.
- **Requests and results.** Track operation, camera and item identity.
  Reconcile confirmed writes with their original targets. A late reply must
  never complete a newer request or update the newly selected camera.

### Design Studio

Build a development-only scenario picker and launch argument into the native
apps. A scenario supplies initial data, a repeatable event sequence and
scripted camera or OS results. Run them through the production Crux update,
view projection, bindings and native screens. Simulate only the external
work. A designer should be able to open a state directly, interact with it,
reset it and compare the same state on every platform without a camera.

| Starting screen | Scenarios to keep available |
| --- | --- |
| Camera | No paired cameras, four paired cameras, simultaneous transfers, disconnect |
| Record | Live view, manual exposure, video recording |
| Review | 1,200 photos, 37 selected, active import, partial failure |
| Custom settings | Protected original, personal remix, incompatible film, seven conflicts, unavailable camera library |

Use the scenarios for native previews, UI tests and repeatable screenshots.
Refresh the public walkthrough from reviewed sample captures. Keep physical
camera qualification separate from simulated scenarios.

### First workflow and acceptance criteria

Use **Settings → Library → Evergreen → Set as Current** as the first
end-to-end design exercise. Start with a simulated camera in the studio.
Connect the real operation when the camera integration is ready.

1. Opening Evergreen shows its saved values without applying them.
2. On tap, Crux validates the target and capabilities, records the pending
   request, prevents duplicate taps and requests one camera operation.
3. The studio can return success, rejection, timeout or disconnect. On
   confirmation, update Current everywhere that displays this camera and
   change the button to Unselect in place. Keep C1–C7 unchanged.
4. On rejection preserve the confirmed value. If the outcome is unknown,
   refresh the camera state before retrying. Switch cameras while waiting
   and check that the reply stays with the original camera.
5. Replay the same scenario in Rust, Swift and Kotlin, then run it with the
   real adapter on a supported body. Remove the duplicate prototype logic.

Follow [the receiver contract](contracts/receiver.json) for each new flow.
Given the same capabilities, assert the same routes, action order, enabled
states, effects and outcomes. Check layout separately with native tests.
A new menu item using an existing control and effect should require no
handwritten shell changes. Evaluate generated Swift and Kotlin bindings as
the projections grow, using these tests to check any bridge migration.

### Implementation order

1. Add the studio and a fast SwiftUI preview and screenshot workflow.
2. Introduce the four destinations, camera registry and native components.
   Start Compose here so a second shell exercises the shared model early.
3. Migrate Library, detail, editing, attribution and remixing.
4. Add current setting, C1–C7, Packs, compatibility and two-way sync.
5. Bring pairing, transfer preferences and GPS into the new Camera screen.
6. Complete Review, selection, metadata and import history.
7. Complete Record, live view and camera controls.

Keep seamless X70 upload moving in parallel from day one. Preserve the
working receiver throughout. See the [hardware checklist](SPEC.md#3-test-real-connections-and-transfers-alongside-the-ui-work)
for the locked-phone, battery and uninterrupted shooting trials.

## Architecture

The [current bridge](BRIDGE.md) returns an immutable view and ordered
operations from the same update. Swift uses the C ABI and Kotlin uses JNI.
Both send typed inputs as JSON to the same Rust dispatcher. The shell
serializes inputs and executes each operation once. See the
[architecture decision](SPEC.md#crux-application-architecture).

The Apple shell owns one long-lived Rust application. UI events, worker
events and permission results pass through Crux. The model in
[app.rs](core/src/app.rs) owns navigation, registration, receiver lifecycle,
history, location matching and photo selection. [presentation.rs](core/src/presentation.rs)
projects native destinations, actions, settings sections and detail state.
The worker borrows the same application for each receiving session.

### Receiver and platform adapters

A paired session listens on TCP 55743 and never falls back to PC AUTO SAVE.
Each side contributes fresh randomness for an HKDF-SHA256 session key.
ChaCha20-Poly1305 authenticates the receiver before the sender offers metadata.
The receiver requests a JPEG only when it has no valid matching receipt.

Crux requests additional execution time during a transfer. The Apple shell
releases the system task when the transfer ends or time expires. Waiting for
the next shot holds no task. Geotagging remains an independent opt-in.

[Session.swift](apple/Sources/Session.swift) interprets commands and publishes
immutable snapshots. The shell links a static library through a JSON/C
interface. Swift Codable enums carry typed events and effects. Menu actions
are opaque IDs. The core orders metadata rows, supplies adjacent preview IDs
and decides which controls to show. The renderer handles gesture movement,
native transitions, date and size formatting, and image decoding. The core
matches each authorization, image load and location write to a request ID
so a canceled request cannot finish a later attempt on the same photo.

Platform adapters provide location, Photos access, preference
storage and the synchronous PhotoKit publication callback. Rust stages
and commits receipts and restores the library off the UI thread. Progress
frames carry a library revision so unchanged receipts stay out of the bridge.
The Rust worker uses
[fuji-wireless](../../crates/fuji-wireless/README.md) for discovery and transfers.
The Kotlin binding projects camera and menu state. Android still needs
a Compose shell and platform integrations.

Each completed file requires a PhotoKit commit and a receipt keyed by camera
name, filename, capture date and size. A failed file starts from byte zero
on the next offer. Before adding a resource, the Photos adapter gives Rust
the reserved identifier to persist in a separate `.publishing` receipt.
A successful transaction promotes it to `.saved`. An explicit failure
removes the reservation. Deleting a photo outside the app leaves its receipt.

If the app stops during publication, it checks the exact asset on relaunch
when authorized. Until confirmed, the receiver withholds acknowledgment and
declines a repeat of that shot. Other live offers can proceed. With add-only
access, **Check Photos** requests read access. **Allow Reimport** releases
that attempt for the next offer after one last lookup. If Photos cannot
verify an existing copy, reimporting may duplicate it.

## Repeatable tests

Run the Companion scheme on a simulator. The unit tests check the Swift
bridge and location matching. The UI tests exercise photo sources,
navigation, Settings and the viewer. Use the local peer below to import
at least two distinct JPEGs before running the viewer tests.

Use separate runs for the two Photos authorization states. With add-only
access, run `testCancelPendingPhotoRequest`. With read/write access, run
the full-size and location tests. The round-trip test runs only in the
simulator. It uses the most recent import if it is an untagged photo from
`FUJIFILM-X70-TEST`, adds a location, verifies the readback and removes it.

For an isolated simulator with the app installed and test photos imported,
set `UDID` to the simulator identifier. Run from `apple` with XcodeGen's
project already generated.

```sh
xcrun simctl privacy "$UDID" grant photos com.fujimod.companion
xcodebuild -scheme Companion -destination "platform=iOS Simulator,id=$UDID" \
  -parallel-testing-enabled NO -jobs 2 CODE_SIGN_IDENTITY=- test
```

The cancellation UI case requires an add-only session, so it skips when
full access is granted. The bridge test checks cancellation, retry and a
late permission result regardless of simulator access.

From `core`, with PC AUTO SAVE ports free, run

```sh
cargo test --locked --all-targets
cargo test --locked --example camera -- --ignored --nocapture
cargo clippy --locked --all-targets -- -D warnings
```

The second command runs real sockets through the app's C interface. It sends
two entries, imports one selected multi-part object and offers it again.

For the Photos test, use a JPEG you own. Start registration, then substitute
the phone's Wi-Fi IPv4 address (127.0.0.1 on a simulator) and the destination
printed by the first command. Keep the Mac and device in the same time zone.

```sh
cargo run --locked --example camera -- "$PHONE" register
stamp=$(date +%Y%m%dT%H%M%S)
cargo run --locked --example camera -- "$PHONE" "$DESTINATION" "$JPEG" "$stamp" 0
cargo run --locked --example camera -- "$PHONE" "$DESTINATION" "$JPEG" "$stamp" 0
```

Expect one asset and zero image bytes on the repeat. Check the location and
capture time in Photos. For a stale-clock test, send a date from last year
and check that the current location was omitted.

For a selective import, tap Choose photos, then run

```sh
cargo run --locked --example camera -- gallery "$PHONE" "$DESTINATION" "$(date +%Y%m%dT%H%M%S)" "$JPEG" "$OTHER_JPEG"
```

Select one thumbnail. Verify that only the corresponding original is sent
and that Imported shows the new receipt.

### Transfer while shooting on the simulator

Use an isolated, signed Debug simulator build with Photos additions allowed.
From `core`, set `UDID` and `JPEG` and run

```sh
app=com.fujimod.companion
xcrun simctl launch --terminate-running-process "$UDID" "$app" -LiveTestPeer YES -receive YES
data=$(xcrun simctl get_app_container "$UDID" "$app" data)
peer="$data/Library/Caches/Peer/RECEIVE.BIN"
```

With the receiver running and the app open, send the same photo twice.

```sh
stamp=$(date +%Y%m%dT%H%M%S)
mise exec -- cargo run --locked --example live -- 127.0.0.1 "$peer" "$JPEG" "$stamp" DSCF0001.JPG
mise exec -- cargo run --locked --example live -- 127.0.0.1 "$peer" "$JPEG" "$stamp" DSCF0001.JPG
```

Expect one original in Photos and zero image bytes on the second offer.

To test interruption, start with add-only access and repeat the launch
with `-InterruptAfterSave YES` and a new capture timestamp. The Debug
simulator peer exits after Photos saves the first new original, before
acknowledging it. Relaunch without the flag. Check that Camera shows the
interrupted filename, the same offer is declined and a different filename
still transfers. Grant Photos read access and relaunch. Offer the first
shot again with the original timestamp. Expect one saved receipt for
that shot and zero image bytes sent.

For the explicit retry path, repeat the interruption with the simulator
peer and filename `DSCF8181.JPG` while keeping add-only access. Run
`testReleaseInterruptedTestPeerOffer` with only this one offer pending.
The action removes its hold. Check for an existing copy in Photos before
resending the original.
The test uses its own Keychain entry and bypasses stock registration.
Only the Debug simulator exports a test key to this directory. The file
contains a 32-byte secret
and four destination address bytes. Keep it inside the test sandbox and
out of logs, backups and version control. Relaunch without the test argument
to return to PC AUTO SAVE.

On an iOS 27.2 simulator, five JPEGs arrived with matching bytes and geotags
after 45 seconds with Settings in front and simulated location updates on.
With geotagging off, a separate offer waited until the app returned to the
foreground. Repeat both conditions on hardware before relying on background
delivery.

### Pair an X70 with an iPhone

Use an X70 with FujiMod shooting-mode transfers and QR pairing support.

1. In Settings → Personal Hotspot, turn on Allow Others to Join and
   Maximize Compatibility when available. The [X70 uses 2.4 GHz](https://fujifilm-dsc.com/en-int/manual/x70/X70_OMW_EN_S_F_02.pdf#page=158).
   [Apple’s compatibility mode](https://help.apple.com/pdf/security/en_US/apple-platform-security-guide.pdf#page=204)
   selects that band with WPA2. On Camera, choose Pair Camera. If a stock
   receiver is running, stop it and choose Pair Camera in Camera Settings.
2. Enter the iPhone’s hotspot name and Wi-Fi password. Show QR Code creates
   a fresh transfer secret. Keep the code private. It contains the network
   credentials and a reusable key that can impersonate either device.
3. On the camera choose DRIVE → QR CODE SCANNER. Frame the code, review
   the network and choose PAIR. When the camera confirms, tap Done on the
   phone. This saves the secret in Keychain and requests Photos access.
   Going back discards the unsaved key. The app never stores the Wi-Fi
   password in preferences, Keychain or session activity.
4. With the app open, shoot two JPEGs in succession. Verify both originals
   in Photos. Stop receiving before choosing Forget Camera in Camera Settings.
   Forget removes the iPhone’s trust key. The camera retains its own copy.

The phone keeps one active pairing. The QR goes from phone to camera.
Tapping Done records the user’s confirmation of the scan. A successful
authenticated transfer verifies the connection. Until an imported Fujifilm
JPEG supplies a model, the app uses a generic name. A recognized model
selects its matching illustration. The model is a display label only.
Each pairing has a separate receipt scope, so forgetting a camera and
pairing it again can import previously received files again.
Actual hotspot association and locked-phone delivery still need a device trial.

### Pairing wire format

The camera scans the ASCII prefix `FM1:` followed by unpadded base64url of
the following fields in order. A single byte counts the UTF-8 network name
(1–32 bytes), followed by the name. Another byte counts the WPA2 password
(8–63 printable ASCII bytes), followed by the password. The last 32 bytes
are the random transfer key. The camera uses the hotspot gateway as the
destination. This is a dedicated pairing code, separate from recipe links.
The QR contents and the camera’s saved pairing are sensitive.

## Locked phone and battery trial

Use a physical iPhone, unplugged and disconnected from the debugger. Grant
permissions in the foreground first. Start geotagging and wait for a location
update in Session activity. Lock the phone and leave it stationary. From
the Mac, send another JPEG after a delay. Use a fresh capture time for each
trial, for example

```sh
sleep 900
cargo run --locked --example camera -- "$PHONE" "$DESTINATION" "$JPEG" "$(date +%Y%m%dT%H%M%S)" 0
```

Compare the peer's completion time, the save in Session activity and the
time the phone was unlocked. A first delivery after unlock counts as a miss.
Repeat at rest and while moving, with geotagging off and on. Compare equal
duration idle, location-only, receiver-only and combined runs at the same
screen state, signal strength, shot count and file sizes. Record elapsed
time, missed transfers and battery change from the phone. Measure camera
battery separately once a shooting-mode sender is available. A simulator
cannot establish locked-device reliability or battery drain.
