# FujiMod Companion

**The target experience** — Pair an X70 once, put the phone in your pocket
and keep shooting. New photos appear in the system photo library. When you
want to change the look of the next shot, open Recipes and see exactly
what's in C1–C7. Take those favorites to another camera without rebuilding
the set by hand.

This is the product and implementation plan. The [runbook](README.md) covers
what works today. Start with [the implementation checklist](#implementation-checklist).
The first targets are X70 1.10 and X100T 1.11.

## Where we are

| Area | In the app today | Next proof |
| --- | --- | --- |
| Apple | SwiftUI on iPhone and iPad, four destinations, recipe placeholders | A working library on compact and wide screens, then a native Mac target |
| Android | No shell yet | Render and interact with the same library in Kotlin and Compose |
| Shared core | Crux 0.17 tracks one receiver run, paging and selection. Render is its only effect. Swift calls Rust through a JSON callback interface. | Keep the app model alive across receiver runs and drive one asynchronous operation from both languages |
| Transfers | Stock PC AUTO SAVE registration, automatic or selective import, local receipts, optional location matching | Verify both bodies, including zero new photos. Prove uninterrupted shooting separately. |
| FujiMod | Recipe QR, camera control and transfer building blocks exist in the [SDK](../../SDK.md) | Establish which operations each body and connection can actually perform |

## Four destinations

| Destination | What belongs here | First actions |
| --- | --- | --- |
| **Camera** | Selected body, connection, battery, transfer progress and most recent import | Add or switch camera, start or stop receiving, toggle geotagging, open remote shooting |
| **Photos** | Photos still on the camera and the record of imports | Browse, select originals, import, open an imported photo, inspect or correct its location |
| **Settings** | The selected camera's shooting, setup and FujiMod settings | Read the current value and change it where supported |
| **Recipes** | C1–C7, saved recipes and custom film simulations | Inspect a slot, assign a favorite, find a look, compare or copy |

Use **Camera Settings** as the Settings screen title. Keep app preferences
and paired devices accessible from Camera. Show FujiMod-only actions disabled
on stock bodies with their requirement and a route to installation. Distinguish
a missing feature from a disconnected camera or a denied permission.

Use the existing monochrome [camera illustrations](../web/src/ui/camera-illustrations).
On iPhone, use an OLED-black dark canvas, system typography, native navigation,
lists and standard Liquid Glass controls where available. Keep controls in
stable positions. Use sheets for system tasks such as sharing. Keep common
actions on the screen where the decision is made.

| Platform | Native presentation | Platform work |
| --- | --- | --- |
| iPhone | SwiftUI tabs and navigation stacks | PhotoKit, local network, location, camera access for scanning, session lifetime |
| iPad | Same SwiftUI features, sidebar and list/detail when space permits | Preserve selection and drafts on resize, keyboard and pointer input |
| Mac | Native SwiftUI sidebar, resizable detail, menu commands and shortcuts | Choose Photos or a folder, support shared networks and USB, share a session across windows |
| Android | Kotlin and Compose, bottom navigation on phones, rail and detail pane on larger screens | MediaStore, permissions, USB access, lifecycle and background transfer policy |

## Recipes

### One library for the selected camera and this device

With a paired camera, open directly to **Favorites**. Show seven rows in camera order,
each with its C number, name and copy status. Empty slots offer **Assign**.
Keep all seven in the main scroll, with no disclosure, carousel or extra tap.
Tapping an occupied row opens that recipe. Keep the currently applied look
distinct from the saved assignments. Until the first successful read, show
unknown slots as unavailable. Without a paired camera, open the local library.

Below Favorites, show the remaining recipes once. A recipe assigned to two
slots appears in both positions and has one underlying record. Search includes
slot numbers, names and authors. Filters include **My Recipes** and **Custom
Film Simulations**. My Recipes identifies the user's creations and remixes,
independent of where a file is stored. Changing camera keeps the local library
and changes the assignments and copy status.

A slot references a recipe. A recipe can reference a custom film simulation.
Represent these relationships explicitly. Assigning, replacing or reordering
favorites changes the slot map. Replacing C3 leaves its previous recipe in
the library. Preview the affected slots before applying a replacement.
Provide accessible move actions alongside drag to reorder.

### What changes after a copy

Example with an iPhone and an X70. Use actual device names in context.
One row describes the pair of copies. Its detail offers the next useful action.

| Example | Row status | Action and result |
| --- | --- | --- |
| C1 · Street | On both | Open the recipe. A successful copy has already removed the transfer action. |
| C2 · Night | X70 only | **Save to iPhone** → On both after durable save |
| C3 · Summer | Different | **Compare** → review differences before choosing a direction |
| C4 · Empty | — | **Assign** → choose a compatible recipe and review any missing film |
| Soft Color | iPhone only | **Copy to X70** → Copying → On both after confirmation. Slot assignment is separate. |
| C7 · Chrome | Last seen on X70 yesterday | Inspect the cached version offline. Refresh before a write. |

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
  My Recipes. Sync and restore must honor the same protection.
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

| Path | User experience | Contract |
| --- | --- | --- |
| Stock PC AUTO SAVE | Register a destination once. Start each batch from camera playback. | Camera announces itself, app connects back over PTP. Registration checks names and addresses. |
| FujiMod pairing, proposed | Add Camera → show QR → scan on camera → confirm both devices | Provision network credentials and a short-lived, one-use pairing secret. Authenticate the link, store trust securely and allow revocation. |
| USB, proposed | Connect by cable for supported direct operations or choose to pair for wireless use | Verify device identity and approve provisioning. Unplug and reconnect wirelessly without a second pairing. |
| FujiMod live transfer, proposed | Enable once and continue shooting in REC | Test camera push, phone pull and notification followed by fetch against capture latency, battery and recovery. Choose after measurements. |
| Direct Wi-Fi gallery or remote | Explicitly enter a compatible camera-hosted session | Explain any network change before switching. Restore the previous session when finished. |

Guide manual hotspot setup when the OS requires it. Never put credentials
in logs, shareable recipe codes or history. Pairing needs a separate scanner
protocol. A stock registration alone cannot authorize FujiMod writes.

**Remote shooting** keeps live view, shutter, focus, exposure compensation,
shutter speed, aperture, ISO and white balance directly accessible where the
body permits. Reflect physical dial changes and read-only values. Keep previews
and original transfers off the UI thread. Coordinate exclusive camera modes.

**Camera Settings** reads capabilities for the connected body, firmware,
mode and transport. Confirm writes by reading back. Keep stock
[PTP settings and slots](../../crates/fuji-ptp/SETTINGS.md) separate from the
FujiMod file library. Installation guides the owner through one compatible
FujiMod build and SD card setup. Configuration reflects features on that build.

**Editing photos** can later send development settings to a compatible
camera and retrieve its rendered result. Qualify a [camera conversion
path](../../crates/raw-conversion/README.md) before offering it. Keep the
companion UI native. Embedding the camera editor is outside this milestone.

## Photos and location

**On Camera** browses originals available for transfer. For stock PC AUTO
SAVE, **Choose photos** applies to the next offer. Selection survives paging.
Unselected photos remain eligible. **Imported** shows receipts and previews,
links to the saved originals and exposes location corrections. If the original
is inaccessible, distinguish missing permission from a missing asset.

Commit the original to the chosen destination before recording success.
Preserve the stock receipt key of camera name, file name, capture date and
size. Handle the crash window between publication and receipt creation.
Allow explicit reimport. Never mark an incomplete transfer saved. Preserve
Nagle on the camera TCP path.

**Geotagging** is optional and independent of receiving. Accept approximate
location. Match usable samples to capture time, skip stale fixes, surface
clock mismatch and discard session samples on stop. The current app tags the
Photos asset. Sending fresh fixes to the camera is a separate capability.
The [legacy location write](../../crates/fuji-wireless/GEOTAG.md) needs
its own compatible session and testing.

When the OS suspends a receiver, show the last confirmed state and catch up
when execution resumes. Test locked-screen transfer with location both on
and off. Never rely on location permission for uninterrupted execution.

## Crux implementation plan

Start from [the current core](core/src/lib.rs) and the [Apple bridge](apple/Sources/Bridge.h).
Use the [pinned Crux API](https://docs.rs/crux_core/0.17.0/crux_core/) and
[upstream examples](https://github.com/redbadger/crux) to evaluate this split
before committing to a bridge.

| Owner | Responsibility |
| --- | --- |
| Crux app in Rust | Long-lived model, events, decisions, commands and view projections. Own copy status, edit rules, selection, retry and conflict decisions. |
| Shared Rust services | SDK sessions, protocol adapters, codecs, persistence and comparisons. One owner per command channel. |
| SwiftUI and Compose shells | Render native views, route input, preserve focus and navigation, execute OS effects and return typed outcomes. |

**First end-to-end interaction** — Tap **Save to iPhone** on a camera-only C2.
The shell sends the item identity. The core requests a save and exposes
pending state. A service returns the result with the operation ID, camera
identity and version. On confirmed success, the core shows **On both**.
Failure preserves the source and offers retry. Switching to a different
camera before completion must leave its C2 untouched. Repeat in Compose.

Keep image bytes, live frames, sockets and secrets out of view models. Pass
handles or staged file references with explicit ownership. Stopping a
receiver must leave recipe drafts, paired devices and import history intact.

## Implementation checklist

### 1. Test how Swift and Kotlin talk to Crux

- [ ] Trace one current import from Swift through Rust to PhotoKit and back.
      Record where state, threads, cancellation and durable data live.
- [ ] Compare the current JSON/C interface with Crux type generation and
      bridge support for Swift and Kotlin. Exercise one asynchronous success,
      error, cancellation and late completion in both languages.
- [ ] Build the same Rust example for iOS device and simulator, iPad, macOS
      and Android. Document reproducible packaging, code generation, minimum
      versions, CI checks and the cost of keeping bindings current.
- [ ] Record the decision, rejected options and incremental migration in a
      short architecture note. Keep the existing receiver working throughout.

### 2. Build the first native screen

- [ ] Define fixture inventories using valid recipe files, linked custom
      films, protected originals, remixes, empty slots and conflicting edits.
      Keep simulated cameras confined to tests and previews.
- [ ] Test the merged list and C2 interaction in Rust. Cover disconnect,
      same-name unrelated files, changed film, stale writes and camera switch.
- [ ] Replace the iPhone placeholder. Run the same scenario in Compose and
      in iPad and Mac split views. Check large text, screen readers, rotation,
      window resizing, offline relaunch and keyboard navigation.
- [ ] Add comparison, Edit, Remix, QR and JSON round trips, assignment,
      reordering and cross-camera restore. Verify originals remain intact.

### 3. Test real connections and transfers alongside the UI work

- [ ] Map each body and mode against [receiver](../../crates/fuji-wireless/RECEIVER.md),
      [gallery](../../crates/fuji-wireless/GALLERY.md), [remote](../../crates/fuji-wireless/REMOTE.md)
      and USB APIs. Identify missing FujiMod operations. Reuse the SDK
      receiver wherever it preserves selective import and durable delivery.
- [ ] Run the [receiver tests](README.md#repeatable-tests) and repeat the import
      on both physical bodies. Cover zero new photos, cancel, partial file, denied permission,
      interrupted publication, reconnect and duplicate offers.
- [ ] Prototype QR trust and USB-to-wireless handoff. Test revoked trust,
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
