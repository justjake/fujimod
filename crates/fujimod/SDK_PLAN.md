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
      The [handoff tests](tests/handoff/lifecycle.rs) cover failed launches,
      independent cleanup errors, interrupted PTP shutdown and a network
      release error recovered after canceling Bluetooth cleanup.
- [x] Provide a [native Bluetooth central](BLUETOOTH_NATIVE.md) with
      [registration, cancellation and reconnect tests](tests/ble_native.rs),
      [notification routing](tests/ble_inbox.rs) and a [Linux backend test](tests/bluez.sh).
- [ ] Verify OS bond identity, app permissions and native notification delivery
      on each platform. Test cold starts and power changes with a paired camera.
- [ ] Verify the SDK contract for typed requests, progress, cancellation,
      cleanup errors and file ownership. Test existing registrations and receipts
      when moving from discovery names to PTP identities.
- [x] Test [native Bluetooth adapter lifecycle](tests/ble_native/lifecycle.rs)
      with a scripted central and peripheral. Preserve permission and cleanup
      errors separately. Test cancellation, runtime shutdown, link loss and
      reconnect without repeating a write.
- [x] Test the [common Bluetooth adapter contract](tests/common/ble_contract.rs)
      with denied permissions, user cancellation, busy cameras, interrupted I/O,
      dropped connections and a fresh reconnect. A retry observes the original
      disconnect task without issuing a second disconnect.
- [x] Test lost replies after a [Bluetooth shutter press](tests/shutter.rs),
      a [settings upload](../fuji-ptp/tests/backup.rs) and a [tethered photo deletion](../fuji-ptp/tests/tether.rs).
      Scripted reconnects issue no automatic replay. [Tether cleanup](../fuji-ptp/TETHER.md)
      reports simultaneous failures separately.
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
- [x] Register the X100T 1.11 and import a photo through the virtual PC.
      The [firmware test](../mcp-camera/src/camera/pc_auto_save.rs) resets
      wireless settings through the menu to initialize the camera name.
- [ ] Verify repeated offers, cancellation and interruption on X100T.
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
- [x] Route [active scanning](../emulator-parts-bluetooth/src/scan.rs) through PL011.
      Test separate advertising and response reports, duplicate filtering, missed
      responses and [restore during a scan](../emulator-xp5-board/src/board/uart.rs).
- [x] Time legacy scan windows from the [UART board clock](../emulator-ip-arm/src/pl011.rs).
      Test off-channel packets, scan gaps and [checkpoint replay on channel 38](../emulator-xp5-board/src/board/uart.rs).
- [x] Schedule [ADV_IND and addressed replies](../emulator-parts-bluetooth/src/advertising.rs)
      on the UART board clock. Use separate scan and connection opportunities
      for the [phone](../emulator-camera/examples/bluetooth/advertising.rs).
      Verify X-E5 bonded reconnect and geotagged capture on that path.
- [x] Pass a timed [CONNECT_IND](../emulator-parts-bluetooth/src/connection.rs)
      through PL011. Test the negotiated HCI event, channel selection and restore.
- [x] Test [first data packets, CRC and supervision](../emulator-parts-bluetooth/src/packet.rs)
      using explicit peer traffic and deadlines.
- [x] Drive [CRC-checked advertising and connection events](../emulator-camera/examples/bluetooth/advertising.rs)
      from the phone through PL011. Exercise idle traffic, missed events and supervision expiry.
- [x] Widen [receive windows](../emulator-parts-bluetooth/src/supervision.rs)
      by the negotiated sleep clock accuracy. Test early and late arrivals,
      missed events, duplicates and restore with an exact receiver clock.
- [x] Test [peripheral data replies](../emulator-parts-bluetooth/src/packet/exchange.rs),
      independent receiver drift, UART delivery and retransmission across restore.
- [ ] Carry the encrypted phone exchange through the Link Layer. Exercise
      LL control procedures and multiple packet pairs per connection event.
