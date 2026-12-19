# Fujimod Companion

The iPhone, iPad and Mac app listens for PC AUTO SAVE on the same Wi-Fi network as
the camera. The initial targets are X70 1.10 and X100T 1.11. Stock cameras
start each import from playback. Paired iPhones can also receive
plaintext JPEGs over a connection authenticated with the pairing key. Pairing on a physical device and
shooting-mode transfers on a camera still need qualification.

The instructions below describe the current build. For the next design, see
[Moving the prototype into Crux](#moving-the-prototype-into-crux), the
[product specification](SPEC.md) and the [binding decision](BRIDGE.md).

## Camera models

The shared [product catalog](../web/data/cameras.json) supplies the website and
Companion. Crux embeds it for offline use. The picker sorts by announcement month
and derives illustration names from the display name by replacing spaces with
hyphens. Each model needs a matching [camera illustration](../web/src/ui/camera-illustrations/).

Record the highest Wi-Fi standard in `wifi`, the Bluetooth LE version in
`bluetooth_le`, and the preferred Fujifilm app in `preferred_app`. Omit unknown
fields. App compatibility and radio capabilities are independent.

## Developer Preview

[Build a feature across both shells](CONTRIBUTING.md) · [Android setup](#android-library)

Install the [companion tools](mise.toml) once from the repository root.
The app inherits the repository toolchain and adds resvg, Java, Gradle
and, on macOS, XcodeGen.

```sh
cd apps/companion
mise install
```

Run the following tasks from this directory or the repository root.
On an Apple silicon Mac with Xcode and an installed iOS simulator, the
launchers generate the Swift bindings and Xcode project and open Evergreen
in Debug Design Studio. No camera or signing team is needed.

```sh
mise run companion-ios
mise run companion-mac
STUDIO=timeout mise run companion-ios
```

The iOS launcher prefers an already booted iPhone. Set `UDID` to select
a specific simulator, including iPad. Use the hammer menu to change the
next camera response. Run without the Studio argument in Xcode to test
the receiver.

Back out of Evergreen to browse 12 settings and custom films. **On Camera**
shows the selected camera’s sample library, including films outside C1–C7.
Back out again to open C1 directly on the X70. **Cinematic Gold** is a protected
original and C3 **Late Summer** is a personal remix. Editing in Studio only
changes session memory. Reset Scenario restores the sample collection.

Open **Camera** for an incoming X70 JPEG. Pause and resume it here or in
**Review**. The saved badge appears on the matching filename after completion. Switch cameras
during a transfer to inspect another camera without stopping the first. Return
to Evergreen and reset the scenario to replay the initial offer.

| Studio camera | Simulated connection                      | Location          |
| ------------- | ----------------------------------------- | ----------------- |
| X70           | Fujimod on the phone hotspot              | Sent to camera    |
| X100T         | PC AUTO SAVE on the home network          | Applied on import |
| X100VI        | Bluetooth and Wi-Fi on the camera hotspot | Off               |
| X-T5          | Offline, with cached thumbnails           | Off               |

Review groups a dozen photographs by date per camera. Tap a photo to rate
or protect it. Tap **Select** to open the bottom bar. **Select All** selects
every photo matching the current filter. Switching filters clears the selection.
**Import** skips saved photos. **Trash** asks for confirmation and removes
only unprotected samples from this camera. Reset Design Studio to restore them.
Try an import on X100T while the X70 transfer is active.
The [Studio album](core/src/preview.rs) advances in memory. No files are
transferred or saved to a system photo library in these scenarios.

The Debug app uses existing [playback photographs](../web/public/features/playback/img)
from Unsplash via Lorem Picsum. See the [playback credits](../web/src/features/playback/PlaybackDemo.tsx).
These illustrate the sample settings and do not simulate image processing.

### Continuous integration

Run each suite from the repository root after the [Apple](#build) or
[Android](#android-library) setup.

| Command                           | Coverage                                                                                                                       |
| --------------------------------- | ------------------------------------------------------------------------------------------------------------------------------ |
| `mise run companion-test`         | Rust formatting, Clippy, core tests, PC AUTO SAVE loopback and both binding generators                                         |
| `mise run companion-test-apple`   | Regenerate bindings, run XCTest and XCUITest on an iPhone simulator, then build the Mac app. Set `UDID` to choose a simulator. |
| `mise run companion-test-android` | Host JNI tests, release AAR and Compose tests on a running arm64 or x86_64 emulator                                            |

The [CI planner](../../scripts/ci/companion.ts) compares the tested merge to
its base. It uses Cargo metadata from both revisions to find local dependencies,
including transitive and removed crates. A change to the core, one of those
crates or shared build configuration runs all three suites. Shell changes
select that platform. Shared illustrations and playback photos select both
platforms. Documentation and unrelated changes skip the companion suites.

Run `mise exec -- node scripts/ci/companion.ts origin/main` to inspect the
selection for committed changes on a branch rebased on main. Missing base
or dependency information runs all suites. The required check fails if a
selected job fails, is canceled or is skipped. UI tests exercise behavior
without comparing screenshots. See [platform checks](BRIDGE.md#verification)
for details.

## Build

Use an Apple silicon Mac with Xcode and the iOS 18 or newer SDK.
To open the project in Xcode, run these commands from this directory.

```sh
mise install
mise exec -- rustup target add aarch64-apple-ios-sim aarch64-apple-ios
cd apple
./generate.sh
open Companion.xcodeproj
```

Run `./generate.sh` again whenever the shared Rust event, effect or view types change.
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

The [Compose Studio app](android/app/src/main/kotlin/com/fujimod/studio/MainActivity.kt)
runs the same Crux application as SwiftUI through the [Kotlin binding](android/src/main/kotlin/com/fujimod/companion/CompanionCore.kt).
The app is Debug-only and uses simulated cameras. Its library resets when
the process exits. The release artifact is an arm64-v8a library for API 26
and up. It excludes the simulated cameras and sample photos.

Set `ANDROID_HOME` to an Android SDK with platform 37, build tools 37.0.0,
platform tools and NDK 29.0.14206865. Start one arm64 Android emulator
(API 26 or later). From this directory run

```sh
mise install
mise run companion-android
```

The task installs the Rust target, uses the JDK and Gradle pinned in [mise.toml](mise.toml),
generates the Kotlin bindings and installs Fujimod Studio. Set `ANDROID_SERIAL`
to select a specific test device. Open the wrench menu to change the next
simulated reply. Try Set as Current, then switch cameras and return to the
first camera. The first camera shows **Current on X70**.

For the Android checks run from this directory

```sh
mise exec -- rustup target add aarch64-linux-android
cd android
mise exec -- gradle --max-workers=2 :assembleRelease :testDebugUnitTest
mise exec -- gradle --max-workers=2 :app:connectedDebugAndroidTest
```

The first Gradle command builds the release AAR in `build/outputs/aar/`
and runs host JNI tests without an emulator. The second runs the
[Compose tests](android/app/src/androidTest/kotlin/com/fujimod/studio/StudioTest.kt)
on connected test devices. Use a dedicated emulator because the runner
installs and removes its test app. See [binding decisions and test coverage](BRIDGE.md).

## Photo info

Open a photo in Review → Import History. On new JPEG imports the receiver reads
exposure, lens, dimensions and film simulation when available from the same
bounded header used to identify the camera. The app uses the shared Fujifilm
MakerNote mapping and stores only selected fields in the local receipt.
Reading the metadata requires no additional Photos access. A missing or unsupported
header leaves the import details available. Existing receipts keep their
original information.

## Custom settings

Open Settings → Library without pairing to create a local recipe or import a named JSON or
JSN file. The library searches names, films and authors. Custom film documents
with a base film are available for reference and JSON sharing. Imported settings
outside the editor, including processor overrides, stay in the file.

Edit updates a writable setting in place. Remix creates a new editable copy of
any custom setting, including an existing remix. It records the parent file and
retains the original author and source. Protected settings only offer Remix. Mine
includes remixes. Share QR uses the [Fujimod recipe format](../../crates/qr/README.md)
when the document fits. Share JSON remains available for larger documents.

The library stays on this device. Registration exposes the C1–C7 positions,
but neither photo receiver reads or writes camera recipes. Unavailable slots
have no confirmed assignment.

## Apple build settings

Run `sh apple/generate.sh` to generate one Xcode project. Open the Companion
scheme for both simulator development and Archive. Release builds for a
physical iPhone use `com.openfugaku.companion` and its delivery extension.
For local signing settings copy `apple/Local.example.xcconfig` to
`apple/Local.xcconfig` and set the team there. Both targets include the
same optional file. Signing keys stay in Keychain.

Internal builds can set `COMPANION_DIAGNOSTICS_PLIST` to an ignored
`apple/Diagnostics.local.plist` containing two strings, `endpoint` (an HTTPS
URL) and `writeKey`. The app embeds these values. Use a write-only
credential and keep it out of public builds. Omit the setting to disable
uploads. Local connection history works either way.

## PC AUTO SAVE

Companion listens when you open it. Allow Photos additions and local
network access. **Pause** and **Resume** control all cameras. An explicit
pause persists across launches. The app remembers multiple PC AUTO SAVE
cameras alongside QR pairings.

On iPhone, **Destination Name** defaults to the hotspot name saved when
generating the pairing QR code, or `iPhone-` and six receiver ID characters
if unavailable. Tap **Destination Name** to set one name for all cameras or
**Camera IP** to set the address for just the selected camera. Tap **Done**
or leave the field to save. Clearing the name restores the default. Clearing
the address restores automatic discovery. Companion replaces spaces with hyphens and
limits the destination to 26 printable ASCII characters. The Wi-Fi name
in the QR code stays unchanged. Register the new destination on the camera
after changing names.

1. Enable Personal Hotspot on the iPhone or use a shared trusted network.
   In PC AUTO SAVE SETTING on the camera, select the same network and
   enter its password. Leave Companion open.
2. Check the destination name on both screens and tap **Allow** on the
   phone for each new camera. Registration checks names and source
   addresses without cryptographic authentication.
3. For geotags, match the camera clock to the phone's local time and turn on
   **Geolocation → Record and Tag Later** before shooting. Leave it on until the import finishes.
   The app requests approximate location by default and enables background
   updates only during this session. iOS can suspend or terminate an app.
4. In PLAYBACK MENU, select PC AUTO SAVE and the registered destination.
   On iPhone and iPad, tap **Review Photos** or **Import All New** after the
   camera connects. **Automatically Import New Photos** enables unattended
   PC Auto Save. Mac continues to import automatically by default.

### Geolocation on Apple devices

All three enabled modes request background location updates to help
Companion keep listening for photos, including while the screen is locked.
The operating system can still suspend the app. **Off** stops updates,
clears the session track and cancels pending sends.

| Mode | Send updates as you move | Save a track on the phone |
| --- | --- | --- |
| Push to Camera | Yes | No |
| Record and Tag Later | No | Yes |
| Both | Yes | Yes |

The track stays in memory. At import, the nearest usable location within
five minutes of capture sets the Photos asset location. The original stays
intact. Switching to Push to Camera also discards the track.

For paired shooting, turn on GEOTAGGING and AUTO IMAGE TRANSFER on the X70.
Enable Fujimod Sync receiving on the phone and select **Push to Camera** or **Both**.
The camera joins the phone's hotspot and opens an idle Sync connection.
It announces readiness once. The phone pushes its latest usable fix if
it is at most one minute old, then sends new samples as they arrive.
The camera sends no location requests. Each push is authenticated and
visible to anyone who can observe the stream. Use a trusted hotspot.

Shooting takes priority. Sync reconnects after the transfer queue drains.
Off and Record and Tag Later send no coordinates and close the idle connection
to save camera power. If you switch back to Push to Camera or Both while
disconnected, updates resume on the next Sync connection. Restarting the
camera also reconnects.
Allow time for the first fix before shooting. Sync never sends the import track.

PC AUTO SAVE imports use the local track only. In the X70 1.10 emulator,
`the_x70_accepts_location_during_pc_auto_save` sent property `0xd500` during
an import and verified an unchanged original. The camera accepted and stored
the property. The position snapshot stayed unchanged during the transfer
and at the check five seconds later.

For an unpaired camera, enable GEOTAGGING on the X70, start WIRELESS
COMMUNICATION and join the camera's Wi-Fi network. Use only a trusted
network. Camera Remote checks a reported X70 name without authentication
or encryption. It requires a separate connection from PC AUTO SAVE and
paired delivery. The phone cannot wake a disconnected camera. If the
camera exits wireless mode, reconnect before expecting another update.

The [experimental Wi-Fi exchange](../../crates/fuji-wireless/GEOTAG.md)
sends the first fresh fix and updates after movement. It uses UTC sample
time, rejects fixes older than one minute and sends at most once per
ten seconds within a mode. It keeps only the newest pending fix during
a transfer. Confirm embedding in a subsequent original before importing
it. The timestamp convention and handshake still need hardware verification.

Location Accuracy sets desired accuracy and minimum movement for recording.
Battery Saver requests 1 km and 200 m, Balanced requests 100 m and 50 m,
and High Accuracy requests 10 m and 10 m. These are requests to Core
Location. Approximate access remains valid. Long gaps between samples
can leave photos without a match. Selecting Off does not clear a location
already sent to the camera.

### Review

Select the registered camera. On iPhone and iPad, open **Review** before
or after starting PC AUTO SAVE. The connected offer waits up to two minutes
for your choice. With automatic import enabled, open Review before connecting
to choose photos. Review starts a gallery on the selected camera. Switching
tabs keeps an open gallery on that connection. Pause on the Camera tab
releases the session. Idle timeout and connection loss can also end it.

Review stores camera thumbnails in the system cache. Reopening the gallery
checks the current file metadata before reusing a thumbnail. The camera can
still supply new rating metadata. Companion evicts the least recently used
previews to stay within 128 MiB and 4,096 files. The import history and Photos
originals are separate from this cache.

Scroll for more photos. **Rating** combines **At Least**, **Exactly** or
**At Most** with a star count. **No Stars** includes photos with no readable
rating. Local ratings override camera ratings in Review. The stock X70
Camera Remote service supplies the camera rating in the original JPEG header
when present. PC AUTO SAVE can only show ratings available from the thumbnail,
the saved import or a local edit.

**Select All** includes every match on the camera, even beyond the loaded
grid. Switching filters clears the selection. **Import** skips saved originals.
Trash in connected Review directs you to the camera’s playback menu. Stock
X70 1.10 refuses wireless deletion over both Camera Remote and PC AUTO SAVE
in the emulator, even after importing the original.

Saved means Companion recorded a successful import. It matches the camera,
filename, capture timestamp and original byte count. Review also checks
linked camera connections when the timestamp is present. Independently
imported photos and subsequent deletions in Photos are outside that history.

Import History groups photos by import run. Starting another import creates
a separate group, even for the same camera in the same minute. A receipt
requires both the run ID and its start time to appear in history or count
as saved. Tap a photo for its preview and metadata. Open Original asks for
access to Photos and enables location updates on editable assets.

At the end of a Fujimod Sync run, a connected camera can offer to remove
the JPEGs just imported. Companion checks that Photos can still find the
assets before sending a confirmed request. Keep Originals or let the
prompt expire to leave the files on the SD card. Camera removal targets
only the matching JPEG. RAW files stay on the camera.

## Moving the prototype into Crux

**Build one complete interaction at a time.** Keep the real SwiftUI screens
available for design work throughout the migration. As each interaction
moves into Rust, retire its prototype state and exercise the same screen
with simulated or real camera responses.

1. [Establish the architecture](#1-establish-the-architecture)
2. [Define exactly what Crux owns](#2-define-exactly-what-crux-owns)
3. [Model screens semantically](#3-model-screens-semantically)
4. [Build a permanent Design Studio](#4-build-a-permanent-design-studio)
5. [Migrate one complete workflow at a time](#5-migrate-one-complete-workflow-at-a-time)
6. [Preserve flexibility in the underlying data model](#6-preserve-flexibility-in-the-underlying-data-model)
7. [Make cross-platform parity enforceable](#7-make-cross-platform-parity-enforceable)

See [how the bridge works](BRIDGE.md) and the [implementation order](#implementation-order).

### Starting point

| Component                                                                        | What works today                                                                                 |
| -------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------ |
| [Crux application](core/src/lib.rs)                                              | One app for the lifetime of the process, with a Rust model, update function and shared actions   |
| [SwiftUI shell](apple/Sources/Companion.swift)                                   | Camera, Record, Review and Settings. Record is a placeholder for live view                       |
| [Receiver](core/src/connection.rs)                                               | Permission handling, import lifecycle, saved receipts and recovery                               |
| [Offline library](core/src/recipes.rs)                                           | Search, editing, protection, remixing and export. Camera slot assignments are still unavailable. |
| [Kotlin binding](android/src/main/kotlin/com/fujimod/companion/CompanionCore.kt) | Generated views, JNI and the Compose Studio shell. Physical device services remain open.         |
| SwiftUI prototype                                                                | Separate design study with simulated behavior                                                    |

The [interactive design study](https://fujimod.com/docs/design/app/)
shows the target experience using linked SwiftUI captures and sample data.
Use it to review the interactions. The [four destinations](SPEC.md#four-destinations)
below describe the intended scope of the new tabs.

| Tab      | Responsibilities                                                                                      |
| -------- | ----------------------------------------------------------------------------------------------------- |
| Camera   | Pair and switch cameras, inspect connections and battery, set transfer and location behavior          |
| Record   | Open live view directly, change drive mode, adjust exposure and shoot                                 |
| Review   | Browse one camera, rate, protect, select, import and delete photos, inspect metadata and import history |
| Settings | Manage camera settings, C1–C7, the unified Library, custom films, Packs, sync, backup and restore     |

### 1. Establish the architecture

```text
                       Crux application
┌────────────────────────────────────────────────────────┐
│ Navigation per window        Camera selection          │
│ Camera registry              Background operations     │
│                                                        │
│ Camera        Record        Review        Settings     │
│ Pairing       Exposure      Gallery       Library      │
│ Transfer      Live view     Imports       C1–C7, Packs │
│ Location      Drive         Culling       Sync, backup │
│                                                        │
│                  Semantic view models                  │
└───────────────────────────┬────────────────────────────┘
                Events ↑    │    ↓ Views and effects
              ┌─────────────┴─────────────┐
           SwiftUI                     Compose
       iPhone, iPad, Mac               Android
```

Give each feature its own Rust model, events, update logic and view function.
The root routes events and coordinates features that share a camera or a
background job. This keeps the rules for editing a custom setting out of the
transfer code and avoids one giant update function.

### 2. Define exactly what Crux owns

**Crux decides what the user can do. The shell decides how a native
interaction looks and feels.** An effect is a request to do work outside
the model. The result comes back as another event.

| Owner                | Examples                                                                                                                                |
| -------------------- | --------------------------------------------------------------------------------------------------------------------------------------- |
| Crux                 | Tabs and order, routes, selected camera, active transfers, menu order, labels, action IDs and targets, availability and reasons         |
| Crux feature models  | Edit permissions, drafts, compatibility warnings, conflict detection and resolution, confirmations, progress, cancellation and recovery |
| Shared Rust services | Camera protocols, file formats, codecs and durable storage. Crux decides when to request work.                                          |
| Native adapters      | Photos or MediaStore, clipboard, scanning, permissions, secure storage, location and system sharing                                     |
| SwiftUI and Compose  | Button styling, typography, icons, popover or dropdown, animation, gestures, scrolling, focus, text composition and accessibility APIs  |

```text
Tap, keyboard command, camera event or OS result
                    ↓
         Crux update(model, event)
           ├─ view(model) → SwiftUI or Compose renders a snapshot
           └─ effect → Rust service or OS adapter → result event
```

Rendering a snapshot must never repeat an effect. Keep image bytes, live
frames and credentials out of the view model.

### 3. Model screens semantically

The [custom setting detail](https://fujimod.com/docs/design/app/#look7)
needs to express which actions matter most. The proposed Rust view model
groups them by purpose, leaving their layout to the native app.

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

// Example entry in primary_actions for a connected, compatible camera.
Control {
    action: Action::SetAsCurrent { camera_id, setting_id },
    title: "Set as Current".into(),
    icon: "camera",
    enabled: true,
    checked: None,
}
```

The proposed Control carries the action, title,
icon role and availability. The proposed action carries the IDs of the camera
and setting shown in the detail. Crux supplies **Set as Current** and
**Assign to C1–C7** first, then **Remix**, **Protect** or **Unprotect**,
and **Hide**. Here is the corresponding SwiftUI sketch.

```swift
ActionRow(actions: detail.primaryActions, send: send)
ActionRow(actions: detail.secondaryActions, send: send)

ForEach(detail.sections) { section in
    SettingSectionView(section)
}
```

Move an action to the top by changing the Rust grouping once. Both shells
follow that order. Change spacing, glass treatment or typography in SwiftUI
alone. The same detail can sit beside Library on iPad and Mac, or fill an
iPhone screen. Live view and conflict comparison deserve their own view
types. The shell forwards the chosen action and Rust rechecks its target.

### 4. Build a permanent Design Studio

The first scenario is **Settings → Library → Evergreen**. Launch an installed
Debug app with one of `-Studio success`, `-Studio reject`, `-Studio timeout`
or `-Studio disconnect`. The hammer menu changes the next reply and resets
the scenario. Switch cameras while a write is pending to test isolation.

```sh
xcrun simctl launch --terminate-running-process "$UDID" com.fujimod.companion -Studio success
```

The UI tests keep screenshots of Camera, Review, the Library, editor,
confirmed write and timeout in the Xcode test report. To refresh them from `apple`, choose a
new result path each run.

```sh
run=$(mktemp -d)
xcodebuild -scheme Companion -destination "platform=iOS Simulator,id=$UDID" \
  -only-testing:CompanionUITests -parallel-testing-enabled NO \
  -resultBundlePath "$run/Studio.xcresult" CODE_SIGN_IDENTITY=- test
xcrun xcresulttool export attachments --path "$run/Studio.xcresult" \
  --output-path "$run/captures"
```

The full scenario picker below is the design target. Add each scenario as
its feature becomes available.

```text
Design Studio

Camera
  No paired cameras
  Four paired cameras
  Multiple simultaneous transfers
  Camera disconnected

Record
  Live view
  Manual exposure
  Video recording

Review
  1,200 photos on camera
  37 selected
  Import in progress
  Partial import failure

Custom Settings
  Protected original
  Personal remix
  Incompatible film simulation
  Seven sync conflicts
  Camera library unavailable
```

Each scenario seeds the real Crux model, replays any setup events and
scripts just the camera and OS responses. Use the production update,
view functions, bindings and native screens. Open, interact, reset and
repeat without waiting for pairing or a transfer. Avoid a second
implementation of these rules in Swift previews.

Reuse the scenarios for native previews, regression tests and reproducible
screenshots on iPhone, iPad, Mac and Android. We can automate capture and
publication of reviewed sample walkthroughs to the design website. Keep
physical camera qualification separate.

### 5. Migrate one complete workflow at a time

Start with **Settings → Library → Evergreen → Set as Current**. This tests
navigation, capabilities, asynchronous work and shared state before we need
streaming video or a continuous connection. Opening Evergreen alone leaves
the camera unchanged.

```text
User taps Set as Current
          ↓
Crux receives an event
          ↓
Validate camera, setting and capabilities
          ↓
Show pending state and block duplicate taps
          ↓
Request one camera operation
          ↓
Wait for the camera
          ├─ Rejected → keep confirmed value and show the reason
          ├─ Timeout or disconnect → refresh before retrying
          ↓ Confirmed
Update the original camera's current setting
          ↓
Refresh every relevant screen, leaving C1–C7 unchanged
```

In the studio, try all four outcomes. On success the button changes to
**Current on X70** for the X70. Tap it again to clear the selection. Switch cameras while waiting and verify that a late
reply updates only its original target. Iterate on these states in the
real UI, connect the camera adapter, verify on a supported body and retire
the matching prototype logic.

### 6. Preserve flexibility in the underlying data model

| Keep independent                      | Why                                                                                                                                                |
| ------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------- |
| Selected camera and connected cameras | Each window chooses a camera. Three cameras can transfer while the user edits a fourth. Closing a detail leaves transfers running.                 |
| Identity and name                     | Give settings and custom films stable IDs. Names, filenames and favorites can change. Unrelated items with identical names must stay distinct.     |
| Library entries, slots and Current    | C1–C7 are assignments. A setting can occupy zero or more slots. Replacing C3 preserves its old entry. Applying a setting leaves assignments alone. |
| Phone and camera copies               | Build one Library row from separate versions and their last confirmed common version. Detect edits on either side without losing a copy.           |
| Editor draft and compatibility        | Default to the selected body and its Fujimod capabilities. Changing targets recomputes warnings and preserves unsupported values.                  |
| Operation identity and lifetime       | Track the operation, camera and item. A stale reply cannot complete a newer request or change another camera's state.                              |

### 7. Make cross-platform parity enforceable

For every substantial feature, write repeatable scenarios covering success,
errors, cancellation and recovery. Exercise the rules in Rust. Replay the
important interactions through Swift and Kotlin with the same capabilities.
Check routes, action order, enabled states, effects and outcomes. Test layout
and accessibility separately on each platform.

The [Rust](core/src/application.rs), [Swift](apple/Tests/BridgeTests.swift)
and [Kotlin](android/src/test/kotlin/com/fujimod/companion/BridgeTest.kt)
tests use native typed calls to the same application. For example, the
receiver must handle a user changing their mind during permission setup.

```text
Open Companion      → ask for Photos access for run 1
Pause               → return to idle
Grant arrives late  → stay idle, start no worker
```

Keep internal rules in Rust tests. Use binding tests for differences in
serialization, request handling and outcomes. A new menu item using an
existing control and effect should need no handwritten native changes.

### What changed in the redesign

We replaced the original application model, navigation, effects, screen
projections, JSON dispatcher and handwritten binding types. The new
[Crux app](core/src/application.rs) uses the standard Bridge with generated
Swift and Kotlin types. The [binding decision](BRIDGE.md) explains request
IDs, serialization and the worker lifetime.

The receiver, PhotoKit publication and recovery, location matching, custom
setting file handling and their tests remain. Camera and system responses
can arrive after a screen closes. Keep the rules for those cases independent
of screen layout.

### Implementation order

These are delivery phases. The seven design principles above apply throughout.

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

**Design goal.** We should be able to redesign a SwiftUI screen in an
afternoon without touching camera code, and change its behavior in Rust
without rewriting that behavior for each platform.

## Architecture

One [Crux application](core/src/application.rs) owns navigation and screen
state. [Connection](core/src/connection.rs) manages the receiver and
permissions. [Library](core/src/recipes.rs) handles local settings and drafts.
[Inspection](core/src/inspection.rs) tracks requests against original photos.
See the [architecture decision](SPEC.md#crux-application-architecture).

### Receiver and platform adapters

A paired session listens on TCP 55743 and never falls back to PC AUTO SAVE.
Use a trusted network. Anyone who can observe the stream can read the
JPEG, including Exif, the filename and the capture time.
The [camera protocol](core/companion.proto) uses length-delimited Protobuf
frames. The phone proves possession of the pairing key before accepting
an offer. The proof, offer and decisions carry HMAC tags. JPEG bytes and
advisories are unauthenticated. Use a trusted network for these transfers.
The receiver requests a JPEG only when it has no valid matching receipt.

Companion listens for both protocols. If one listener cannot start, the
other stays available. PC AUTO SAVE can contact the last authenticated
camera address or a manually entered local IPv4 address. With neither
address available it waits for discovery.

Crux requests additional execution time during a transfer. The Apple shell
releases the system task when the transfer ends or time expires. Waiting for
the next shot holds no task. Geotagging remains an independent opt-in.

[Session.swift](apple/Sources/Session.swift) handles Crux requests on the main
actor. The worker runs independently and signals changes to the transfer
store. The app loads a page of receipts when Import History is visible.
Photos, location, secure storage and system sharing use native adapters.

The Rust worker uses
[fuji-wireless](../../crates/fuji-wireless/README.md) for discovery and transfers.
Android renders camera selection and the custom settings workflow in Compose.
The Kotlin library can run the shared receiver through JNI, publish through a
host callback, restore receipts and read the same Crux transfer view as Swift.
The Studio app still uses simulated cameras. A production Android host needs
network permission, pairing storage, MediaStore, location and lifecycle adapters.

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

Run the [platform checks](BRIDGE.md#verification). The SwiftUI tests cover
creating a setting, applying and clearing Evergreen, and refreshing after a
timeout. The binding tests also cover a camera switch and late authorization.

From `core`, with PC AUTO SAVE ports free, run

```sh
cargo test --locked --all-targets
cargo test --locked --lib register_import_and_repeat -- --ignored --nocapture
cargo clippy --locked --all-targets -- -D warnings
```

The second command runs real sockets through the app's C interface. It sends
two entries, imports one selected multi-part object and offers it again.

### Stock X70 wireless deletion

The emulator tests `x70_stock_camera_remote_browse` and
`x70_pc_auto_save_refuses_delete_after_import` use a disposable virtual
SD card. Both download an unprotected JPEG, verify its bytes and send
`DeleteObject` (0x100b) for that handle. Both receive GeneralError (0x2002)
and verify the original bytes directly on the virtual SD card. Camera Remote
also refuses before download. PC AUTO SAVE still answers GetObjectInfo
immediately before the probe, which precedes the final progress update.

On X70 1.10, the handler at 0x01e6124c reads the delete callback at offset
0x28 (instruction 0x01e61418). The active table pointer at 0x0190378c
selects 0x01eb505c during Camera Remote browsing and 0x01eb4ea8 during
PC AUTO SAVE. Both callbacks are null. The callback at 0x01e68a40 in the
separate receive table (0x01eb4f4c) releases a network receive slot.
These addresses refer to mapped `overlay4b.bin` (SHA-256
`95c905155a0f93dddea193b89a55dfdc6310ca63fa573761dab38ae1c9b98fb2`).

### Photos import

For the Photos test, use a JPEG you own. Open Companion, then substitute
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

For a selective import, open Review for the test camera, then run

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

Use `-LiveTestPort 55744` with `127.0.0.1:55744` in the commands below
to run an isolated loopback test alongside another receiver. The optional
last argument after the filename sets queue depth, including this photo.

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
peer and filename `DSCF8181.JPG` while keeping add-only access. Choose Allow Reimport for that offer in Camera. Check for an existing copy in Photos before
resending the original.
The test uses its own Keychain entry and bypasses stock registration.
Only the Debug simulator exports a test key to this directory. The file
contains a 32-byte secret
and four destination address bytes. Keep it inside the test sandbox and
out of logs, backups and version control. Relaunch without the test argument
to return to PC AUTO SAVE.

In a trial with the earlier shell on an iOS 27.2 simulator, five JPEGs arrived with matching bytes and geotags
after 45 seconds with Settings in front and simulated location updates on.
With geotagging off, a separate offer waited until the app returned to the
foreground. Repeat both conditions on hardware before relying on background
delivery.

### Pair an X70 with an iPhone

Use an X70 with Fujimod shooting-mode transfers and QR pairing support.

1. In Settings → Personal Hotspot, turn on Allow Others to Join and
   Maximize Compatibility when available. The [X70 uses 2.4 GHz](https://fujifilm-dsc.com/en-int/manual/x70/X70_OMW_EN_S_F_02.pdf#page=158).
   [Apple’s compatibility mode](https://help.apple.com/pdf/security/en_US/apple-platform-security-guide.pdf#page=204)
   selects that band with WPA2. On Camera, choose Pair with QR Code. Wait for any
   active transfer to finish first.
2. Enter the iPhone’s hotspot name and Wi-Fi password. Show QR Code creates
   a fresh transfer secret. Keep the code private. It contains the network
   credentials and a reusable key that can impersonate either device.
3. On the camera choose DRIVE → QR CODE SCANNER. Frame the code, review
   the network and choose PAIR. When the camera confirms, tap Save Pairing on the
   phone. This saves the secret in Keychain and requests Photos access.
   Going back discards the unsaved key. After generating a QR code, the app
   remembers the hotspot name and password in this device’s Keychain for
   the next pairing. Edit either field before generating a new code to replace
   them. Forget Camera leaves these phone settings intact.
4. With the app open, shoot two JPEGs in succession. Verify both originals
   in Photos. Tap Pause before choosing Forget Camera on Camera.
   Forget removes the iPhone’s trust key. The camera retains its own copy.

The phone keeps one active pairing. The QR goes from phone to camera.
Save Pairing records the user’s confirmation of the scan. A successful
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
fix. Lock the phone and leave it stationary. From
the Mac, send another JPEG after a delay. Use a fresh capture time for each
trial, for example

```sh
sleep 900
cargo run --locked --example camera -- "$PHONE" "$DESTINATION" "$JPEG" "$(date +%Y%m%dT%H%M%S)" 0
```

Compare the peer's completion time, the save in Photos and the
time the phone was unlocked. A first delivery after unlock counts as a miss.
Repeat at rest and while moving, with geotagging off and on. Compare equal
duration idle, location-only, receiver-only and combined runs at the same
screen state, signal strength, shot count and file sizes. Record elapsed
time, missed transfers and battery change from the phone. Measure camera
battery separately once a shooting-mode sender is available. A simulator
cannot establish locked-device reliability or battery drain.
