# Fujimod Companion

**The target experience** — Pair an X70 once, put the phone in your pocket
and keep shooting. New photos appear in the system photo library. When you
want to change the look of the next shot, open Settings and see exactly
what's in C1–C7. Take those favorites to another camera without rebuilding
the set by hand.

This is the product and implementation plan. The [runbook](README.md) covers
what works today. The [Crux architecture](#crux-application-architecture)
defines how all four platforms share behavior. Follow the
[prototype migration plan](README.md#moving-the-prototype-into-crux) and
track progress in the [implementation checklist](#implementation-checklist).
The first targets are X70 1.10 and X100T 1.11.

## Where we are

| Area        | In the app today                                                                                                                                  | Next proof                                                                              |
| ----------- | ------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------- |
| Apple       | Shared SwiftUI on iPhone, iPad and Mac, four destinations, offline recipe library and editor                                                      | Read assignments from a connected camera and compare copies                             |
| Android     | [Compose Design Studio and arm64 library](README.md#android-library)                                                                              | Add native camera and MediaStore adapters                                               |
| Shared core | Crux 0.17 owns the [app model](#crux-application-architecture), screen state, receiver policy and platform commands.                              | Exercise editing and photo selection through both native bindings                       |
| Transfers   | Stock PC AUTO SAVE registration, automatic or selective import, X70 QR pairing and authenticated plaintext delivery, local receipts, optional location matching | Verify both bodies, including zero new photos. Prove uninterrupted shooting separately. |
| Fujimod     | Recipe QR, camera control and transfer building blocks exist in the [SDK](../../SDK.md)                                                           | Establish which operations each body and connection can actually perform                |

## Four destinations

The [target tabs](README.md#starting-point) are Camera, Record, Review and
Settings. Choosing a camera changes the target for that window. Other
connected cameras can continue transferring.

- **Camera** manages pairing, connection status, battery, transfer policy,
  location and app preferences. List all paired cameras in the camera picker.
- **Record** opens live view with drive modes, video and exposure controls.
- **Review** opens the selected camera's gallery. Import History is a
  separate view of batches across cameras.
- **Settings** shows C1–C7 directly, with Library, Packs, camera settings,
  Fujimod configuration, backup and restore.

On stock bodies, disable Fujimod-only actions and offer a route to
installation. Distinguish a missing feature from a disconnected camera
or a denied permission.

Use the existing monochrome [camera illustrations](../web/src/ui/camera-illustrations).
On iPhone, use an OLED-black dark canvas, system typography, native navigation,
lists and standard Liquid Glass controls where available. Keep controls in
stable positions. Use sheets for system tasks such as sharing. Keep common
actions on the screen where the decision is made.

| Platform | Native presentation                                                                     | Platform work                                                                              |
| -------- | --------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------ |
| iPhone   | SwiftUI tabs and navigation stacks                                                      | PhotoKit, local network, location, camera access for scanning, session lifetime            |
| iPad     | Same SwiftUI features, sidebar and list/detail when space permits                       | Preserve selection and drafts on resize, keyboard and pointer input                        |
| Mac      | Native SwiftUI sidebar, resizable detail, menu commands and shortcuts                   | Choose Photos or a folder, support shared networks and USB, share a session across windows |
| Android  | Kotlin and Compose, bottom navigation on phones, rail and detail pane on larger screens | MediaStore, permissions, USB access, lifecycle and background transfer policy              |

## Custom settings

### One library for the selected camera and this device

With a paired camera, show **Favorites** in Settings. Show seven rows in camera order,
each with its C number, name and copy status. Empty slots offer **Assign**.
Keep all seven in the main scroll, with no disclosure, carousel or extra tap.
Tapping an occupied row opens that recipe. Keep the currently applied look
distinct from the saved assignments. Until the first successful read, show
unknown slots as unavailable. Keep the local Library available without a camera.

**Library** includes every setting once, including favorites. A setting
assigned to two slots appears twice in Favorites and once in Library.
Search includes slot numbers, names and authors. Filters include **Mine**
and **Film**. Mine identifies the user's creations and remixes, independent
of where a file is stored. Changing cameras preserves the local library
and updates slot assignments and copy status.

A slot references a recipe. A recipe can reference a custom film simulation.
Represent these relationships explicitly. Assigning, replacing or reordering
favorites changes the slot map. Replacing C3 leaves its previous recipe in
the library. Preview the affected slots before applying a replacement.
Provide accessible move actions alongside drag to reorder.

### What changes after a copy

Example with an iPhone and an X70. Use actual device names in context.
One row describes the pair of copies. Its detail offers the next useful action.

| Example     | Row status                 | Action and result                                                                    |
| ----------- | -------------------------- | ------------------------------------------------------------------------------------ |
| C1 · Street | On both                    | Open the recipe. A successful copy has already removed the transfer action.          |
| C2 · Night  | X70 only                   | **Save to iPhone** → On both after durable save                                      |
| C3 · Summer | Different                  | **Compare** → review differences before choosing a direction                         |
| C4 · Empty  | —                          | **Assign** → choose a compatible recipe and review any missing film                  |
| Soft Color  | iPhone only                | **Copy to X70** → Copying → On both after confirmation. Slot assignment is separate. |
| C7 · Chrome | Last seen on X70 yesterday | Inspect the cached version offline. Refresh before a write.                          |

**Proposed sync policy** — On connection, read the camera inventory and
keep a local recovery snapshot. Keep snapshots separate from intentionally
saved copies. Never propagate a deletion or overwrite on connection.
A failed or partial read leaves the previous snapshot marked stale.
Switching cameras during a copy must never mark the new camera up to date.

Match by durable identity or an established copy relationship. Names, slot
numbers and timestamps alone cannot establish identity. Preserve unrelated
same-name items. Compare the saved contents and referenced films against the
last confirmed common version. Show which side changed when known, otherwise
show **Different**. Two identical recipes with different linked films need
review too. Preserve unknown fields on round trips.

In **Compare**, put device names and last edited times above aligned columns
with a vertical divider. Show one setting per row, changed values first.
Distinguish an unknown edit time from the time the app last checked. Name the
destination in each replacement action. Recheck it before writing. If either
copy changed during review, refresh the comparison. Offer **Keep Both** to save the incoming version as a new local recipe.

### Edit and share

- Open in read mode. **Edit** makes the existing detail editable in place
  with **Cancel** and **Done**. Save to the local library. Sending to the
  camera and applying to the current shot are explicit actions.
- A sourced original such as a Fuji X Weekly recipe is protected by default.
  Offer **Remix**. Preserve the original, its author, source and attribution.
  Save a new writable item with its parent reference and remix credit under
  **Mine**. Sync and restore must honor the same protection.
- Keep **Share QR** and **Share JSON** directly available. Each opens the
  system share UI with the corresponding image or file. Display the QR
  permanently at the bottom of a shareable recipe, spanning the content width
  with the same margins as the detail. Reserve its space. Follow the
  [QR format](../../crates/qr/README.md) for integer modules and quiet zone.
  If the document exceeds QR capacity, keep JSON available and preserve the file.
- Save a complete C1–C7 set with recipes and referenced custom films. Before
  restoring to another body, preview replacements, unsupported values, missing
  dependencies and any film change that would affect other recipes. Confirm
  the resulting assignments by reading them back.

## Connection and shooting

**Default direction** — The camera joins the phone's hotspot or a shared
network. The app can then initiate a connection back to the camera. Network
ownership, who opens a socket and who initiates an import are separate choices.

| Path                           | User experience                                                                         | Contract                                                                                                                                                                            |
| ------------------------------ | --------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Stock PC AUTO SAVE             | Register a destination once. Start each batch from camera playback.                     | Camera announces itself, app connects back over PTP. Registration checks names and addresses.                                                                                       |
| Fujimod pairing on iPhone      | Pair Camera → enter hotspot credentials → Show QR Code → PAIR on camera → Done on phone | A private code provisions one reusable device key. Forget Camera revokes it locally. A future one-use exchange should limit the impact of copied codes.                             |
| USB, proposed                  | Connect by cable for supported direct operations or choose to pair for wireless use     | Verify device identity and approve provisioning. Unplug and reconnect wirelessly without a second pairing.                                                                          |
| Fujimod live transfer          | Open Companion and continue shooting in REC                                            | A paired sender offers each JPEG over authenticated TCP. The receiver checks its receipt before requesting the body. Measure capture latency, battery use and recovery on hardware. |
| Direct Wi-Fi gallery or remote | Explicitly enter a compatible camera-hosted session                                     | Explain any network change before switching. Restore the previous session when finished.                                                                                            |

Guide manual hotspot setup when the OS requires it. Never put credentials
in logs, shareable recipe codes or history. Pairing needs a separate scanner
protocol. A stock registration alone cannot authorize Fujimod writes.

**iPhone network settings** — Open Wi-Fi Settings and Open Personal Hotspot
Settings on Camera offer **FugakuLink Wi-Fi Settings** and **FugakuLink Personal
Hotspot Settings**. Choose Add Shortcut, confirm
in Shortcuts, then return to Fujimod and choose Run Shortcut. After the first
run request, tapping the same button runs the shortcut directly by name.

Only errors return to Fujimod. If Shortcuts reports a failure, offer Add
Shortcut and Try Again. Clear the remembered run for that destination so
canceling recovery leaves setup available. A new run supersedes an earlier
error callback. Touch and hold a Camera button to reinstall manually.

The shortcuts open the corresponding `settings-navigation` URLs from Shortcuts.
Opening these links directly from Fujimod can land in app preferences even
when iOS accepts a URL. To reissue the signed files on macOS, run
`python3 apple/settings_shortcuts.py` and verify each destination on an iPhone.

**iPhone Live Activities** — Listen on foreground launch unless paused. The first
camera HELLO alerts once while the user is in Settings. Tapping Check Personal Hotspot
on the Lock Screen or Dynamic Island uses the same shortcut as Open
Personal Hotspot Settings on Camera. All other states open Camera.
Track each camera in its own activity.
Pause and Resume apply to both paired delivery and PC AUTO SAVE.
Keep the model and status together on the left and the cropped camera drawing
on the right. During imports, replace the drawing with Photo and Queue meters.
Show the last contact time after an interruption or 20 seconds of stalled
progress. Suggest checking Personal Hotspot only if the phone also switched to
Wi-Fi. After completion, show the saved count for eight seconds and return to
Listening. Silence between shots is normal.

**Fujimod Sync setup on iPhone** — On an unpaired camera, Set Up Fujimod Sync
explains how photos reach Photos. The camera runs Fujimod and joins the
iPhone’s Personal Hotspot over Wi-Fi. Enter the hotspot name and password,
scan the QR code from Companion App Setup on the camera, choose Pair and save
the pairing on the iPhone. Saving starts the receiver and opens Hotspot Setup.
Return to Hotspot Setup from Camera without pairing again.

- Enable Geotagging selects Record and Tag Later. Allow location access to add
  locations to imported photos and help the receiver stay active in Settings.
  Preserve an existing geolocation mode.
- For a manual connection, confirm Listening, open Settings → Personal Hotspot,
  turn on Allow Others to Join and, for X70, Maximize Compatibility if available.
  Wait for Personal Hotspot activity indicating the camera joined, then return.
- When Fujimod Opens offers **FugakuLink Enable Hotspot** on iOS 27. The signed
  shortcut includes the app-open trigger for the installed build. In Shortcuts,
  tap the shortcut name, tap Edit, expand Opened and turn on Automation.
  Offer a captioned Picture in Picture guide during import and a direct Add
  Shortcut option. On earlier systems, show the steps to create the automation.
  Switching back to Fujimod also triggers it. Only turn on sharing. Never
  restart the hotspot or reopen Fujimod from this automation.
- **FugakuLink Personal Hotspot Settings** and **FugakuLink Wi-Fi Settings**
  open Settings on demand. Run each by name and offer recovery after a
  missing-shortcut error. Opening an import alone does not establish installation.

**Proposed Action Button shortcuts** — Start Fujimod turns on Personal Hotspot
and starts receiving. Restart Fujimod Hotspot confirms the interruption,
turns sharing off, waits one second and turns it on before starting the receiver.

**Record** keeps live view, shutter, focus, exposure compensation,
shutter speed, aperture, ISO and white balance directly accessible where the
body permits. Reflect physical dial changes and read-only values. Keep previews
and original transfers off the UI thread. Coordinate exclusive camera modes.

**Camera Settings** reads capabilities for the connected body, firmware,
mode and transport. Confirm writes by reading back. Keep stock
[PTP settings and slots](../../crates/fuji-ptp/SETTINGS.md) separate from the
Fujimod file library. Installation guides the owner through one compatible
Fujimod build and SD card setup. Configuration reflects features on that build.

**Editing photos** can later send development settings to a compatible
camera and retrieve its rendered result. Qualify a [camera conversion
path](../../crates/raw-conversion/README.md) before offering it. Keep the
companion UI native. Embedding the camera editor is outside this milestone.

## Photos and location

**Review** browses originals on one camera. For stock PC AUTO SAVE,
iPhone and iPad wait for Review or Import All New by default. Automatic
import is opt-in there. Opening Review before connecting chooses selection
even when automatic import is enabled. Selection survives paging.
Leaving before import ends selection.
Unselected photos remain eligible. **Import History** groups receipts by
batch, camera and transfer method. Open a batch to inspect previews,
saved originals and location corrections. If the original is inaccessible,
distinguish missing permission from a missing asset.

Commit the original to the chosen destination before recording success.
Preserve the stock receipt key of camera name, file name, capture date and
size. Paired transfers use the pairing identity in place of a stock camera
name. Keep setup model-neutral. A received JPEG can supply a display model
from EXIF, but it cannot establish a new trust relationship. Recover interrupted
publication by looking up the reserved asset. Leave uncertain saves pending
and keep accepting other live offers.
Allow explicit reimport. Never mark an incomplete transfer saved. Preserve
Nagle on the camera TCP path.

**Geotagging** is optional and independent of receiving. Accept approximate
location. Match usable samples to capture time, skip stale fixes, surface
clock mismatch and discard session samples on stop. The current app tags the
Photos asset. Sending fresh fixes to the camera is a separate capability.
On Apple platforms, the Camera screen exposes Off, Push to Camera, Record
and Tag Later and Both. Push and Both automatically send fresh fixes as
the user moves. Updates use a dedicated experimental
[Camera Remote session](../../crates/fuji-wireless/GEOTAG.md). Verify
embedding on hardware separately from Photos asset tagging.

When the OS suspends a receiver, show the last confirmed state and catch up
when execution resumes. Test locked-screen transfer with location both on
and off. Never rely on location permission for uninterrupted execution.

## Crux application architecture

**Decision** — One long-lived Crux application owns all product state,
screens, menu definitions and behavior. This applies to the existing Apple
app and every new shell. The [current binding](BRIDGE.md) keeps SDK events
inside Rust. Swift and Kotlin send generated typed events, handle requests
and read a new Screen on Render.

Follow the [Crux Elm architecture](https://docs.rs/crux_core/0.17.0/crux_core/).
The root coordinates Camera, Record, Review and Settings. Each
feature owns its model, events, update and view functions. They share one
event loop, camera registry, capabilities and history.

1. The shell forwards an interaction or OS observation as a typed event.
2. Rust `update` validates it against the current model, changes state and
   issues commands. Only this path decides what happens next.
3. Rust `view` projects an immutable `Screen` for the shell. Rendering
   the same model again must never start a transfer or request permission.
4. An adapter performs each requested effect and reports the outcome to
   Crux. Serialize updates from all windows and workers. Keep blocking I/O
   off the event loop and UI thread.

### What the shell receives

| Shared view data                                                                                        | Native rendering                                                               |
| ------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------ |
| Ordered destinations, IDs, labels, icon roles, active destination and route path per window             | Tabs, sidebar or rail. Present a detail in a stack or adjacent pane.           |
| Typed screens and ordered sections, rows, menus and toolbar actions                                     | Native list, picker, toggle, button, grid, live view or comparison columns     |
| Values, choices, constraints, selected state, labels, accessibility semantics, enabled state and reason | Platform typography, icons, focus, scrolling, animation and accessibility APIs |
| Action with a stable ID, target and typed input, plus any pending confirmation                          | Forward a tap, change, keyboard command, Back or dismissal to Crux             |
| Loading, progress, empty, failure and recovery states                                                   | Native progress and error presentation                                         |

Define reusable control types and feature-specific views in Rust. A live
view can have a dedicated native renderer. The shutter action and its
availability still come from Crux. Use shared text resources and typed
format arguments so adding a menu label requires one definition. A shell
may adapt layout to its window, never reconstruct a menu by inspecting
firmware, permissions or connection phase.

**Current example.** The Camera screen exposes one primary action. Crux chooses
Pause or Resume and supplies its label, icon role,
availability and event. SwiftUI and Compose render the supplied action.
While stopping, Crux disables it and rejects a stale tap. The same action
can also appear in a Mac menu without a second implementation.

### State and effects

- **App model** owns paired devices, preferences, registration, receiver
  lifetime, permission decisions, history, geotag matching, selections,
  drafts, validation, confirmation and recovery. Scope navigation and
  presentation state by window. A second window shares the receiver.
- **Shared Rust services** own SDK handles, codecs, files and durable storage.
  Crux decides when to load, save, retry, resume or cancel. Report results
  with operation and camera identities. Reconcile completed writes even
  when the initiating screen has closed.
- **Native adapters** report OS facts and execute requests such as asking
  for permission, observing location, accessing secure storage, publishing
  a photo or presenting the system share UI. Return typed outcomes including
  denial and cancellation. Crux decides the next step.
- **Local UI state** covers transient mechanics such as gesture progress,
  text composition, focus and scroll position. If a value changes what the
  user can do, which screen they see or what survives a restart, Crux owns
  it. Native bindings project the latest view and send edits back as events.
- Keep image bytes, live frames, sockets and secrets out of view models.
  Use handles with explicit lifetimes. Stopping a receiver leaves the app
  model, recipe drafts, paired devices and import history intact.

### Original import path and migration

1. [Session.swift](apple/Sources/Session.swift) forwards preferences to Crux.
   A matching Photos grant lets Rust request a receiver.
2. [The receiver](core/src/receiver.rs) runs independently and publishes
   progress through the transfer store. The main actor updates Crux.
3. [Staging](core/src/stage.rs) checks the size and flushes the file.
   [Library.swift](apple/Sources/Library.swift) commits the original to
   PhotoKit with an optional location. Rust commits the matching receipt.
4. A background import updates the archive without changing the current tab.
   Stopping the worker leaves the same Crux app and settings drafts alive.

### Acceptance tests

Run these as Rust event sequences with controlled effect results. Replay
the same inputs through Swift and Kotlin bindings. Assert equivalent
destinations, menu order, enabled actions, effects and outcomes across
platforms given the same capabilities. Layout may differ.

- Add a settings row using an existing control and effect. Both shells
  render it and dispatch its action with no handwritten platform changes.
- On first launch, authorize photo access. Start exactly one receiver.
  Pause while authorization is pending, then grant it. Stay paused.
- In Review, verify that a background import updates the history
  and saved indicators without navigating away. A zero-photo completion
  preserves selection. A failed publication must never produce a saved receipt.
- Tap **Save to iPhone** on a camera-only C2. Show pending, then **On both**
  after durable save. Failure offers retry. Switch cameras before completion
  and verify the second camera's C2 stays unchanged.
- Open a protected recipe. Offer Remix, preserve the original and reject
  an obsolete Edit action even if a shell sends it. Back and Cancel follow
  the same draft policy in a compact stack and a split view.

## Implementation checklist

### 1. Move the app into Crux

- [x] [Trace an import](#original-import-path-and-migration) from Swift through Rust to PhotoKit and back.
- [x] [Compare the JSON interface](BRIDGE.md) with Crux type generation and
      bridge support for Swift and Kotlin. Exercise one asynchronous success,
      error, cancellation and late completion in both languages.
- [x] Build the same Rust core for iOS device and simulator, iPad, macOS
      and Android. Document [packaging](README.md#build), versions,
      code generation, [CI checks and maintenance](BRIDGE.md#verification).
- [x] Record the decision, rejected options and incremental migration in a
      [short architecture note](BRIDGE.md). Keep the existing receiver working throughout.
- [x] Introduce the app-lifetime core and single-window navigation. Render the original four
      destinations, Camera actions and Settings sections from Rust.
- [x] Move permission sequencing, receiver policy, photo source selection
      and geotag decisions into shared Rust.
- [x] Move receipt storage and history restoration into shared Rust.
- [x] Verify the [Photos commit and receipt interruption](README.md#transfer-while-shooting-on-the-simulator)
      on iOS with add-only and read access, a second shot and a repeat offer.
- [ ] Pass the [shared acceptance tests](#acceptance-tests) for each
      migrated flow. Keep the new-menu-item test as a permanent check.
- [x] Run the first [Design Studio](README.md#4-build-a-permanent-design-studio)
      workflow with simulated camera results in the new Crux application.
- [x] Use the [standard Crux Bridge and generated bindings](BRIDGE.md)
      for Set as Current. Test camera switching and history size.
- [x] Introduce Camera, Record, Review and Settings in SwiftUI.
- [x] Render the four destinations and exercise the custom settings workflow
      in Compose, including timeout recovery and camera switching.
- [ ] Connect the camera registry to physical cameras. Expand the studio to all planned scenarios.
- [x] Show four Studio camera profiles, a dated gallery, culling controls,
      selection across filters and simulated concurrent transfers. Verify the
      Camera and Review workflow in SwiftUI and Compose.

### 2. Build custom settings on the shared model

- [ ] Define fixture inventories using valid recipe files, linked custom
      films, protected originals, remixes, empty slots and conflicting edits.
      Use simulated cameras only in tests, previews and the Design Studio.
- [ ] Test the merged list and C2 interaction in Rust. Cover disconnect,
      same-name unrelated files, changed film, stale writes and camera switch.
- [x] Replace the iPhone placeholder with a local library, import, Edit and
      Remix in place, plus direct QR and JSON sharing. Check persistence after
      relaunch and decode the QR from the screen.
- [ ] Run the same scenario in Compose and
      in iPad and Mac split views. Check large text, screen readers, rotation,
      window resizing, offline relaunch and keyboard navigation.
- [ ] Add camera comparison, assignment,
      reordering and cross-camera restore. Verify originals remain intact.

### 3. Test real connections and transfers alongside the UI work

- [ ] Map each body and mode against [receiver](../../crates/fuji-wireless/RECEIVER.md),
      [gallery](../../crates/fuji-wireless/GALLERY.md), [remote](../../crates/fuji-wireless/REMOTE.md)
      and USB APIs. Identify missing Fujimod operations. Reuse the SDK
      receiver wherever it preserves selective import and durable delivery.
- [ ] Run the [receiver tests](README.md#repeatable-tests) and repeat the import
      on both physical bodies. Cover zero new photos, cancel, partial file, denied permission,
      interrupted publication, reconnect and duplicate offers.
- [x] Implement the iPhone hotspot form, QR rendering, Keychain storage,
      revocation and authenticated plaintext JPEG offers. Keep stock registration separate.
- [ ] Test physical QR setup and USB-to-wireless handoff. Test revoked trust,
      reused codes, wrong network, unplugging and a second camera.
- [ ] Measure a fixed shooting sequence with transfer off and each live
      strategy enabled. Record camera and phone drain per hour, shutter
      stalls, time to library, missed files and duplicates. Repeat locked,
      with location off and approximate location on, then recover a network loss.
- [ ] Publish the verified platform and body matrix. Gate each action on
      those results. Claim hands-free transfer only for combinations that
      deliver the full sequence without opening the app or leaving REC.

### 4. Complete the companion

- [ ] Connect the library to verified camera operations and test a full
      C1–C7 round trip between bodies, including a missing custom film.
- [ ] Finish native photo destinations, geotagging, camera settings, remote
      controls and installation for each supported platform.
- [ ] Qualify camera-side location updates and image development separately.
      Document unsupported combinations and recovery behavior.