- [x] Observe X-E5 secure pairing advertising. Run [SDK discovery](../emulator-camera/examples/bluetooth/phone.rs)
      against firmware. Confirm the [pairing prompt](../emulator-parts-bluetooth/README.md#repeating-a-pairing-run)
      through the panel and verify legacy session key agreement and distribution.
- [x] Run the [Secure Connections exchange](../emulator-camera/examples/bluetooth/sc.rs)
      with Numeric Comparison against X-E5 1.12. The SDK completed status,
      client name and subscriptions. The [location run](../emulator-parts-bluetooth/README.md#repeating-a-pairing-run)
      received an acknowledgment and read back the sync flag after five seconds.
- [x] Complete the X-E5 confirmation screen through [both prompt subscriptions](../fuji-bluetooth/src/workflow.rs).
      The [virtual phone](../emulator-camera/examples/bluetooth/phone.rs) received
      both prompts without sharing time or location. A separate run checked
      synthetic clock and GPS writes and the camera's location sync flag.
- [x] [Reconnect within one run](../emulator-camera/examples/bluetooth.rs) after
      disconnect. Match the complete camera tag, [resolve the rotated address](../emulator-camera/examples/bluetooth/sc.rs)
      and repeat SDK registration using the existing key without pairing again.
- [x] [Capture one new JPEG](../emulator-parts-bluetooth/README.md#checking-a-geotagged-capture)
      with an SDK Bluetooth shutter pulse on X-E5 1.12. Repeat after synthetic
      time and GPS sync and verify latitude and longitude in camera-written EXIF.
- [x] Use [addressed active scanning](../emulator-camera/examples/bluetooth/advertising.rs)
      before connecting. Test independent scan and connection filtering,
      including an unlisted scanner and a mismatched address type.
- [ ] Verify persistent bonds after power loss. Make cold boots and input timing reproducible.
- [x] [Run the X-E5 secure monitor](../emulator-parts-bluetooth/README.md#tracing-wi-fi-startup)
      during Wi-Fi wake on Unicorn. Identify the separate SDIO host and WLAN interrupt
      from the X-E5 device tree. Check [monitor state after restore](../emulator-cpu-unicorn/src/durable/aarch64/tests.rs).
- [x] Run Linux through interrupt and clock setup, [counter events](../emulator/src/board/aprofile/instructions.rs)
      and the [exclusive load fault](../emulator-cpu-unicorn/src/aprofile/tests.rs)
      during futex initialization. Reach the [UART3 probe](../emulator-parts-bluetooth/README.md#tracing-wi-fi-startup)
      and test its [interrupt wiring](../emulator-xp5-board/src/board/uart.rs).
- [x] Pass [UART3 console setup](../emulator-parts-bluetooth/README.md#tracing-wi-fi-startup)
      with the X-E5 G3 handoff. Check [clock commands and active readback](../emulator-xp5-io/src/clocks.rs).
      Linux reached initial filesystem decompression.
- [x] Reach an [AArch64 supervisor call](../emulator-parts-bluetooth/README.md#tracing-wi-fi-startup)
      and test [delivery to the guest kernel and return](../emulator-cpu-unicorn/src/aprofile/tests.rs).
- [x] Restore the [connected simulated phone and camera](../emulator-parts-bluetooth/README.md#saving-the-connected-phone)
      at an encrypted ATT receive. Compare the remaining credential reads and
      instruction counts with the uninterrupted X-E5 run.
- [x] Receive the [X-E5 Wi-Fi readiness indication and credentials](../emulator-parts-bluetooth/README.md#receiving-wi-fi-credentials-after-initial-setup)
      over Bluetooth after initial setup, with and without a new capture.
- [x] Route [CYW43455 station traffic](../emulator-parts-cyw43455/README.md)
      through SDIO to the virtual PC for [discovery and registration](../emulator-parts-cyw43455/tests/station.rs)
      on an explicitly associated open network.
- [x] Validate [SDIO transfer sizes](../emulator-ip/src/sdhci/sdio.rs) for
      independent functions and [restore CYW43455 station state](../emulator-parts-cyw43455/README.md#checkpoints)
      before TCP activity. Test a partially consumed FIFO response.
- [x] Exercise the [two-function command port](../emulator-parts-cyw43455/src/sdio.rs)
      through selection, RAM and FIFO transfers, interrupt delivery at the port
      and [deselection and reselection](../emulator-parts-cyw43455/tests/sdio.rs).
      Resume a [standby checkpoint](../emulator-parts-cyw43455/README.md#checkpoints) with an unread reply.
- [x] Identify the [X-E5 Linux driver and host patches](../emulator-parts-cyw43455/README.md#x-e5-linux-host)
      and check the selected port's [clock and pull-up registers](../emulator-parts-cyw43455/tests/sdio.rs).
- [x] Schedule [ALP and HT startup](../emulator-parts-cyw43455/src/sdio/clock.rs)
      from the X-E5 profile. Exercise both stages and restore through
      [SDH30 command deadlines](../emulator-xp5-board/src/board/wifi.rs).
- [x] Compare [four XP5 DHD modules](../emulator-parts-cyw43455/README.md#checking-the-driver-in-a-camera-update)
      and test [Linux single-block DMA and register reuse](../emulator-parts-cyw43455/tests/sdio.rs).
- [x] Reach the [X-E5 SDH30 host probe](../emulator-parts-cyw43455/README.md#x-e5-host-probe)
      in stock Linux. The initial stop was the AHB configuration read at `0xff9b8100`.
- [x] Wire [the SDH30 host](../emulator-ip/src/sdhci/sdh30.rs) to the X-E5
      setup's unassociated CYW43455. Test cold probes, selection, SDMA,
      interrupt masking and checkpoint replay through [board MMIO](../emulator-xp5-board/src/board/wifi.rs).
- [x] Read all three [virtual identification chains](../emulator-parts-cyw43455/src/sdio/cis.rs)
      through the host in a board test. Check for invalid supply declarations and overlapping tuples.
- [x] Observe stock X-E5 Linux program host power, the stable output clock
      and INTID 276. A zero command register alone cannot establish a reply.
- [x] Trace the [first kernel fault](../emulator-parts-cyw43455/README.md#first-linux-request-and-adma2)
      preceding the scheduler wait. Implement 32-bit ADMA2. Exercise linked
      descriptors with separate RAM buffers, both termination modes and malformed chains.
- [x] Observe [stock Linux issue CMD52](../emulator-parts-cyw43455/README.md#linux-command-reset)
      and follow its reset path through IO_CONTROL2. Check voltage select,
      reset and command outcome reporting in the [board tests](../emulator-xp5-board/src/board/wifi.rs).
- [x] Verify [selection and register replies](../emulator-parts-cyw43455/README.md#linux-device-selection)
      from the SDIO device under stock Linux. Cover R1 and R1b selection and silent deselection.
- [x] Confirm Linux reports the [new SDIO device at address 0001](../emulator-parts-cyw43455/README.md#linux-device-selection).
      Check user-mode counter permissions and delivery of DC ZVA write faults.
- [x] Model [interprocessor notification](../emulator-parts-cyw43455/README.md#interprocessor-notification)
      through ICC_ASGI1R_EL1. Verify the interrupt group, target and acknowledgment
      with a [synthetic sender and receiver](../emulator/src/board/interrupts/shared.rs).
- [x] Check the [stock RPMsg queues](../emulator-parts-cyw43455/README.md#stock-rpmsg-traffic)
      after the socket channel opens. Verify peer consumption and a returning announcement.
- [x] Set the [XP5 architectural timer](../emulator-parts-cyw43455/README.md#xp5-timer-frequency)
      from four device trees. Check counts on all four cores in the [board test](../emulator-xp5-board/src/boot.rs).
- [x] Repeat [Wi-Fi wake with writable storage](../emulator-parts-cyw43455/README.md#wi-fi-wake-with-writable-storage)
      using both a blank SD card and a verified remote capture. Check the camera-side
      service callback and identify the [driver probe request](../emulator-parts-cyw43455/README.md#driver-probe-request)
      in the camera and Linux binaries.
- [x] Profile [camera-side service initialization](../emulator-parts-cyw43455/README.md#camera-side-service-initialization).
      Model [interrupt ownership](../emulator-parts-cyw43455/README.md#interrupt-ownership)
      across camera and Linux cores and test per-target SGI grants across restore.
- [x] Trace the [first application messages and driver probe](../emulator-parts-cyw43455/README.md#stock-dhd-attachment).
      Verify five replies on the isgc channel, request 100 on the socket channel,
      module loading and both SDIO probe entries.
- [x] Verify a [zero result for driver probe 100](../emulator-parts-cyw43455/README.md#driver-registration-and-access-point-request)
      and a subsequent access point request 110 in the phone run.
- [x] Expose [BCM4345 revision 6 discovery](../emulator-parts-cyw43455/README.md#backplane-discovery)
      to the virtual X-E5. Read the five modeled components through [synthetic host commands](../emulator-xp5-board/src/board/wifi.rs).
- [x] Exercise [AI reset and clock controls](../emulator-parts-cyw43455/README.md#ai-wrapper-controls)
      and [CR4 bank sizing](../emulator-parts-cyw43455/README.md#cr4-memory-sizing)
      through the simulated SDIO host commands with checkpoint restore.
- [x] Observe [stock DHD read the chip ID](../emulator-parts-cyw43455/README.md#first-dhd-data-transfer)
      through CMD53. Check counted single-block DMA and 512-byte CIS reads
      through the [XP5 host](../emulator-xp5-board/src/board/wifi.rs).
- [x] Reach [ChipStatus and the capabilities read](../emulator-parts-cyw43455/README.md#chipcommon-status-and-capabilities)
      in stock X-E5 Linux after all three CIS reads.
- [x] Expose integrated PMU identification and exercise SDIOD backplane
      reset routing through [CMD53 and CCCR RES](../emulator-parts-cyw43455/tests/sdio.rs).
- [ ] Model the remaining power management behavior of the advertised PMU.
- [x] Observe the [X-E5 Wi-Fi image download and NVRAM verification](../emulator-parts-cyw43455/README.md#x-e5-firmware-download).
- [x] Test the [virtual FullMAC startup](../emulator-parts-cyw43455/tests/sdio.rs),
      ready mailbox, clock interrupt filter and control FIFO without association.
- [x] Verify the stock X-E5 driver initializes both SDIO functions and
      [reads the emulator version in board replay](../emulator-parts-cyw43455/README.md#x-e5-fullmac-control-exchange).
- [x] Verify [country and CLM handling, subscriptions and wlan0 registration](../emulator-parts-cyw43455/README.md#driver-registration-and-access-point-request)
      in stock Linux. Account for Ethernet drops before association.
- [x] Exercise [timed empty scans](../emulator-parts-cyw43455/tests/sdio/scan.rs),
      software radio disable, completion interrupts and checkpoint restore through SDIO.
- [x] Exercise [open AP controls, link interrupts and beacon timing](../emulator-parts-cyw43455/README.md#virtual-access-point)
      with both synthetic driver profiles. Restore mid-start and mid-read.
- [x] Authenticate and associate one open peer and pass [legacy Wi-Fi data](../emulator-parts-cyw43455-wire/src/data.rs)
      through SDIO in both directions. Verify receive filters, retry suppression
      and checkpoint restore across a partial host read.
- [x] Trace the [camera-side input to AP request 110](../emulator-parts-cyw43455/README.md#where-the-x-e5-gets-the-ap-key)
      to the empty settings field at Bluetooth startup and before credential reads.
- [x] Trace the setup profile from cold boot to controller startup. UI version 7
      skips migration and neither observed candidate call site runs.
- [x] Boot [without a user profile](../emulator-parts-bluetooth/README.md#starting-without-a-user-profile)
      and observe stock migration generate the Wi-Fi key.
- [x] Test peer association and teardown indications through SDIO and
      [RSN suite compatibility](../emulator-parts-cyw43455-wire/src/rsn.rs).
- [x] Exercise [WPA2 AP configuration](../emulator-parts-cyw43455/examples/ap_probe.rs),
      protected advertisements, RSN association and the EAPOL-only port
      through [SDIO](../emulator-parts-cyw43455/tests/sdio/access_point.rs).
- [ ] Exercise stock key reset and persistence through a power cycle.
      Compare the stock driver exchange with [offline probes](../emulator-parts-cyw43455/README.md#replaying-control-traffic)
      and check how the stock host handles peer teardown notifications.
- [x] Verify the four-way handshake, key installation and encrypted
      unicast and group traffic with a [synthetic SDIO peer](../emulator-parts-cyw43455/tests/sdio/access_point.rs).
- [x] Exercise stock X-E5 1.12 setup, Bluetooth pairing, capture and
      protected Wi-Fi handoff in one strict run without checkpoints.
      Browse and [verify an original byte for byte over PTP](../emulator-parts-bluetooth/README.md#downloading-a-captured-original).
- [ ] Assert the stock camera's completion state after transfer. Test a dropped
      link, cancellation, retry and an already-saved offer.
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
- [x] Exercise [buffered and streaming preview release](../fuji-ptp/LIVE_VIEW.md)
      with [a pending still and handle reuse](../fuji-ptp/tests/tether/preview.rs).
      Preserve outstanding releases on cancellation or busy replies. Revoke stale ownership on identity changes.
- [x] Test [tethered sequences](../fuji-ptp/tests/tether/delivery.rs)
      with late files, cancellation after autofocus, refused release,
      streamed RAW+JPEG delivery, bounded USB and Wi-Fi length mismatch
      recovery and local publication failures.
- [x] Test [partial release recovery](../fuji-ptp/tests/tether.rs). Allow pending
      file recovery after a priority refusal. Once camera priority returns,
      retry only outstanding button and preview cleanup.
- [x] Exercise [PCSS discovery followed by standard PTP/IP](tests/handoff/sdk_tether.rs)
      with a scripted peer. Check priority acquisition, release and refusal
      of malformed property replies before writing.
- [x] Test [destination-paced capture](../fuji-ptp/tests/tether/paced.rs)
      with 32 RAW+JPEG pairs, bounded waits before autofocus, cancellation,
      failed publication and uncertain deletion.
- [ ] **Tethering.** Verify the actual initialization on port 15740 after
      SDK-style discovery, priority transfer in both directions, RAW+JPEG
      delivery and sustained capture with a slow destination on hardware.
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
