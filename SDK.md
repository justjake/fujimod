# Fujifilm camera SDK

See the [implementation checklist, platform matrix and open-source comparison](crates/fujimod/SDK_PLAN.md)
for the next work and the evidence behind each target.

Use the Rust SDK to talk to a stock camera or share documents with FujiMod. The `camera-sdk` feature of
`fujimod` exposes the following modules under `fujimod::camera`. An app can
also depend on the individual crates. The caller manages platform permissions,
command sockets, USB or Bluetooth access and timeouts. Native apps can use
the provided listener and file destination or supply their own.

| Module                                              | Where it runs                        | What it does                                                                                                                          |
| --------------------------------------------------- | ------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------- |
| [`receiver`](crates/fuji-wireless/RECEIVER.md)      | Wi-Fi                                | Register a PC AUTO SAVE destination or receive photos on a worker thread                                                              |
| [`clock`](#camera-clock)                            | PTP over USB or TCP                  | Read or set an advertised camera clock and inspect the returned time                                                                  |
| [`photos`](#browse-and-save-selected-photos)        | USB or Wi-Fi                         | Browse, request thumbnails and save selected originals                                                                                |
| [`shutter`](crates/fujimod/SHUTTER.md)              | Bluetooth LE, legacy Wi-Fi or tether | Trigger once on the chosen connection                                                                                                 |
| [`ptp`](crates/ptp/README.md)                       | USB or TCP                           | Sessions, [events](crates/ptp/EVENTS.md), [object lists](crates/ptp/OBJECT_LIST.md), capture and [streaming](crates/ptp/STREAMING.md) |
| [`fuji`](crates/fuji-ptp/README.md)                 | Over a PTP session                   | Fujifilm controls, [media](crates/fuji-ptp/MEDIA.md), tether capture, [recipes and backups](crates/fuji-ptp/SETTINGS.md)              |
| [`wireless`](crates/fuji-wireless/README.md)        | Wi-Fi                                | PC AUTO SAVE, [gallery, remote shooting, video and tethering](crates/fuji-wireless/GALLERY.md)                                        |
| [`handoff`](#from-bluetooth-to-a-camera-network)    | Bluetooth LE and Wi-Fi               | Network association, gallery and remote sessions, coordinated teardown                                                                |
| [`bluetooth`](crates/fuji-bluetooth/README.md)      | Bluetooth LE                         | Pairing, reconnect, Wi-Fi launch, shutter, clock, location and settings transfer                                                      |
| [`photo_metadata`](crates/photo-metadata/README.md) | Local files                          | EXIF, Fujifilm MakerNotes, GPS, capture clocks and GPX interpolation                                                                  |
| [`qr`](crates/qr/README.md)                         | Local, for cameras running FujiMod   | FujiMod v1 recipe and settings links, QR symbols and scanner input                                                                    |
| [`raw_conversion`](crates/raw-conversion/README.md) | Local profiles and USB               | X RAW Studio FP1–FP3 import, recipe conversion and in-camera RAF development                                                          |

The `fuji` prefix identifies a Fujifilm protocol. PTP itself is shared across
vendors. Bluetooth uses GATT, independent of PTP. After Bluetooth launches Wi-Fi,
the host joins the network and opens new sockets. A camera's connection mode
determines which operations are available, even on the same cable.

## Relation to Fujifilm software

Fujifilm's [Camera Control SDK](https://www.fujifilm-x.com/global/camera-control-sdk/)
provides remote controls and image delivery during tethered shooting on
supported cameras. Fujifilm lists desktop USB and network connections, and
USB only for Android. FujiMod implements the camera protocols directly
in Rust. It does not load or redistribute Fujifilm's SDK.

- **USB tethering uses PTP.** A high-level SDK call may involve several PTP
  transactions. On a [GFX100RF running 1.12](https://github.com/Junsudo/fuji-ptp-notes/blob/4cb8503f48e9739dda8f1589d1b79a33b1cc9f2c/TETHER.md#6-exposure-focus-and-the-af-grid),
  Fujifilm's depth-of-field scale setter writes vendor property `0xD028`.
  FujiMod's `Tether::set_depth_of_field_scale` checks the camera and property
  descriptor, then verifies the requested value. SDK function numbers and PTP
  codes are separate identifiers.
- **Wireless tethering adds discovery.** The [observed SDK exchange](https://github.com/Junsudo/fuji-ptp-notes/blob/4cb8503f48e9739dda8f1589d1b79a33b1cc9f2c/TETHER.md#10-wi-fi)
  finds the camera on the LAN, then connects to TCP port 15740. The
  [SDK discovery profile](crates/fuji-wireless/GALLERY.md#sdk-tether-discovery-variant)
  covers that exchange. A [scripted peer](crates/fujimod/tests/handoff/sdk_tether.rs)
  tests the transition to a standard PTP/IP session and the return of camera
  priority. The actual initialization on port 15740 remains unverified.
  The camera's own Wi-Fi access point uses a different setup.
- **Bluetooth LE uses GATT.** Registration, shutter buttons, Wi-Fi launch
  and settings transfer have their own characteristic and message formats.
  Starting Wi-Fi over Bluetooth still requires a separate network session.

A tethered capture delivers a new exposure. PC AUTO SAVE imports existing
photos. For phone-style browsing, **Camera Remote** and **XApp** are names
for two generations of Fujifilm's camera protocol. FujiMod talks directly to
the camera in both cases. Neither Fujifilm phone app needs to be installed.
The [gallery](crates/fuji-wireless/GALLERY.md) can detect the protocol from the
camera's replies. The choice affects which photo IDs, filters, SD card slots and
[battery indicators](crates/fuji-wireless/GALLERY.md#camera-battery-level-over-xapp-wi-fi) are available.
PC AUTO SAVE works independently of both gallery protocols.

FujiMod [backs up camera settings directly over USB](#back-up-camera-settings-over-usb).
The camera mode, firmware and active controls determine what a session can do.

## Back up camera settings over USB

Select **USB RAW CONV./BACKUP RESTORE** on the camera, connect it by USB
and choose a new file name. The SDK talks directly to the camera.

```sh
cargo run -p fujimod --features camera-sdk,usb --example camera_usb -- backup camera.dat
```

For a later restore, add `--receipt receipt.json` after `camera.dat` and
keep the receipt in trusted storage. Both paths must be new.

In an app, call [`fuji::backup::download`](crates/fuji-ptp/SETTINGS.md#native-usb-backup-and-restore)
and store `backup.file().bytes()` in private storage. The native file can
contain camera identifiers, network settings and pairing data. Use
`archive slots.json` for a portable copy of custom settings on supported bodies.
[Offline inspection](#inspect-settings-offline), editing and whole-camera
restore each have their own model and firmware requirements.

## Receive and geotag photos

For PC AUTO SAVE on Unix or Windows, run [`receiver::Receiver`](crates/fuji-wireless/RECEIVER.md)
on a worker thread. Bind for `Purpose::Register` when adding a camera, then
bind for `Purpose::Import` with the same client identity to receive photos.
Pass a geotagging destination to `receive`. Your approval callback decides
which offers to answer and which camera requests to accept. This workflow
handles discovery, connection, progress and completion, including the case
where every offered original has a receipt.

Automatic import is the default. For an interactive offer, pass a
[selection bridge](crates/fujimod/SELECTION.md) to `Receiver::receive_with_picker`.
Rust owns paging, thumbnail requests, selection limits, resume and completion.
The app presents the page and replies once to each prompt.

For a platform photo library, wrap the disk in a
[publication destination](crates/fujimod/PUBLICATION.md). It passes a file path
to the app and records the platform's acknowledgment separately from local
storage. Reconcile unknown outcomes before retrying an import.

If the app owns the sockets, use the individual steps below.

1. Follow [PC AUTO SAVE discovery](crates/fuji-wireless/README.md#pc-auto-save)
   to register the destination and accept an import. Keep the registered name.
   On a worker thread, [`Listener`](crates/fuji-wireless/LISTENER.md) can
   handle the UDP and TCP exchange, including cancellation and deadlines.
2. Call `wireless::connect` on the command stream. Keep TCP Nagle enabled.
   The camera needs the command and data phase in separate reads.
3. Pass the returned session and camera name to `wireless::import::receive`.
   Use [`wireless::storage::Disk`](crates/fuji-wireless/README.md#resumable-imports)
   on a worker thread, or implement `Destination` for another storage system.
   The progress callback can cancel between transactions.
4. Configure `Disk::with_geotagging` or call `photo_metadata::Track::geotag` with a recorded
   location track. Provide a time zone offset when EXIF lacks one. Positive
   clock correction moves capture times forward. Keep the original on a skip
   or unsupported layout. A camera with no Bluetooth can use this entire flow.
5. Persist receipts by camera name and the original `Photo` (filename, capture
   date and byte size). A handle can change on reconnect. The output size can
   change when adding GPS. Two cameras with the same name share the receipt
   namespace, so use distinct names or separate destination stores.

The [disk example](crates/fuji-wireless/examples/README.md) supports registration and one-off listening.
Pass a direct address to start at step 2. It keeps unmodified originals when
geotagging changes the output and never overwrites an unrelated file.

```sh
cargo run -p fujimod-fuji-wireless --example import -- --register
cargo run -p fujimod-fuji-wireless --example import -- --listen DIRECTORY
cargo run -p fujimod-fuji-wireless --example import -- HOST:PORT DIRECTORY track.gpx -18000 -30
cargo run -p fujimod-photo-metadata --bin geotag -- track.gpx input.jpg output.jpg -18000 -30
```

## Camera clock

`clock::read(&mut session).await?` reports the PTP DateTime value and whether
the current mode advertises writes. To set a clock explicitly, pass a validated
`clock::DateTime::parse("20261212T152300")?` to `clock::set`. It checks the
current descriptor, submits one write and returns the observed time. Inspect
that time before reporting a match. A failed readback leaves the result
unknown. The USB example accepts `clock` and `set-clock YYYYMMDDThhmmss`.

The [GFX100RF descriptor](https://github.com/Junsudo/fuji-ptp-notes/blob/4cb8503f48e9739dda8f1589d1b79a33b1cc9f2c/data/gfx100rf_tether_propdesc.tsv#L10)
reports property 5011 as a writable string. [Measurements](https://github.com/Junsudo/fuji-ptp-notes/blob/4cb8503f48e9739dda8f1589d1b79a33b1cc9f2c/TETHER.md#4-session-behaviour)
show zero seconds through the vendor SDK. Avoid estimating second-level
drift from a clock of unknown precision. [Bluetooth clock sync](crates/fuji-bluetooth/SYNC.md)
uses a separate service.

For imports, `Disk::with_camera_date_fallback()` opts into using the original
photo's PTP capture date if EXIF lacks DateTimeOriginal. Leave it disabled
for bodies reporting placeholder dates. Supply a UTC offset for local times.
Use [separate track segments](crates/photo-metadata/README.md#track-geotagging)
to prevent interpolation across gaps in location recording.

## Browse and save selected photos

Use `camera::photos::Library` when the user chooses photos. Open one library
for the current connection and keep it while paging.

- **USB storage** — call `Library::storage(&mut session, camera_name, storage_id, 0, limits).await?`.
  The camera must support listing objects and reading partial objects. Parent
  zero includes all objects. A folder cannot be downloaded as a photo.
- **Direct Wi-Fi** — after `open_gallery`, call
  `Library::connected(&mut direct.session, &direct.camera, limits)?`.
- **Wi-Fi launched over Bluetooth** — after `link.open_gallery`, call
  `link.photos(limits)?`. The link supplies the PTP camera name.

All three take `CatalogLimits` for object count, page length and thumbnail bytes.
The same calls work after opening any of them.

```rust,ignore
let page = library.page(0, 12, || canceled()).await?;
if let Some(first) = page.first() {
    let preview = library.thumbnail(first, || canceled()).await?;
    show_thumbnail(first.filename(), &preview);
}
let selected = choose_entries(&page);
if !selected.is_empty() {
    let result = library.download(&selected, &mut disk, batch_limits, |progress| {
        show_progress(progress);
        !canceled()
    }).await?;
    show_counts(result.saved, result.skipped);
}
```

The app supplies the selection, display and cancellation callbacks. Page
and thumbnail callbacks return true to cancel. Download callbacks return
true to continue. `battery_level().await?` returns a coarse fraction where
the camera reports a known scale. USB storage and older Wi-Fi return `None`.
The app never needs to select a phone protocol to read the battery.

Keep entries only for the library that listed them. Use `size_hint()` for
display. The SDK checks the original metadata before delivery and rejects
ambiguous receipts in a selection. Set `BatchLimits` for count, per-file
and total bytes, item timeout and cleanup timeout. Use the same camera name
and `Disk` as PC AUTO SAVE to share receipts, resume and local geotagging.
A failed connection can leave completed files. Reopen the session and select
again using the current list. See [gallery transfers](crates/fuji-wireless/GALLERY.md#lazy-app-gallery-catalog)
for the Wi-Fi protocol details.

## Import a look and review a custom slot

Use [`raw_conversion::look::Source`](crates/raw-conversion/README.md#import-a-portable-camera-recipe)
to extract one portable recipe from a local photo, X RAW Studio profile, FujiKit
document or supported backup. This step runs offline. Inspect `unresolved()`
before accepting a subset. A photograph only records some of the original settings.

```sh
cargo run -p fujimod-raw-conversion --example recipe_file -- photo DSCF0001.JPG
cargo run -p fujimod-raw-conversion --example recipe_file -- fp3 look.FP3
cargo run -p fujimod-raw-conversion --example recipe_file -- fujikit looks.json 2
```

The example prints portable JSON on success. Use a fresh file for saved output.
Photo imports leave the white-balance shift unresolved by default. Use
`--wb-shift-scale times20` or `--wb-shift-scale direct` before `photo` when
the [source encoding](crates/raw-conversion/MAKERNOTES.md) is known.
To send settings to a stock camera, select USB RAW CONV./BACKUP RESTORE,
read the destination, and [review compatibility](crates/fuji-ptp/REVIEW.md).
The USB example supports `export-recipe 2 look.json` and
`review-recipe 2 look.json`. Reading a slot changes the camera's edit cursor.
The review displays changes and any incompatibilities with C2. It uses the
read-only profile, so it also reports the missing write qualification.

For a qualified body, `apply-recipe 2 look.json recovery.json --qualification REFERENCE`
requires the caller's qualification reference for that exact body and firmware.
It captures every slot, checks the requested patch, saves a new recovery
archive, and prompts for `APPLY C2` in a terminal before changing C2. The
destination name stays unchanged. See [the example](crates/fujimod/examples/camera_usb.rs)
for the same sequence an application can use with its own storage and approval UI.

## Share a recipe with FujiMod

Use `qr::Document` with a FujiMod recipe file to display a code on the phone.
On a camera with FujiMod QR sharing, choose DRIVE → QR CODE SCANNER, review the
recipe and choose ADD TO LIBRARY. The camera reads the display directly.
For a stock camera, a supported settings write uses USB and a separate
confirmation. See [QR sharing](crates/qr/README.md) for the reverse direction.

## Direct camera Wi-Fi

With the network already selected, [`wireless::native::open`](crates/fuji-wireless/README.md#direct-wi-fi-sessions)
connects without Bluetooth. The [Wi-Fi example](crates/fuji-wireless/examples/README.md#direct-wi-fi-commands)
exposes listing, newest photos, thumbnails, resized JPEGs, original downloads,
camera selection, live view and legacy capture. Direct and Bluetooth-launched
sessions share `wireless::client::CameraSession` and its `Access` polling limits.

## From Bluetooth to a camera network

Enable `camera-ble` to use the [shared native central](crates/fujimod/BLUETOOTH_NATIVE.md)
with CoreBluetooth, Android BluetoothGatt or Linux BlueZ. The optional adapter
uses Tokio and btleplug. `camera-sdk` alone keeps the platform and runtime
caller-supplied. Secure registration requires an OS bond verifier.

Use [`handoff::Link`](crates/fujimod/src/camera/handoff.rs) for a camera
that launches its own access point. PC AUTO SAVE instead joins an existing
network and uses the listener above.

1. Call `bluetooth::workflow::connect_registered`. Persist `registered.saved()`
   before calling `registered.launch_wifi` so cancellation cannot lose a
   successful pairing. Choose a name that fits both introductions (at most
   29 UTF-8 bytes and 26 UTF-16 units). If the registration is already saved,
   `prepare_wifi_handoff` can perform both steps together.
2. Choose the intended `WifiFunction` and [network policy](crates/fuji-bluetooth/README.md#open-and-protected-camera-access-points).
   An open access point requires opt-in. Discovery and password errors fail
   the handoff. Keep credentials out of logs.
3. Pass the handoff and a `handoff::Network` adapter to `Link::new`.
   The adapter joins the requested network, returns the local IPv4 address,
   and provides `Connector` sockets bound to that network and camera. Use
   native deadlines and keep Nagle enabled. The PTP acknowledgment alone
   cannot verify network identity.
4. Call `link.connect_or_close(&mut platform, timeout, per_step_timeout, canceled)`
   once. The link keeps BLE connected and uses the registered name.
   On a failed first attempt, `LaunchError::Failed` reports the stage
   (preflight, network join, command socket or camera session), the original
   error and any cleanup failures. A repeat call leaves the link untouched.

| Bluetooth function | Wi-Fi operation                                                                                                                                                                 |
| ------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `InCameraViewing`  | Call `open_gallery` and use `gallery()` for the session and negotiated listing. A remote-capable legacy gallery can transition with `Entry::LegacyGallery`.                     |
| `RemoteShooting`   | Call `start_remote` with the supported direct entry. Access negotiation checks the profile before mode writes. Borrow `remote()` for shooting controls and event/video streams. |
| `ImportImage`      | Use `import()` to obtain the command session before its first event read. Use `receive_selected` only for a camera offering the legacy selection protocol.                      |

Call `link.close(&mut platform, per_step_timeout)` after use or a dropped
future. If you manage cleanup yourself with `link.connect(timeout, canceled)`,
call `close` on startup failure too. Keep both the operation and cleanup errors.
Close attempts capture termination, PTP close, network release and BLE
disconnect in that order. Each gets a separate deadline. A subsequent
close can retry outstanding network or BLE cleanup. If shutdown was dropped
during PTP teardown, it reports `InterruptedSession` without replaying commands.
Discard a poisoned command socket. The platform must also release abandoned
connections and handle partially completed joins. See the [scripted adapter tests](crates/fujimod/tests/handoff.rs).

## Other connection modes

- **Camera Remote and XApp.** Use `Client::camera_remote` with
  `connect_camera_remote`, then
  `gallery::open_detected` for browsing. For camera-offered legacy
  transfers, use `gallery::receive_selected` instead. Keep handles scoped to the current
  SD card slot and filter. Use [`gallery::Catalog`](crates/fuji-wireless/GALLERY.md#lazy-app-gallery-catalog)
  for lazy pages, cached sorting, thumbnail requests and original selection.
  Apply [date or star filters](crates/fuji-wireless/GALLERY.md#typed-date-and-rating-filters)
  before building a catalog. A successful change replaces its handle list.
  `SelectionStatus::changes` retains the full sequence of camera updates.
  Use `gallery::inspect_original` for EXIF dates
  when the camera reports a placeholder. Its `download` method checks the
  object again before saving it. For multiple photos, convert inspections
  to `BatchItem`s and use `gallery::download_batch` with an explicit time
  and byte budget. Use `download_original` for direct transfers
  or `download_resized` for a bounded XApp JPEG. For
  [resized batches](crates/fuji-wireless/RESIZED_BATCH.md), save each resolution
  separately so a smaller copy never marks the original saved.
- **Wi-Fi remote shooting.** Choose a [remote entry sequence](crates/fuji-wireless/REMOTE.md)
  for `wireless::remote_session::Shooting`. Supply a connector and deadlines.
  Read events and video independently. For a legacy still, `capture_photo`
  owns the event reader until preview delivery and completion. Retrieve
  `take_capture_notifications()` before another capture.
  Call `stop` even after a startup error
  so a capture opened before the failure can be terminated.
- **Legacy Wi-Fi location.** For a session already in geotagging mode, use
  [`wireless::geotag`](crates/fuji-wireless/GEOTAG.md) to encode and send
  a single fix. PC AUTO SAVE geotags files locally.
- **USB SD card reader.** Use storage IDs and `fuji::media` for browsing,
  pairing RAW and JPEG files, previews, checked ranges and resumable downloads.
  Use [`download_whole`](crates/fuji-ptp/MEDIA.md#whole-object-streaming-and-large-movies)
  for GetObject transfers, including movies with an independently resolved size.
  Confirm protection, rating and deletion support on the active connection.
- **Camera-initiated wireless capture.** For [advertised-port PCSS](crates/fuji-wireless/GALLERY.md#advertised-port-wireless-tethering),
  use `wireless::tether::connect_advertised`, then `refresh` and `poll` for
  object handles. Use `inspect` and `receive` to save one file at a time.
  The camera keeps shooting priority and the receiver leaves files in place.
- **Host-controlled tether shooting.** Use `fuji::tether::Tether` over USB or a negotiated
  wireless tether session. Use `set_focus_position` to check lens movement
  and [`histogram`](crates/fuji-ptp/HISTOGRAM.md) for live exposure diagnostics.
  Supply frames for timed shooting, exposure brackets
  or focus stacking. On a streaming transport, `save_streamed` and
  `sequence_streamed` deliver chunks to a `CaptureSink`. A successful `finish`
  means the file is durable. The SDK checks the object again before deleting
  it from the camera. Use [`capture_paced`](crates/fuji-ptp/TETHER.md#destination-paced-capture)
  to reserve space for a whole exposure before autofocus, including both files
  for RAW+JPEG. Call `release` on all exits. Wireless PCSS discovery alone does not identify
  the framing on the command port. Use [standard PTP/IP](crates/ptp/IP.md)
  only with a peer known to speak it.
- **USB RAW CONV./BACKUP RESTORE.** Use `settings::Target::Live` for current
  settings and `Slot(1)` through `Slot(caps.slots)` for stored looks. Read a snapshot,
  check the planned changes and save recovery data before authorizing writes.
  For [RAW development](crates/raw-conversion/README.md#app-sessions), upload
  a RAF with `raw_conversion::development::Development`. Use `preview` for a
  JPEG draft or `start` for a final JPEG, TIFF or HEIF image. Use the
  [returned format](crates/raw-conversion/README.md#output-formats) to choose
  the file extension. Acknowledge each image after saving it. `recipe::from_native_look`
  in that crate rejects unresolved backup fields.
  A slot archive stores recipes, names and unrecognized values for inspection.
  Use `Archive::slot` to recover the original read bytes. Unknown active
  settings block restore. A native backup is a
  body-specific binary that may also contain pairing and network secrets.
  Keep both private. Follow the [settings restrictions](crates/fuji-ptp/SETTINGS.md).
- **Bluetooth.** Implement `GattClient` and `workflow::BlePlatform` for discovery,
  connection and bonding. Use `connect_registered` for a BLE session or
  `prepare_wifi_handoff` to launch the camera access point. Persist the
  registration even if Wi-Fi launch fails after successful pairing. Keep the
  BLE connection open through the handoff. For settings, use
  [`Registered::backup_bound`](crates/fuji-bluetooth/README.md) and save the
  registration separately. Reopen the backup, review it, then use
  `restore_approved` on the matching registered camera. Reconnect and use
  [`verify_restored`](crates/fuji-bluetooth/README.md#read-back-a-reviewed-restore-after-reconnect)
  to compare the expanded settings with the approved backup.
  `Camera::sync_location` sends a live fix to the camera. For XApp prompts
  or scheduled clock and position updates, use the opt-in
  [background service](crates/fuji-bluetooth/SYNC.md). Local GPX matching
  works separately on already captured photos. To embed a measured fix
  including UTC, accuracy or direction, use `photo_metadata::write_gps_details`.
  Use `bluetooth::remote::RemoteButtons::from_registered` to keep the saved
  binding during remote control. [Cancellable pulses](crates/fuji-bluetooth/README.md#registered-remote-ownership-and-graceful-cancellation)
  attempt release when the signal fires. Dropping a pending future still
  requires explicit recovery.
- **Bluetooth grip.** To act as a TG-BT1 accessory, implement a GATT server
  and use [`bluetooth::grip`](crates/fuji-bluetooth/GRIP.md) for shutter,
  focus, movie and two-speed power zoom. The camera connects to the phone.
  Drive the hold timeout from a platform timer.

Use one owner for each command channel. If an in-flight transaction is
interrupted, reconnect. An OS camera framework that owns the PTP session can
use `Session::attached` with `ManagedTransport` and a `TransactionHandler`.

## USB access

For an OS-owned session, implement [`ptp::PacketHandler`](crates/ptp/MANAGED.md)
and attach to the existing session. The app supplies the platform binding,
such as ImageCaptureCore on Apple platforms. For native bulk USB access,
[`Connection::into_ptp`](crates/usb/README.md#native-stock-camera-ptp-endpoints)
returns a bulk pipe and an optional interrupt reader sharing one interface.

## Native USB example

Run the [USB adapter](crates/fujimod/examples/camera_usb.rs) with one connected
camera. Pass `--help` to list commands without connecting.

```sh
cargo run -p fujimod --features camera-sdk,usb --example camera_usb -- inspect
```

Use `controls` to list codes, known names and groups, descriptor types and access without printing values.
Use `watch 10 5007 500f` for ten [read-only polls](crates/fuji-ptp/MONITOR.md)
of aperture and ISO. Codes are hexadecimal. The first poll reports availability
and later polls flag changed codes without logging values. Use `battery` for
[advertised battery readings](crates/fuji-ptp/BATTERY.md) and documented field layouts.
Replace `inspect` with `list`, `slot 1`, `archive slots.json`, `diff slots.json`,
`backup camera.dat` or `preview frame.jpg` in the corresponding mode.
Reading a stored slot moves the camera's edit cursor. `shoot DIRECTORY 2`
requests one exposure and expects two files, for example RAW plus JPEG.
Choose the count for the current camera configuration. `drain DIRECTORY`
saves pending tether captures. Both capture commands release volatile
camera objects only after saving them. Outputs are created without overwriting.

Use `list` to find a handle, then `download 0x1a photo.raf 100000000` to
stream one file with a 100,000,000-byte limit. Handles accept decimal or
hexadecimal. The example publishes a new file only after the transfer,
size and identity checks succeed. It leaves the original on the camera.
`event` waits up to 30 seconds for one interrupt event on native USB.

In USB tether mode, `histogram` reports channel diagnostics from live view.
For [bounded previews](crates/fuji-ptp/LIVE_VIEW.md), select a supported
resolution, read with `preview_frame` and call `release_preview` on the same
tether before another read.
`focus-position` reads the current lens position. `focus-position -20` requests
a move in signed lens units and checks the reported position.
`focus-area` lists the current AF position, size and
allowed range. `focus-area -2 1 3` moves the area if all three values are
supported. `autofocus` runs one focus cycle and releases the lock without
taking a photo.

## Inspect settings offline

The [settings file example](crates/fuji-ptp/examples/settings_file.rs)
runs offline. For an X100VI 1.31 backup, use the firmware version as shown.
Use `slot` for a human-readable listing or `look` for a partial recipe in JSON.
Unresolved values go to standard error. The diff covers mapped editable fields.
The read-only X-T5 commands use the [published sample layout](crates/fuji-ptp/SETTINGS.md#x-t5-native-backup-inspection-read-only).
The firmware version of that sample is unknown. The checksum command returns a
failure status on a mismatch. The X-T5 diff compares mapped settings only.
Use the [legacy inspector](crates/fuji-ptp/SETTINGS.md#x100f-and-x-t3-native-backup-inspection)
for X100F and X-T3 files. Only the X-T3 has a known checksum rule in this pair.
The recipe importer requires a matching X-T3 checksum and reports unmapped values.
Use [X-E5 dial positions](crates/fuji-ptp/XE5_DIAL.md) for FS1 to FS3.
These have a separate layout from the seven C banks.

```sh
cargo run -p fujimod-fuji-ptp --example settings_file -- slot 1.31 camera.dat 1
cargo run -p fujimod-fuji-ptp --example settings_file -- look 1.31 camera.dat 1
cargo run -p fujimod-fuji-ptp --example settings_file -- x100vi-plan 1.31 camera.dat 1 recipe.json
cargo run -p fujimod-fuji-ptp --example settings_file -- diff 1.31 before.dat after.dat
cargo run -p fujimod-fuji-ptp --example settings_file -- xt5-slot xt5.dat 7
cargo run -p fujimod-fuji-ptp --example settings_file -- xt5-look xt5.dat 1
cargo run -p fujimod-fuji-ptp --example settings_file -- xt5-checksum xt5.dat
cargo run -p fujimod-fuji-ptp --example settings_file -- xt5-diff xt5.dat changed.dat
cargo run -p fujimod-fuji-ptp --example settings_file -- legacy-slot x100f.dat 7
cargo run -p fujimod-fuji-ptp --example settings_file -- legacy-look xt3.dat 1
cargo run -p fujimod-fuji-ptp --example settings_file -- legacy-checksum xt3.dat
cargo run -p fujimod-fuji-ptp --example settings_file -- legacy-plan xt3.dat 1 recipe.json
cargo run -p fujimod-fuji-ptp --example settings_file -- legacy-diff x100f.dat changed.dat
cargo run -p fujimod-raw-conversion --example recipe_file -- legacy xt3.dat 1
cargo run -p fujimod-fuji-ptp --example settings_file -- xe5-plan xe5.dat 3 recipe.json
cargo run -p fujimod-raw-conversion --example recipe_file -- xe5-dial xe5.dat 3
```

## Coverage and verification

The X70 1.10 and X100T 1.11 emulator tests register a PC and import one
photo. The X70 also completes an import with zero new photos. Scripted
peers test wire behavior without establishing physical-camera compatibility.

Settings maps include X100VI 1.31/1.32, X-T5 4.00/4.20, X-H2 5.20 and
narrower profiles for X-T30 II 2.04 and [X-E5 1.12](crates/fuji-ptp/SETTINGS.md#x-e5-112-custom-slots). GFX100RF measurements are read-only.
The [X-T50](crates/fuji-ptp/XT50.md) has seven slots (1.31 read-only, 1.32
limited writes). The [GFX100S 2.13 and X-M5 1.30](crates/fuji-ptp/BANK_REPORTS.md)
have six and four respectively. These three profiles cover stored looks only.
[X-S20](crates/fuji-ptp/XS20.md) exposes raw snapshots of advertised bank
settings for C1 to C4 and names when advertised. Reading a slot changes the edit cursor.

The [USB restore API](crates/fuji-ptp/SETTINGS.md#native-usb-backup-and-restore)
supports original downloads for X100F, X-T3, X-T5, X-S20, X-E5 and X100VI 1.31
with explicit firmware qualification. The [restore workflow](crates/fuji-ptp/RESTORE.md)
also accepts reviewed [X100VI 1.31 edits](crates/fuji-ptp/X100VI_RECIPE.md),
[X100F and X-T3 bank edits](crates/fuji-ptp/LEGACY_BACKUP.md) and
[X-E5 dial edits](crates/fuji-ptp/XE5_DIAL.md) based on a fresh download.
After reconnecting, check which requested bytes persisted with `RestorePlan::readback`.
Other bodies can use generic operations and advertised
controls without inheriting these write maps. In the BLE client role, movie,
zoom, standby, activity and vitals need caller-supplied profiles. Legacy Wi-Fi
GPS mode negotiation and resized transfer lack qualified sequences. Sources and test boundaries
are recorded with each protocol.

```sh
cargo test --locked -p fujimod --features camera-sdk --test handoff --test photos --test shutter --test clock --test selection --test publication
cargo test --locked -p fujimod --features camera-ble --test ble_catalog --test ble_inbox --test ble_native
cargo test --locked --all-targets -p fujimod-ptp -p fujimod-fuji-ptp -p fujimod-fuji-wireless -p fujimod-fuji-bluetooth -p fujimod-photo-metadata -p fujimod-qr -p fujimod-raw-conversion
cargo test --locked -p fujimod --features camera-sdk,usb --example camera_usb
cargo test --locked -p fujimod-mcp-camera --features dynarmic --lib pc_auto_save
```

The emulator tests require an openable X70 1.10 in `FUJIMOD_FIRMWARE_LIBRARY`.
