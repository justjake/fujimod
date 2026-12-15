# Virtual Bluetooth LE controller

A virtual phone can exchange data with a peripheral through an emulated PL011.
The [SDK integration test](../fuji-bluetooth/tests/virtual_controller.rs) runs
basic registration and location sync with a scripted camera host.

```text
Phone SDK → GATT client → ATT on L2CAP channel 4
                            ↕ complete L2CAP frames
                    Virtual LE controller
                            ↕ H4 commands, events and ACL packets
                    PL011 data register and interrupt → camera host
```

## Controller identification

The [Fujifilm X-E5 regulatory notice](https://fujifilm-dsc.com/en/manual/x-e5/technical_notes/notes/camera_notes.html)
lists FCC ID `COF-WMBACBM25`. The [USI WM-BAC-BM-25 module specification](https://fccid.io/m/39ab6e4afcc54adf570419bc8d70622ef3706ff1b6e95d7b32d534fffd983dc5.pdf#page=7)
identifies a Cypress CYW43455 combo chip. The host interfaces are independent.
Wi-Fi uses SDIO and Bluetooth uses a four-wire UART with RTS and CTS.
Infineon's [supported device table](https://www.infineon.com/assets/row/public/documents/30/44/infineon-airoc-bt-test-debug-tool-user-guide-usermanual-en.pdf#page=4)
maps CYW43455 to 4345C0. The [CYW43455 data sheet, §7.4](https://www.infineon.com/assets/row/public/documents/30/49/infineon-cyw43455-datasheet-en.pdf#page=36)
describes H4, the default 115,200 baud and the vendor baud change.
The data sheet describes the controller UART. The PL011 is the camera processor's end.

The same patch identifies the 4345C0 UART, 37.4 MHz reference and USI module
in four updates. The following command checks a local update against the
[release hashes](../../catalog/firmware-versions.generated.json), decodes its
application and verifies the module markers and full patch digest.

```sh
cargo run -p fujimod-emulator-camera --example bluetooth_update -- --identify UPDATE.DAT
```

| Firmware    | Patch address in decoded image |
| ----------- | ------------------------------ |
| X-E5 1.12   | `0x1d97104`                    |
| X-T5 4.31   | `0x1b9f104`                    |
| X-T50 1.32  | `0x1ce2104`                    |
| X100VI 1.31 | `0x1c4e104`                    |

Only the X-E5 run below exercises the camera's Bluetooth startup code.
The model implements a subset of the chip's HCI interface. Its version and
feature replies describe the simulated peripheral.

## Board setup

The [XP5 UART1 record](../../catalog/soc/xp5/blocks/uart1.json) locates the
X-E5 1.12 Bluetooth link at `0xff921000`, 115200 baud, 8N1.
The interrupt table at `0x193f010` maps logical inputs `0x46..0x49` to
297–300. At the pairing prompt, the GIC enables 298–300 at priority
`0xd0` and leaves 297 disabled. The model uses line 298 for the combined
PL011 interrupt serviced by `0x149ab0c`. The individual hardware sources
remain unresolved.
Resolve the windows with `boot::device_windows` and select that PL011 window.
Before board assembly call `board::uart::attach_bluetooth` with a
`BluetoothConfig` containing a controller model and a six-byte public address in HCI byte order.
UART0 keeps its RL78 programming peer. An unconfigured UART1 stays silent.
For an isolated port use `Pl011::with_bluetooth`.

Between bounded execution steps, use the UART's session node with the board's
typed device methods.

| Action                                      | Board method     | PL011 operation                                                              |
| ------------------------------------------- | ---------------- | ---------------------------------------------------------------------------- |
| Inspect unfiltered legacy advertising data  | `inspect_device` | `bluetooth_advertisement()`                                                  |
| Read the next transmission tick             | `inspect_device` | `bluetooth_advertising_tick(rate)`                                           |
| Take a due ADV_IND and its request deadline | `device_input`   | `bluetooth_transmit(cx, rate)`                                               |
| Send an addressed legacy SCAN_REQ           | `device_input`   | `bluetooth_scan_request_at(cx, rate, channel, &pdu)`                         |
| Send a legacy CONNECT_IND                   | `device_input`   | `bluetooth_connect_ind_at(cx, rate, channel, &pdu)`                          |
| Take a due LE 1M advertising packet         | `device_input`   | `bluetooth_transmit_packet(cx, rate)`                                        |
| Exchange framed SCAN_REQ and SCAN_RSP       | `device_input`   | `bluetooth_scan_request_packet_at(cx, rate, channel, &bytes)`                |
| Send a framed CONNECT_IND                   | `device_input`   | `bluetooth_connect_packet_at(cx, rate, channel, &bytes)`                     |
| Receive a data packet for supervision       | `device_input`   | `bluetooth_data_packet_at(cx, rate, channel, &bytes)`                        |
| Read the link expiry tick                   | `inspect_device` | `bluetooth_link_deadline(rate)`                                              |
| Check a silent link at the expiry tick      | `device_input`   | `bluetooth_poll_link(cx, rate)`                                              |
| Initiate on a fresh transmission            | `device_input`   | `bluetooth_connect_at(cx, rate, channel, initiator, target_type, target)`    |
| Receive a legacy advertising PDU            | `device_input`   | `bluetooth_scan_pdu(cx, ticks_per_second, channel, pdu, rssi)`               |
| Present a peer to a scanning controller     | `device_input`   | `bluetooth_input(cx, Central::Report { advertisement, rssi })`               |
| Request a session key from the camera host  | `device_input`   | `bluetooth_input(cx, Central::StartEncryption { random, diversifier, key })` |
| Connect the phone                           | `device_input`   | `bluetooth_input(cx, Central::Connect { address })`                          |
| Send a frame to the peripheral              | `device_input`   | `bluetooth_input(cx, Central::Acl(frame))`                                   |
| Receive a frame on the phone                | `edit_device`    | `take_bluetooth_acl()`                                                       |
| End the link                                | `device_input`   | `bluetooth_input(cx, Central::Disconnect)`                                   |

For raw scan PDUs the UART stores the board tick at scan enable and uses
the current board time for each packet. Pass the session clock rate and
the primary channel (37–39). The [board test](../emulator-xp5-board/src/board/uart.rs)
checks the gap between windows and restores mid-exchange on channel 38.

Frames include a little-endian payload length and channel ID. The controller
fragments and reassembles frames up to 521 bytes, with a maximum HCI ACL data
length of 251 bytes. It queues 16 complete outbound frames. Drain them between
steps. A typed device checkpoint preserves partial packets, link state and
queued frames. Snapshot the phone separately when resuming an active exchange.

## Supported commands

| HCI opcode                             | Operation                                                         |
| -------------------------------------- | ----------------------------------------------------------------- |
| `0x0c03`, `0x0c01`, `0x2001`           | Reset, Set Event Mask, LE Set Event Mask                          |
| `0x0c13`–`0x0c14`                      | Write and read local name                                         |
| `0x0c15`–`0x0c18`                      | Read and write connection accept and page timeouts                |
| `0x0c19`–`0x0c1a`                      | Read and write scan enable (disabled only)                        |
| `0x0c1f`, `0x0c20`                     | Read and write authentication enable (disabled only)              |
| `0x0c55`, `0x0c56`                     | Read and write simple pairing host support                        |
| `0x0c23`–`0x0c26`                      | Read and write device class and voice setting                     |
| `0x0c44`–`0x0c45`, `0x0c51`–`0x0c52`   | Read and write inquiry mode and extended inquiry response         |
| `0x2005`, `0x2017`, `0x2018`           | LE Set Random Address, LE Encrypt, LE Rand                        |
| `0x0c6c`, `0x0c6d`, `0x1004`           | Read and Write LE Host Support, Read Local Extended Features      |
| `0x1001`, `0x1002`, `0x1003`, `0x1005` | Local version, supported commands, features and buffer size       |
| `0x2003`, `0x201c`                     | LE local features and supported states                            |
| `0x1009`, `0x2002`                     | Read BD_ADDR, LE Read Buffer Size v1                              |
| `0x2006`, `0x2008`, `0x2009`, `0x200a` | Legacy LE advertising parameters, data, scan response and enable  |
| `0x200b`, `0x200c`                     | LE scan parameters and enable                                     |
| `0x201a`, `0x201b`                     | LE Long Term Key Request positive and negative replies            |
| `0x1405`                               | Read RSSI, returning 127 for an unavailable LE signal measurement |
| `0x0406`                               | Disconnect                                                        |

Both models provide one LE peripheral link and a dedicated 251-byte LE
buffer. The Broadcom model also reports the [BCM43455 initialization pool
sizes](https://github.com/raspberrypi/linux/issues/2633) for Read Buffer Size.
The dedicated LE capacity is a simulation choice. X-E5 1.12 starts outbound
ACL frames with packet boundary flag 2. The Broadcom model accepts this flag
only at the start of a frame.

A peripheral can advertise while scanning, then continue scanning while
connected. External reports supply the peer address, data, scan response and
signal level. The controller applies event masks and bounded duplicate
filtering. It supports public and host-supplied random local addresses and one
central with a public or random address. Reports arrive immediately. RF propagation, scheduling
conflicts, baud timing, Classic links and audio remain unmodeled.

For a timed advertising exchange, read `Controller::peek_next_advertisement_time()`
to schedule the next transmission without consuming it. At that time, call
`Controller::next_advertisement()` once. It returns a legacy ADV_IND header and payload,
its channel and start time, and the nominal request start time. Pass that
PDU to a scanner, aligning the two controllers’ time origins. Deliver the
scanner’s request to `scan_request_at` or initiate a connection with
`connect_ind_at` before advancing the advertiser. Each transmission allows one
request on its channel, including requests rejected by the filter policy.

The [phone](../emulator-camera/examples/bluetooth/advertising.rs) and
[PL011](../emulator-ip-arm/src/pl011.rs) exchange [dewhitened LE 1M packets](src/packet.rs)
for ADV_IND, SCAN_REQ, SCAN_RSP and CONNECT_IND. Each includes the preamble,
access address, PDU and CRC. The [controller](src/connection.rs) checks the
initiator and advertiser address types, access address, channel map,
transmit window, interval, latency, timeout and hop increment. HCI LE
Connection Complete reports the peer and negotiated timing. The shorter
`connect_at` interface uses a public central and fixed parameters.

The phone sends an empty data PDU every 30 ms, including while ATT is idle.
The first scheduled packet falls in the 27.852–30.352 ms transmit window
measured from the start of CONNECT_IND. Each packet uses the negotiated
access address and CRCInit and the data channel selected by algorithm 1.
The phone skips missed slots. Only a received packet with a valid CRC
refreshes [link supervision](src/supervision.rs). An access address match
on the expected channel can establish the first anchor even with a bad CRC.

At the controller boundary, `connect_packet_at`, `data_packet_at` and
`link_deadline_us` use microseconds since advertising enable. PL011 preserves
that clock origin and link state across checkpoints. The [example](../emulator-camera/examples/bluetooth.rs)
bounds each run by the next phone event and the link deadline in board ticks.
Polling at the deadline reports failure to establish after six missed windows
or a connection timeout after the negotiated period of silence. The phone
requests a two-second timeout. Disconnect and reset clear the deadline.

The receiver widens each side of its listening window by 16 µs plus the
combined maximum drift of both clocks, rounded up to whole microseconds. It uses the
sleep clock accuracy class from CONNECT_IND. During setup it measures
from the start of CONNECT_IND to the nominal end of each transmit window.
After setup it measures from the last received anchor to the next expected
anchor. A missed event increases that allowance. A matching packet resets
the timing reference even when the CRC fails. Widening that reaches half
the interval minus 150 µs ends the link. See [Bluetooth Core 6.2, Vol 6, Part B](https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-62/out/en/low-energy-controller/link-layer-specification.html),
sections 4.2.4 and 4.5.7.

The receiver defaults to an exact clock. Immediately after CONNECT_IND,
`Pl011::bluetooth_set_link_clock_ppm(drift, accuracy)` selects a signed
receiver drift within its declared accuracy, up to 500 ppm. A positive
value runs fast. [Clock tests](src/tests/oscillator.rs) check both window
edges, accumulated drift, resynchronization and saved timing state.
The phone sends on its nominal schedule.

For an unencrypted packet exchange, use
`Pl011::bluetooth_exchange_data_at(cx, rate, channel, bytes)` from the first
connection event. Supply one dewhitened LE 1M central packet per event.
A reply carries the absolute board tick of its first bit on the same channel,
150 µs after the incoming packet ends. The [controller](src/packet/exchange.rs)
handles SN, NESN, retries and 27-byte LL fragments. Complete L2CAP frames
reach the host through H4. The [UART test](../emulator-ip-arm/src/pl011.rs)
checks an ATT MTU exchange, receive interrupt, refusal with a full FIFO and
retry after restore. This path owns ACL delivery until disconnect. It does
not support encrypted data, LL control procedures or additional packet pairs
in the same event. The encrypted phone workflow still uses the separate
HCI ACL transport and `bluetooth_data_packet_at` for supervision.

The [advertiser](src/advertising.rs) starts at zero, uses the minimum HCI
interval plus 0–10 ms of deterministic pseudo-random delay per event, and
visits enabled primary channels in ascending order with 2 ms per channel
index. These are simulation choices within [Bluetooth Core 5.4, Vol 6, Part B](https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-54/out/en/low-energy-controller/link-layer-specification.html),
sections 4.4.2.2.1 and 4.4.2.3. Requests begin 150 ± 2 µs after the end of
the LE 1M advertising packet (sections 4.1.1 and 4.2.1). Checkpoints preserve
the current transmission and whether it can still accept a request.
The UART’s untimed inspection and connection paths remain available.

For timed reception, call `Controller::scan_pdu_at(elapsed_us, channel, pdu, rssi)`
with nondecreasing packet start times since scanning was enabled.
`scan_channel_at(elapsed_us)` previews the listening channel without advancing
time. The HCI interval and window use 625 µs units. The first window opens
at zero on channel 37. The model cycles through 38, 39 and back to 37, one
channel per interval, following [Bluetooth Core 5.4, Vol 6, Part B](https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-54/out/en/low-energy-controller/link-layer-specification.html),
section 4.4.3. The end of each window is exclusive. Off-channel packets
cannot elicit requests or reports. An outstanding request expires when its
window closes. Checkpoints preserve elapsed time and backoff. Disable and
enable scanning to restart at zero. The untimed `scan_pdu` path accepts
packets the caller has already selected for reception.

For an active scan, pass the [UART](../emulator-ip-arm/src/pl011.rs) an
ADV_IND or ADV_SCAN_IND in a scan window. Send the returned SCAN_REQ, if
any, to the advertiser. If the advertiser replies, pass SCAN_RSP as the
next PDU. A different PDU closes that response window. ADV_NONCONN_IND
produces no request. The [scanner](src/scan.rs) tracks up to 64 peer
addresses separately for advertisements and responses. HCI event masks
suppress reports without suppressing scan requests. The [board test](../emulator-xp5-board/src/board/uart.rs)
restores the outstanding request before receiving the response. Backoff
uses the example in [Bluetooth Core 5.4, Vol 6, Part B](https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-54/out/en/low-energy-controller/link-layer-specification.html),
section 4.4.3.2, with a deterministic pseudo-random sequence for replay.

The [Filter Accept List](src/accept_list.rs) is shared by scanning and
advertising. The virtual controller has 16 entries. Scan policy 1 checks
address type and address before duplicate filtering. The low bit of advertising
policy filters scan requests and the high bit filters connection requests.
Policy 3 requires both. The [phone](../emulator-camera/examples/bluetooth/advertising.rs)
uses its public address in SCAN_REQ and checks the advertiser address
and type in SCAN_RSP. Filtered scan data is absent from the passive report.
The PDU-only APIs take a header and payload in a caller-supplied
advertising window. Applications can
read capacity, clear, add and remove entries via HCI commands `0x200f`
through `0x2012`. An active procedure using the list locks it against
changes. Controller-side address resolution and anonymous reports are unmodeled. See
[Bluetooth Core 5.4, Vol 4, Part E](https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-54/out/en/host-controller-interface/host-controller-interface-functional-specification.html),
sections 7.8.5, 7.8.10 and 7.8.14 through 7.8.17.

The phone and camera host derive their own session keys. The controller
compares them and reports the result over HCI. Encrypted link state models
the host-visible events only. The virtual transport carries plaintext.
Checkpoints can contain pending keys and must stay local.

LE Encrypt performs one AES block operation in HCI byte order. LE Rand uses
an address-derived key and a checkpointed counter for repeatable simulation.
It supplies no secret entropy. Reset preserves the counter and local name. The UART refuses unsupported transfers and
reports the pending HCI opcode in diagnostics.

## X-E5 1.12 startup

The [update identity and camera-app section](../../catalog/firmware/xe5/1.12/firmware.json)
pin the data used below. To check the static command stream against a local copy
of the Fujifilm update, run

```sh
cargo run -p fujimod-emulator-camera --example bluetooth_update -- FWUP0036.DAT
```

The [offline check](../emulator-camera/examples/bluetooth_update.rs) verifies
the update and decoded section SHA-256 values, sends the commands through the
PL011 and checks each H4 Command Complete. It runs without a CPU. The
initializer at `0x1535af4` uses the following buffers in the decoded camera app.

| Send site                | Source                   | Transfer                                                    |
| ------------------------ | ------------------------ | ----------------------------------------------------------- |
| `0x1535c70`              | `0x1af3090`              | Four-byte H4 Reset                                          |
| `0x1535cd4`              | `0x1af30a8`              | Ten-byte H4 Update Baud Rate, 1,500,000 baud                |
| `0x1535d70`              | `0x1af3078`              | Four-byte H4 Download Minidriver                            |
| `0x1535e04`              | `0x1d97104`              | 286 length-delimited commands, each prefixed with H4 type 1 |
| `0x1535e68`, `0x1535ecc` | `0x1af3090`, `0x1af30a8` | Reset and Update Baud Rate again                            |

At `0x1535cc0` the length is ten. The next two instructions load page
`0x1af3000` and add `0xa8`. The nearby sleep configuration at `0x1af3098`
has opcode `0xfc27` and is outside that transfer. The host sets its UART rate
at `0x1535d2c`, `0x1535e24` and `0x1535f24`. The receiver at `0x15359d8`
looks for event `0x0e` and checks the last parameter for zero.

The command block spans `0xdcdd` bytes with SHA-256
`943e39ed5e4b5e8230f611d9856ca75e8e8fe6503365c9357fd70ecd69c7f3a3`.
It contains 285 RAM writes totaling 54,539 payload bytes and a launch with
address `0xffffffff`. The [Linux Broadcom driver](https://github.com/torvalds/linux/blob/v6.18/drivers/bluetooth/hci_bcm.c#L167-L207)
describes the baud command. Its [download implementation](https://github.com/torvalds/linux/blob/v6.18/drivers/bluetooth/btbcm.c#L200-L266)
uses the same minidriver command and record format.

`BluetoothModel::Broadcom` accepts `0xfc18` at 115,200 and 1,500,000 baud,
`0xfc2e` to begin a download, `0xfc4c` to record RAM writes and `0xfc4e`
with the launch sentinel. It retains up to 4,096 writes and 512 KiB in order
and records the launch without executing controller code. The modeled baud
returns to 115,200 on launch. HCI Reset preserves controller RAM and baud.
`BluetoothModel::Standard` refuses all vendor commands.

### Camera execution

The [boot example](../emulator-camera/examples/bluetooth.rs) starts the loader
with setup completed and English selected. It attaches the controller before
the first instruction and reports guest time, frames, UART traffic and the first
unmodeled transfer. By default it stops on advertising, a board failure or the first
budget reached. A budget stop alone gives no evidence of advertising.

```sh
cargo run --release -p fujimod-emulator-camera --example bluetooth -- \
  FWUP0036.DAT 12000000000 --until-ms 7600 --screen pairing.png \
  --press bluetooth_button 3300 1650 --press menu_ok_button 5450 150
```

Each `--press CONTROL AT_MS HOLD_MS` schedules a physical control in guest
milliseconds from startup. The sequence holds the Bluetooth button to open
the menu and selects PAIRING. `--screen` writes the last frame to a new file.
On Apple silicon, a signed executable with the Hypervisor entitlement accepts
`--hypervisor`. A build with `--features fujimod-emulator-boot/dynarmic-a64`
accepts `--dynarmic`. Interactive runs can exceed the budget by one block.
Cold boot timing varies. A run that never displays the menu can miss the
scheduled presses.

Use `--expect startup` to require the first Reset, 285 RAM writes totaling
54,539 bytes, a launch, a return to 1,500,000 baud and a drained receive
queue. Use `--expect advertising` to require a controller advertisement.
Use `--expect gatt` to require the SDK to recognize a Fujifilm advertisement,
connect as a simulated phone, exchange ATT MTUs and enumerate characteristics
through the camera UART. Success requires the Fujifilm identity characteristic.
The [phone](../emulator-camera/examples/bluetooth/phone.rs) allows two guest
seconds per request, subject to the overall time and instruction limits. It
declines LE connection parameter updates on channel 5 to keep the simulated
connection interval fixed. All checks fail on a missed milestone
or an unmodeled transfer. Test the phone with scripted replies using
`cargo test -p fujimod-emulator-camera --example bluetooth`.

With the combined interrupt on 297, the seven-byte Reset reply remained
unread. With line 298, X-E5 1.12 reached SEARCHING through the menu, sent
the controller download, switched baud again and issued LE Rand (`0x2018`).
After startup the camera enabled scanning and connectable advertising.
The SDK classified the advertisement as `SecurePairing`, exchanged ATT MTUs
and found the Fujifilm identity characteristic in the camera's own database.

### Repeating a pairing run

Save a startup checkpoint on a successful boot. Each restore starts its own
instruction and guest-time budget. Press times are relative to the restored
instant. Previously scheduled inputs remain queued. Use a fresh output path
and the same firmware, controller and backend for both commands.

```sh
bluetooth FWUP0036.DAT 12000000000 --hypervisor --until-ms 7800 \
  --press bluetooth_button 3300 1650 --press menu_ok_button 5450 150 \
  --expect startup --save-startup startup.bin
bluetooth FWUP0036.DAT 1300000000 --hypervisor --until-ms 5000 \
  --restore-startup startup.bin --expect pairing --press menu_ok_button 1850 150
```

The [simulated phone](../emulator-camera/examples/bluetooth/advertising.rs)
listens on one primary channel at a time, rotating through 37–39 every
10 ms of board time. It sends SCAN_REQ after an ADV_IND, checks the scan
response if present and passes the observed bytes to the SDK. It can
initiate only on a later ADV_IND with the same address, type and data.
A missed deadline requires a new transmission. The phone waits one
30 ms connection interval before starting ATT. Its
[run window](../emulator-camera/examples/bluetooth.rs) ends by the next
scheduled phone event, link deadline or overall time limit, whichever comes first.
This keeps an idle camera from skipping the central's receive window. The timing
test covers a nonzero checkpoint origin and rounding at 32,768 Hz.

The commands assume a signed example binary on the search path. The press in the restore command
confirms the pairing prompt on the restored X-E5. Omit that press and
use `--expect gatt` to stop after discovery. The [simulated
initiator](../emulator-camera/examples/bluetooth/smp.rs) uses legacy Just
Works with deterministic inputs. This is unauthenticated pairing. It checks
the confirm value, waits for matching keys and receives the negotiated
responder keys. It does not persist a bond. Use `--expect registration`
for the additional Fujifilm secure status, client name and subscription
exchange. A disconnect during that exchange fails the check.

The restored X-E5 1.12 distributed four key PDUs with legacy pairing but
disconnected after the status exchange at `0x4011`, before the client name.

Use [LE Secure Connections](../emulator-camera/examples/bluetooth/sc.rs) for
the full registration exchange. The simulated phone prints and confirms its
six-digit Numeric Comparison value. Check it against the camera display.
The camera still requires a physical OK input. The phone validates the peer
commitment and DHKey check and exchanges negotiated identity information.
It refuses a downgrade to legacy pairing. The [cryptographic tests](../emulator-camera/examples/bluetooth/sc_crypto.rs)
cover the Bluetooth functions used with P-256 key agreement.

```sh
bluetooth FWUP0036.DAT 30000000000 --hypervisor --until-ms 17000 \
  --restore-startup startup.bin --numeric-comparison \
  --press menu_ok_button 2400 150 --expect reconnect --screen reconnect.png
```

Select one check per restore. These are observations on emulated X-E5 1.12
firmware. Input timing can vary between runs. Inspect the last frame and
the reported stop reason when a run exhausts its budget.

- `--expect registration` requires the SDK to acknowledge status, write
  the client name and subscribe to supported characteristics.
- `--expect prompts` adds notifications for both clock and location.
  After writes to descriptors `0x500a` and `0x500d`, the camera sent two-byte
  prompts on `0x5009` and `0x500c`. It left the confirmation screen and
  displayed the phone and Bluetooth icons in shooting mode. The phone sent
  no time, location or location setting. The check requires both prompts.
  Inspect the frame separately for the display state.
- `--expect reconnect` completes the prompts check, then disconnects and
  requires a reconnect advertisement with the complete original tag. The
  typed address must match or resolve with the negotiated identity key.
  The phone rediscovers the camera, requests encryption using the retained
  long-term key and repeats SDK registration. It cannot pair again.
  X-E5 rotated its address, resolved to the same identity and accepted
  registration on the second link. Keys live only for this run. The
  controller checks key agreement and models link security transitions.
  The simulated link carries plaintext.
- `--expect location` independently enables location sync if needed,
  sends a synthetic fix and reads back the setting after five guest seconds.
  The camera acknowledged `0x8003` and returned one at the start of `0x450d`,
  but the confirmation screen remained.
- `--expect sync` waits for both prompts before sending a fixed UTC clock
  update and running the location check. Both writes succeeded and the
  camera returned to shooting.
- `--expect shutter` waits five guest seconds after both prompts, holds
  focus for 500 ms, pulses the shutter for 150 ms, releases and observes
  the link for two more seconds. X-E5 acknowledged all six writes to
  `0x6007`. Add `--require-jpeg` to check the saved file.
- `--expect geotag` combines sync, one shutter pulse and a check of the
  [GPS coordinates in the saved JPEG](#checking-a-geotagged-capture).
- `--expect wifi` waits for both prompts, then requests an image import
  network without sending time or position. Success requires a positive
  readiness indication and credentials for a protected network. The
  Hypervisor run reached WAITING FOR CONNECTED and stopped at an SMC.
  Use the [setup start](#tracing-wi-fi-startup) for guest monitor execution.

### Checking a geotagged capture

The default X-E5 startup has empty SD card slots. Supply `--sd-card` when
saving startup so the camera initializes a formatted, writable SD card.
Both JPEG checks require a writable slot after restoring, before pairing.
They take a directory snapshot immediately before the Bluetooth pulse.
Do not schedule a physical shutter press in the startup checkpoint. The
capture command rejects a simultaneous `--press shutter_button` input.

```sh
bluetooth FWUP0036.DAT 12000000000 --sd-card --until-ms 8100 \
  --press bluetooth_button 3300 1650 --press menu_ok_button 5450 150 \
  --expect startup --save-startup media.bin
bluetooth FWUP0036.DAT 10000000000 --sd-card --until-ms 21000 \
  --restore-startup media.bin --numeric-comparison \
  --press menu_ok_button 2400 150 --expect geotag --screen geotag.png
```

Use `--expect shutter --require-jpeg` in the second command to test capture
without sharing time or position. Both checks require exactly one new
`.JPG` path under DCIM with JPEG start and end markers. They do not decode pixels.
Each run on X-E5 1.12 produced one 1,873,816-byte JPEG. The geotag run
required the full `01 00` reply at `0x450d` before sending the shutter
pulse through the SDK's [Bluetooth buttons](../fuji-bluetooth/src/remote.rs).
After capture, the [EXIF reader](../photo-metadata/src/gps.rs) verified both signed
coordinates against the [synthetic fix](../emulator-camera/examples/bluetooth/phone.rs)
within 0.00001 degrees. The host never rewrites the file.

With the [XP5 counter at 9.66 MHz](../emulator-parts-cyw43455/README.md#xp5-timer-frequency)
and the phone events scheduled, the geotag check on X-E5 1.12 finished
at 11,320 guest ms from restore. A separate Unicorn run with
`--setup-start` used the startup checkpoint described below and
`--expect reconnect` with Numeric Comparison. Registration on the bonded
link completed at 10,182 guest ms from restore.

After switching the phone to CONNECT_IND, two X-E5 setup restores with
writable storage verified registration on the bonded link at 10,563 guest
ms and a geotagged 1,873,816-byte JPEG at 11,292 guest ms.

### Tracing Wi-Fi startup

The loader starts at EL1 without an installed monitor. Use Unicorn and
`--setup-start` on both commands to run the preceding firmware stages.
Recreate native Unicorn AArch64 checkpoints saved before the separate
monitor stack field was added. Also recreate X-E5 setup checkpoints
made with a single GIC security state, without
[per-target interrupt grants](../emulator-parts-cyw43455/README.md#interrupt-ownership)
or before the [CIS ROM padding](../emulator-parts-cyw43455/README.md#first-dhd-data-transfer) change.
The portable EL0/EL1 handover format is
unchanged. The [monitor test](../emulator-cpu-unicorn/src/durable/aarch64/tests.rs)
checks that the stack banks survive restore independently. The AArch64
encoding `0xf208` selects SP_EL2. Unicorn exposes SP_EL3 through its
dedicated register API. Encoding `0xe218` selects SPSR_IRQ.

```sh
bluetooth FWUP0036.DAT 12000000000 --setup-start --until-ms 8100 \
  --press bluetooth_button 3300 1650 --press menu_ok_button 5450 150 \
  --expect startup --save-startup setup.bin
bluetooth FWUP0036.DAT 10000000000 --setup-start --until-ms 21000 \
  --restore-startup setup.bin --numeric-comparison \
  --press menu_ok_button 2400 150 --expect wifi --screen wifi.png
```

To test import with writable storage, add `--sd-card` to both commands
and save a fresh checkpoint. The setup handoff preserves an explicit
[blank SD card](../emulator-boot/src/xp5/loader_card.rs), including its
host interrupt. Omitting the option leaves the slots empty.

### Starting without a user profile

The default X-E5 preset supplies `setup=done` and `language=en`.
`--as-installed` selects the [preset without settings](../../configurations/emulator/xe5-112/overlays/xe5-112-as-installed.json).
The camera builds its own records from the installed update and displays
the initial setup screens. This also exercises [Wi-Fi key generation](../emulator-parts-cyw43455/README.md#where-the-x-e5-gets-the-ap-key).

Save a board before the first controller command and try physical inputs
from that point. For example, the following commands stop at language
selection, run through setup and enter pairing from the shooting screen.

```sh
bluetooth FWUP0036.DAT 12000000000 --setup-start --as-installed --sd-card \
  --until-ms 3050 --save-board-at-ms 3000 initial.bin
bluetooth FWUP0036.DAT 4000000000 --setup-start --as-installed --sd-card \
  --restore-setup initial.bin --until-ms 8150 --save-board-at-ms 7900 rec.bin \
  --press disp_back_button 245 150 --press disp_back_button 1095 150 \
  --press disp_back_button 1895 150 --press menu_ok_button 2900 150 \
  --press disp_back_button 5400 150
bluetooth FWUP0036.DAT 4000000000 --setup-start --as-installed --sd-card \
  --restore-setup rec.bin --until-ms 5900 --press bluetooth_button 450 1650 \
  --press menu_ok_button 2600 150 --expect startup --save-startup pairing.bin
```

The X-E5 saved the first board at 3,005 guest ms after 5,198,000,000
instructions. The second checkpoint was 7,900 guest ms later. Restoring
it and reaching controller startup took 365,000,000 instructions and
3,078 guest ms. Recheck button timing if the startup configuration changes.

`--restore-setup` requires a disconnected controller with no HCI traffic.
Press times are relative to restore. The checkpoint includes previously
scheduled inputs. Use the same start, storage and backend options throughout.
Keep all snapshots local because they can contain network and pairing keys.

### Receiving Wi-Fi credentials after initial setup

From the pairing checkpoint above, request an image import. Omit
`--require-jpeg` to skip the shutter operation.

```sh
bluetooth FWUP0036.DAT 9500000000 --setup-start --as-installed --sd-card \
  --restore-startup pairing.bin --until-ms 25000 --expect wifi --require-jpeg \
  --numeric-comparison --press menu_ok_button 2400 150
```

On X-E5 1.12, the SDK verified a new 1,873,816-byte JPEG at 11,153 guest ms
and received positive Wi-Fi status, a nonempty SSID and a nonempty passphrase
at 17,603 ms. A separate setup run without capture received credentials at
14,810 ms. Both used the earlier open-only FullMAC model. They establish
the Bluetooth handoff through credential delivery. Neither run joined the
network or transferred the file. Regenerate older board snapshots after
the AP security state format change.

### Downloading a captured original

To exercise setup, pairing, capture and transfer in one session without
checkpoints, set `FUJIMOD_XE5_DAT` to the X-E5 1.12 update file. Run the
[opt-in firmware test](../emulator-camera/examples/bluetooth.rs) in release mode.

```sh
cargo test --release -p fujimod-emulator-camera --example bluetooth \
  xe5_protected_original_from_setup -- --ignored --nocapture
```

With the stock setup path and a blank SD card, the test verified the JPEG
at 25,145 guest ms. The SDK received credentials at 31,565 ms, associated
at 31,605 ms and installed phone keys at 31,655 ms. DHCP completed at
33,855 ms. After closing PTP the test verified all 1,873,816 original
bytes at 36,937 ms (11,694,056,188 instructions). The run took 528 seconds
on the test host.

To start from the pairing checkpoint instead, add `--download-jpeg` to
the Wi-Fi command above. It implies `--require-jpeg`. For faster retries, capture once and save the encrypted
phone session before credential delivery. Keep these archives local.

```sh
bluetooth FWUP0036.DAT 9500000000 --setup-start --as-installed --sd-card \
  --restore-startup pairing.bin --until-ms 25000 --expect wifi --require-jpeg \
  --numeric-comparison --press menu_ok_button 2400 150 \
  --save-phone-at-ms 12100 captured.bin
bluetooth FWUP0036.DAT 4500000000 --setup-start --as-installed --sd-card \
  --restore-phone captured.bin --until-ms 7000 --expect wifi --require-jpeg \
  --save-phone-at-ms 2960 before-ap.bin
bluetooth FWUP0036.DAT 4500000000 --setup-start --as-installed --sd-card \
  --restore-phone before-ap.bin --until-ms 60000 --expect wifi --download-jpeg
```

The [phone](../emulator-parts-cyw43455/README.md#stock-x-e5-protected-join)
uses the credentials from the Bluetooth SDK. The [PTP client](../emulator-camera/examples/bluetooth/import.rs)
opens the gallery over the simulated TCP connection, downloads the first
original and closes the session. This check targets a blank SD card
with a single capture. After restore it requires exactly one DCIM JPEG.
Only the comparison reads the reference bytes from the emulated SD card.

The strict X-E5 1.12 run captured a 1,873,816-byte JPEG at 11,153 guest ms.
The two checkpoints were saved at 12,113 and 15,083 ms from pairing startup.
After the second restore, the SDK received credentials at 2,520 ms,
associated at 2,557 ms, installed phone keys at 2,612 ms and obtained a
lease at 4,887 ms. At 7,950 ms (936,643,576 instructions) the example
reported `matching_jpeg_bytes` of 1,873,816 and exited successfully.
The stream carried 1,881,687 bytes from the camera including protocol data.
This verifies the SDK's gallery transfer and close. The example does not
assert a camera UI completion message.

### Saving the connected phone

For a faster Wi-Fi retry, add `--save-phone-at-ms 8050 connected.bin`
to the second command above. Save and restore with the same setup and SD card
options. The example saves once at the first suitable encrypted connection
event after the requested time, while the SDK waits for ATT input. With
`--require-jpeg`, the saved session also requires a verified capture.
Keep the create-only archive local. It contains guest RAM and Bluetooth data.

```sh
bluetooth FWUP0036.DAT 3600000000 --setup-start --sd-card --until-ms 9000 \
  --expect wifi --restore-phone connected.bin --save-phone-at-ms 6100 credentials.bin
bluetooth FWUP0036.DAT 450000000 --setup-start --sd-card --until-ms 1500 \
  --expect wifi --restore-phone credentials.bin
```

The [archive](../emulator-camera/examples/bluetooth/checkpoint.rs) contains
one board and the original connection schedule. The [SDK worker](../emulator-camera/examples/bluetooth/phone/journal.rs)
repeats its completed exchanges against a private transcript, checking
outbound frames and deadlines before continuing its pending receive. Earlier
writes stay off the restored radio. The transcript excludes SMP and phone
bond keys. Restore refuses extra button presses and new pairing options.
Budgets and printed guest times start at each restore. The SDK clock and
channel sequence continue from the original run.

On X-E5 1.12 with a blank SD card the first checkpoint fell at 8,052 ms
and the second at 14,172 ms from startup restore. The uninterrupted run
and both restores reached credential reads at 14,562 and 14,592 ms on that
clock and rejected the empty password at 14,622 ms. The last restore ran
18,891,818 instructions. Together the three segments executed exactly the
4,021,494,572 instructions of the uninterrupted run.

### Passive board replay

For a local driver diagnostic, add `--save-board-at-ms 10800 late.bin` to
the second command. The example saves the board at the first completed
slice at or after that guest time, prints the actual time and continues
the phone run. The output file must be new. Keep it local because guest
RAM can contain keys. Replay with the same board and storage options.

```sh
bluetooth FWUP0036.DAT 400000000 --setup-start --until-ms 750 \
  --restore-board late.bin
```

Replay restores the board and pending inputs with a fresh time budget.
It has no simulated phone and refuses `--press`, `--expect` and
`--restore-startup`. Use it to diagnose device accesses. Only a run
with the phone can verify the Wi-Fi exchange.

With `--expect wifi`, add `--require-jpeg` on restore to exercise a
[remote capture before import](../emulator-camera/examples/bluetooth/phone.rs).
Use `--until-ms 25000` to allow for the pulse and file write. The phone
subscribes to both pairing prompts without sharing time or location,
takes one picture, waits two guest seconds and checks the new JPEG on
the SD card before sending the Wi-Fi request. This check uses the same
file and marker validation as `--expect shutter --require-jpeg`. A JPEG
alone cannot pass the Wi-Fi check.

X-E5 1.12 reached WAITING FOR CONNECTED. The setup run progressed past
the monitor call into Linux. The example reports per-core instruction
counts and register samples during quiet periods. At the end it reports
the timer interrupts, Wi-Fi lines, host controller registers and stopped
EL1 state. Keep logs local. Register contents can include sensitive data.
Samples do not affect execution.
For the successful credential read, use [initial setup](#receiving-wi-fi-credentials-after-initial-setup).

For an execution profile, add `--guest-profile profile.json` on restore
with Unicorn or Dynarmic. Repeat `--watch-entry ADDRESS` for selected
function entries. The file records block counts per core and argument
register samples where supported, even when the expected operation
times out. An existing file is refused. Keep profiles local. The profiler
can slow down execution and never supplies input to the devices.

For offline diagnosis, add `--inspect-ram CORE ADDRESS BYTES FILE` to the
restore command. The example translates guest addresses through the chosen
core after execution stops. Access permissions depend on the stopped
core's privilege level. For a known physical RAM address use
`--inspect-ram physical ADDRESS BYTES FILE`. Both forms copy RAM into a
new file, including when a run reaches its instruction limit before the
expected result. An inspection error keeps the original stop reason. Specify
each range separately, in decimal or hexadecimal, up to 16 MiB per range.
No access to device registers is requested. Keep RAM files local.

The initial Linux failure occurred in interrupt-controller setup. The
X-E5 device tree maps a single redistributor at `0xfa0c0000` for core 2.
When nonsecure EL1 saw affinity 0, `gic_populate_rdist` looked beyond
that region. The stopped core reported `ELR_EL1=0xffff0000082afdbc`,
`ESR_EL1=0x96000007` and `FAR_EL1=0xffff000008020008`. The saved return
addresses led back through `panic`, `gic_of_init` and `init_IRQ`.
[Initializing virtual affinity](../emulator-cpu-unicorn/src/aarch64.rs)
and [preserving guest changes](../emulator-cpu-unicorn/src/durable/aarch64/tests.rs)
gave core 2 `MPIDR_EL1=0x80000002` after restore. Linux then reached
`marble_multiplier_recalc_rate` and read the [active clock bank](../emulator-xp5-io/src/clocks.rs)
at `0xffa01100`.

The clock driver continued through G2 and G13. Linux enabled virtual
timer interrupt 27 and programmed [CNTKCTL_EL1](https://support.arm.com/documentation/111107/2026-03/AArch64-Registers/CNTKCTL-EL1--Counter-timer-Kernel-Control-Register).
The [event stream](../emulator/src/board/aprofile.rs) now schedules the
selected counter edges on the local core. [Instruction tests](../emulator/src/board/aprofile/instructions.rs)
cover repeated WFE, coalesced events and WFI isolation.

During futex initialization, `cmpxchg_futex_value_locked` executed
`LDXR W6, [X1]` at `0xffff000008100fa4` with a null pointer. The
[abort handler](../emulator-cpu/src/arm64.rs) now delivers a translation
fault to the guest for an aligned exclusive access when the stage-1
walk confirms the fault. The [regression test](../emulator-cpu-unicorn/src/aprofile/tests.rs)
checks the vector, address, syndrome and preserved destination register.

The next run recorded `ESR_EL1=0x96000004` and `FAR_EL1=0`. Linux
reached `amba_device_try_add` and read the [UART3](../../catalog/soc/xp5/blocks/uart3.json)
peripheral ID at `0xff923fe0`. The device tree names five independent
interrupts for this PL011 at `0xff923000`. The [board test](../emulator-xp5-board/src/board/uart.rs)
checks ID registers and transmit interrupt 309. The [peripheral tests](../emulator-ip-arm/src/pl011.rs)
check the transition from receive to timeout as the FIFO drains. This
port has no attached peer. Bluetooth uses UART1.

With UART3 present, Linux selected `pl011_probe`. The port registration
routine writes the interrupt mask and clear registers as halfwords at
`0xffff000008319b60` and `0xffff000008319b68`. The model accepts aligned
low halfword accesses to the control registers and still requires word
accesses to the ID registers.

The next run entered `pl011_console_setup` for `ttyAMA3,115200n8`.
Core 2 stopped at `BRK #0x800` in `uart_get_baud_rate` at
`0xffff0000083125e8`, with `X0=9600`. At `0xffff0000083194f8` through
`0xffff00000831950c`, `pl011_set_termios` derives the maximum baud rate
from the port clock. The tree selects `<0x07 0x06>` for `uartclk`, on
G3 at `0xffa04000`. The startup checkpoint had multiplier zero.

The [X-E5 setup handoff](../../catalog/firmware/xe5/1.12/xp5-boot/setup-handoff.toml)
declares the G3 state inferred from the tree. In the [Fujifilm kernel
release](../emulator-parts-cyw43455/README.md#x-e5-linux-host), patches
0004 and 0009 specify the gate and divider semantics. The 48 MHz parent
feeds multiplier 18. The first gate has bit 8 set and divider field 6.
Linux adds one to that field before dividing, as seen at
`0xffff000008698014`. The resulting input rate is 123,428,571 Hz.
The physical state inherited from the boot ROM remains unmeasured.
The [PLL bank tests](../emulator-xp5-io/src/clocks.rs) check that bypass,
output gate and divider, and multiplier requests become active only on
their respective commands. Completion is immediate in the model.

With the G3 handoff, a run with a 2.1 billion instruction budget after
restore passed console setup. Core 2 reached `inflate_fast` (including
`0xffff0000082a4b28`) while expanding the initial filesystem. Saved
returns included `__gunzip` at `0xffff0000086928c4` and `do_copy` at
`0xffff000008681858`. The budget expired before SDIO enumeration.

A longer run reached the first observed AArch64 supervisor call after
3,159,129,884 instructions from restore (10,510 guest ms). Unicorn
reported the following PC, `0xffff9c1bbdb4`, with X0 zero. The
[backend](../emulator-cpu-unicorn/src/aprofile/backend.rs) checks the
instruction four bytes before the reported PC and passes its immediate
to [EL1 exception entry](../emulator-cpu/src/arm64.rs). The guest kernel
handles the service. [Instruction tests](../emulator-cpu-unicorn/src/aprofile/tests.rs)
exercise the EL0 and both EL1 vectors, saved state, syndrome, stack switch,
exception return and refusal of EL2 redirection.

With supervisor calls delivered to Linux, two runs reached a data abort
at userspace PC `0xffff7fbee1e0` (10,610 guest ms). Instruction
`0x4cdfa041` is `LD1 {v1.16b, v2.16b}, [x2], #32`. The [abort handler](../emulator-cpu/src/arm64.rs)
checks the translation of the contiguous vector list, including the first
byte of a second page when the list crosses a page boundary. It delivers
the fault without advancing the base register. The instruction tests
cover both LD1 and ST1. The guest still executes the transfer on retry.

The X-E5 1.12 update identifies the SDIO host independently of Bluetooth.
The flattened device tree starts at offset `0x44802bc` in FWUP0036.DAT.
Invert each byte of the 11,425-byte region and decode it with
`dtc -I dtb -O dts`. Its SHA-256 is
`079adf0d121afab2704e1b55b9b4a3f37360a0a2d4f2f3120a383eb07f63354d`.

| Node            | Configuration                                                            | Interrupt          |
| --------------- | ------------------------------------------------------------------------ | ------------------ |
| `mmc@ff9b8000`  | `fujitsu,mb86s70-sdhci-3.0`, 4 KiB, SD ID 2, `wifi-host`, `cap-sdio-irq` | SPI 244, INTID 276 |
| `bcmdhd_wlan@0` | `android,bcmdhd_wlan`                                                    | SPI 127, INTID 159 |

Both nodes are enabled in the tree. With vector fault delivery, core 2
reached the [SDH30 probe](../emulator-parts-cyw43455/README.md#x-e5-host-probe)
and stopped on an unowned halfword read at `0xff9b8100`.
The [X-E5 setup window](../emulator-parts-cyw43455/README.md#host-model)
now connects this host to the CYW43455 command port. Linux configured
power, clock and interrupt delivery. Two runs then reached a
[scheduler lock wait](../emulator-parts-cyw43455/README.md#x-e5-scheduler-wait)
in the virtual timer interrupt. The [first fault](../emulator-parts-cyw43455/README.md#first-linux-request-and-adma2)
occurred earlier, in Linux's SDHCI command path with only SDMA available.
With ADMA2 and IO_CONTROL2 implemented, the host observed [selection and
register replies](../emulator-parts-cyw43455/README.md#linux-device-selection).
With two interrupt security states and guest-programmed SGI grants,
the camera [requested the Wi-Fi driver](../emulator-parts-cyw43455/README.md#stock-dhd-attachment)
and Linux began attaching it to the SDIO device.

### Passive advertising check

Use `--expect advertising-cycle` in the boot example to watch a peripheral
without connecting to it. The first active advertisement is the baseline.
The check requires a change in advertising data or scan response, followed
by an exact match of both fields, the address and address type. Disabling
and re-enabling the same payload or rotating only the address cannot pass.

The runner logs guest milliseconds and transition names without printing
advertisement contents. It samples at execution slice boundaries, so a
transition entirely within one slice can go unseen. The check observes
controller state only. It neither loads a mod nor identifies a sender.
The [UART tests](../emulator-camera/examples/bluetooth/advertising.rs) use
scripted HCI commands. Run them with
`cargo test -p fujimod-emulator-camera --example bluetooth advertising`.

### References and tests

Run `cargo test -p fujimod-emulator-parts-bluetooth` for controller tests and
`cargo test -p fujimod-emulator-ip-arm -p fujimod-emulator-xp5-board --lib bluetooth` for UART and resolved board tests.
Run the phone tests with `cargo test -p fujimod-fuji-bluetooth --test att --test virtual_controller`.

See the Bluetooth Core specifications for [H4 transport](https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core_v6.3/out/en/host-controller-interface/uart-transport-layer.html),
[HCI commands and events](https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-54/out/en/host-controller-interface/host-controller-interface-functional-specification.html),
[ATT](https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-54/out/en/host/attribute-protocol--att-.html) and [GATT](https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-54/out/en/host/generic-attribute-profile--gatt-.html).
