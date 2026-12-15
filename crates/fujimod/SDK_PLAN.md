# Camera SDK and emulator plan

Use this list to choose the next SDK change. Close an item only with a link to
its implementation and a test or a camera result. Track hardware results by
model, firmware, camera mode, platform and operation. A successful build or a
scripted peer covers only that layer.

**First milestone** — receive and geotag photos over PC AUTO SAVE on Android,
iPhone, iPad and Mac. Start camera testing with X70 1.10 and X100T 1.11.
The SDK covers all bodies with supported operations. Pick capabilities by
the current mode, advertised operations and verified model-specific mappings.

## 1. Share the platform boundary

The SDK owns the transport adapters, portable camera operations and their
test tools. The [companion](https://github.com/justjake/fujimod/pull/1352)
owns app integration, permission prompts and the user interface. Camera mods
are separate consumers of the emulated hardware.

**Next emulator checks** — qualify the X100T import path in section 3 and
get reproducible X-E5 advertising and SDK discovery in section 4. These can
proceed independently of each other and of app development.

- [x] Share automatic and [interactive PC AUTO SAVE](SELECTION.md) with
      [protocol tests](../fuji-wireless/tests/selection.rs), [native loopback
      tests](../fuji-wireless/tests/receiver.rs) and [queued UI replies](tests/selection.rs).
      Test GetThumb refusal and [embedded previews](../photo-metadata/THUMBNAIL.md)
      from original bytes.
- [x] Separate [platform publication](PUBLICATION.md) from local download
      receipts. Test [restart and recovery](../fuji-wireless/tests/library.rs)
      and [geotagged file handoff](tests/publication.rs) with synthetic publishers.
- [x] Expose a shared [receiver](../fuji-wireless/RECEIVER.md), [photo library](../../SDK.md#browse-and-save-selected-photos),
      [shutter](SHUTTER.md) and [Bluetooth to Wi-Fi handoff](../../SDK.md#from-bluetooth-to-a-camera-network).
      The [handoff tests](tests/handoff.rs) cover failed joins and cleanup.
- [x] Provide a [native Bluetooth central](BLUETOOTH_NATIVE.md) with
      [registration, cancellation and reconnect tests](tests/ble_native.rs),
      [notification routing](tests/ble_inbox.rs) and a [Linux backend test](tests/bluez.sh).
- [ ] Verify OS bond identity, app permissions and native notification delivery
      on each platform. Test cold starts and power changes with a paired camera.
- [ ] Verify the SDK contract for typed requests, progress, cancellation,
      cleanup errors and file ownership. Test existing registrations and receipts
      when moving from discovery names to PTP identities.
- [ ] Test a common adapter contract with denied permissions, user cancellation,
      busy cameras, interrupted I/O, dropped connections and a fresh reconnect.
      Assert that reconnect never replays a shutter, restore or delete.
- [ ] Exercise platform bindings with repeatable tests on each target in the
      table. Include suspend, resume, app termination, network changes and storage
      exhaustion. Track which operations require the app to stay in the foreground.

Rust owns discovery messages, PTP framing, BLE payloads, mode negotiation,
retry decisions, file identity, transfer progress, receipts, EXIF and GPS.
Keep native code limited to OS operations. Reuse the existing adapters below
where the platform allows them. Share the Apple implementation across its
three targets, and try the same desktop USB implementation on Mac and Linux.

| Boundary             | Existing Rust interface                                                                                                    | Native responsibility                                                                   |
| -------------------- | -------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------- |
| Bluetooth central    | [BlePlatform and GattClient](../fuji-bluetooth/README.md#portable-reconnect-and-wi-fi-handoff)                             | Authorize the [central](BLUETOOTH_NATIVE.md), verify bonds and store opaque identities  |
| Bluetooth accessory  | [Grip](../fuji-bluetooth/GRIP.md)                                                                                          | Advertise, host services and report peer disconnects where available                    |
| USB PTP              | [Managed session](../ptp/MANAGED.md) or [bulk and interrupt endpoints](../usb/README.md#native-stock-camera-ptp-endpoints) | Get consent and own the camera session or claim the interface, never both               |
| Network              | [Network](src/camera/handoff.rs), [native sockets](../fuji-wireless/README.md#direct-wi-fi-sessions)                       | Join and leave, route each socket, grant local network access. Preserve Nagle           |
| Location and storage | [Provider](../fuji-bluetooth/SYNC.md), [Track](../photo-metadata/README.md), [Destination](../fuji-wireless/src/import.rs) | Supply permissions, timestamps and fixes. Publish durable files into the chosen library |

## 2. Qualify the platforms

The following are implementation targets. The core build uses `camera-sdk`.
The desktop USB example also enables `usb`. Neither result proves device access.

| Priority | Platform       | Verified without a camera                                           | Remaining integration work                                                                                                                   |
| -------- | -------------- | ------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------- |
| First    | Android        | ARM64 core and BLE builds                                           | Kotlin bindings, BLE Java/JNI setup, USB host permission and endpoints, network selection and durable file handoff                           |
| First    | iOS and iPadOS | ARM64 device and simulator core and BLE builds                      | Exercise Swift bindings for the shared BLE central, network selection, managed USB where available and file handoff on both phone and tablet |
| First    | macOS          | ARM64 tests, Intel core build, USB and BLE examples checked on both | Share Swift adapters, test managed and direct USB separately, handle competing image importers                                               |
| Next     | Linux          | ARM64 SDK and mock BlueZ tests, x86-64 USB example tests            | BlueZ bond verification, network selection, USB permissions and real-device tests                                                            |
| Deferred | Windows        | x86-64 core build                                                   | Native USB example toolchain, BLE and networking adapters, driver choice and hardware tests when a host is available                         |

For Linux, run the following on the target or in a Linux container. The first
suite excludes the optional RAW command-line USB adapter. The second covers the
desktop USB example without connecting to a camera.

```sh
cargo test --locked --no-default-features --tests -p fujimod --features fujimod/camera-ble -p fujimod-ptp -p fujimod-fuji-ptp -p fujimod-fuji-bluetooth -p fujimod-fuji-wireless -p fujimod-photo-metadata -p fujimod-qr -p fujimod-raw-conversion
cargo test --locked -p fujimod --features camera-sdk,usb --example camera_usb
```

## 3. Prove the first import

- [x] Register, import a new photo, then finish with zero new photos in the
      [X70 emulator](../mcp-camera/src/camera/pc_auto_save.rs). The emulator uses
      the virtual PC. [Loopback tests](../fuji-wireless/tests/receiver.rs) exercise
      the native receiver separately.
- [x] Match GPS by capture time, preserve existing GPS and originals, retain
      original receipts after rewriting, and skip gaps in the location track.
      See [camera date tests](../fuji-wireless/tests/camera_dates.rs) and
      [track tests](../photo-metadata/tests/ptp_time.rs).
- [ ] Run the same menu workflow on X100T 1.11 in the emulator and record
      completion, cancellation and interruption behavior.
- [ ] On both physical cameras, register a fresh destination and test new,
      mixed and already-saved offers. Check camera completion, disconnect during
      a large transfer, resume, no overwrite and camera names sharing a destination.
- [ ] Verify the JPEG and RAF files handed to the publisher have the expected
      GPS and capture time. Repeat with location denied, unknown offset, an
      interrupted track, camera clock drift and a failed publication callback.

## 4. Run both radios against camera firmware

The first PC AUTO SAVE release can proceed independently. The
[X70 Wi-Fi path](../emulator-parts-wifi/README.md) uses the MT5931.
On the [X-E5](../emulator-parts-bluetooth/README.md#controller-identification),
the CYW43455 presents independent Bluetooth UART and Wi-Fi SDIO interfaces.

- [x] Boot X-E5 1.12, enter pairing through physical controls and drive the
      [controller download](../emulator-parts-bluetooth/README.md#camera-execution)
      from firmware. Test the SDK against a [scripted host](../fuji-bluetooth/tests/virtual_controller.rs).
- [ ] Make cold boots reproducible. Require advertising, then run
      [SDK discovery](../emulator-camera/examples/bluetooth/phone.rs) against
      firmware with `--expect gatt`. Verify the registration prompt, security,
      reconnect after power loss and a visible action such as remote shutter.
- [x] Route [CYW43455 station traffic](../emulator-parts-cyw43455/README.md)
      through SDIO to the virtual PC for [discovery and registration](../emulator-parts-cyw43455/tests/station.rs)
      on an explicitly associated open network.
- [ ] Connect the XP5 host to SDIO. Verify power, enumeration, backplane access,
      download, startup signaling, flow control and interrupts from firmware.
      Exercise scan, association, authentication and camera access point events.
- [ ] Give the simulated phone a protected network join. Carry credentials from
      Bluetooth through Wi-Fi handoff, then browse and transfer an original over
      PTP. Compare bytes and assert the stock camera's completion state.
      Test a dropped link, cancellation, retry and an already-saved offer.
- [ ] Exercise existing mods through the emulated devices. Check for
      [advertising payload changes and restoration](../emulator-parts-bluetooth/README.md#passive-advertising-check).
      Support peer-to-peer Wi-Fi frames, channel changes and virtual timing.
      Verify discovery, byte-for-byte transfer and recovery with a simulated peer.
      Keep sender logic in the mod and application protocols out of chip models.

## 5. Close camera feature gaps

These items extend the [implemented workflows](../../SDK.md). Keep operations
with missing wire evidence separate from operations awaiting integration tests.

- [ ] **Photo transfer.** Qualify GetThumb and embedded EXIF previews on hardware. Verify camera-selected imports
      and dual SD card behavior. Qualify newer automatic transfer mode 21, legacy
      resizing and legacy GPS mode entry from actual exchanges.
- [ ] **Remote shooting.** Verify still capture on the newer phone protocol.
      Exercise focus, movie recording, event and video reconnects and cancellation
      without multiple exposures. Verify [live-view release](../fuji-ptp/LIVE_VIEW.md)
      with simultaneous preview and capture objects.
- [ ] **Tethering.** Verify initialization after SDK-style network discovery,
      camera-priority and host-priority behavior, restoration of priority, RAW and
      JPEG delivery, and sustained capture under backpressure.
- [ ] **Bluetooth.** Qualify both pairing generations, time and location
      prompts, wake and handoff. Obtain verified commands for client-role movie,
      zoom, standby, activity and vitals. Distinguish the accessory role.
- [ ] **Settings.** Qualify each writable body and firmware with a backup,
      one reviewed change, readback, restore and restart. Verify native USB and BLE
      backup round trips separately. Extend custom bank, name, recipe and dial
      mappings from evidence. Start with the [existing maps](../../SDK.md#coverage-and-verification).
- [ ] **RAW and metadata.** Compare single and batch conversions against camera
      output for each supported profile, including substitutions, TIFF and HEIF.
      Check recipe extraction, paired originals and GPS with real files.
- [ ] **Interchange.** Test FujiMod v1 QR import/export with a compatible
      camera. Keep third-party QR schemes outside this scope.
- [ ] **Distribution.** Publish buildable Swift and Kotlin examples and a
      desktop example for each supported transport. Document dependencies, known
      limitations and an operation-by-operation hardware matrix.

## Open-source comparison

No project below is a strict substitute for the others. Compare a specific
workflow and its evidence before deciding to port code.

| Project                                                                                                       | Common ground                                                                                             | Remaining difference                                                                                                                                                                                                                                                                                                                            |
| ------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [libfuji](https://github.com/petabyt/libfuji/tree/59034fb7aa26a7a62f9c20e2f5f9442454753c1f)                   | Both phone Wi-Fi generations, basic and secure BLE, PC AUTO SAVE, USB and wireless tether, RAW conversion | Its [experimental AUTO SAVE thumbnail path](https://github.com/petabyt/libfuji/blob/59034fb7aa26a7a62f9c20e2f5f9442454753c1f/lib/fuji.c#L687-L753) requests partial EXIF. FujiMod uses GetThumb for selection and extracts EXIF during the original transfer. FujiMod adds track-based geotagging, durable receipts and reviewed recipe changes |
| [FujiKit](https://github.com/maam00/fujikit/tree/becd89398116602c0a6151a02d1cdb528f758c91)                    | USB custom settings, backups, BLE wake, Wi-Fi import, in-camera RAW conversion                            | FujiKit ships Apple adapters, a slot qualification workflow and a look-count report. It reports physical slot-write verification on X100VI 1.31 and X-E5 1.12. FujiMod adds PC AUTO SAVE, tether sequences and cross-platform Rust protocols                                                                                                    |
| [Fuji Bridge](https://github.com/Th0rgal/fuji-bridge/tree/66721e82345b637f8c1e045cc381708189dcf859)           | Rust BLE, USB and Wi-Fi import, paired files, MakerNotes and resumed downloads                            | Fuji Bridge ships Android and Linux integration. Review its adapters first. FujiMod also covers PC AUTO SAVE, tether control and RAW development                                                                                                                                                                                                |
| [libgphoto2](https://github.com/gphoto/libgphoto2/tree/29e59e2d03620cb65da0ebde4ea4113a697757ca/camlibs/ptp2) | PTP operations, USB camera controls and capture                                                           | Its multi-vendor driver covers many cameras. Compare Fujifilm operations per body, including alternate live-view handles. FujiMod also implements Fujifilm phone Wi-Fi and BLE workflows                                                                                                                                                        |

FujiMod [adapted Fuji Bridge BLE code](../fuji-bluetooth/THIRD_PARTY.md)
and uses its [Wi-Fi observations](../fuji-wireless/GALLERY.md#fast-browsing-metadata).
The central uses btleplug for Android and Linux. Preserve license notices
for each source port. A protocol reference alone does not establish hardware
support.
