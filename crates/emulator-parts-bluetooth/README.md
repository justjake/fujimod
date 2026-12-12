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

| Action                                       | Board method     | PL011 operation                                     |
| -------------------------------------------- | ---------------- | --------------------------------------------------- |
| Observe legacy advertising and scan response | `inspect_device` | `bluetooth_advertisement()`                         |
| Connect the phone                            | `device_input`   | `bluetooth_input(cx, Central::Connect { address })` |
| Send a frame to the peripheral               | `device_input`   | `bluetooth_input(cx, Central::Acl(frame))`          |
| Receive a frame on the phone                 | `edit_device`    | `take_bluetooth_acl()`                              |
| End the link                                 | `device_input`   | `bluetooth_input(cx, Central::Disconnect)`          |

Frames include a little-endian payload length and channel ID. The controller
fragments and reassembles frames up to 521 bytes, with a maximum HCI ACL data
length of 251 bytes. It queues 16 complete outbound frames. Drain them between
steps. A typed device checkpoint preserves partial packets, link state and
queued frames. Snapshot the phone separately when resuming an active exchange.

## Supported commands

| HCI opcode                             | Operation                                                        |
| -------------------------------------- | ---------------------------------------------------------------- |
| `0x0c03`, `0x0c01`, `0x2001`           | Reset, Set Event Mask, LE Set Event Mask                         |
| `0x0c13`–`0x0c14`                      | Write and read local name                                        |
| `0x0c15`–`0x0c18`                      | Read and write connection accept and page timeouts               |
| `0x0c19`–`0x0c1a`                      | Read and write scan enable (disabled only)                       |
| `0x0c23`–`0x0c26`                      | Read and write device class and voice setting                    |
| `0x0c44`–`0x0c45`, `0x0c51`–`0x0c52`   | Read and write inquiry mode and extended inquiry response        |
| `0x2005`, `0x2017`, `0x2018`           | LE Set Random Address, LE Encrypt, LE Rand                       |
| `0x0c6c`, `0x0c6d`, `0x1004`           | Read and Write LE Host Support, Read Local Extended Features     |
| `0x1001`, `0x1002`, `0x1003`, `0x1005` | Local version, supported commands, features and buffer size      |
| `0x2003`, `0x201c`                     | LE local features and supported states                           |
| `0x1009`, `0x2002`                     | Read BD_ADDR, LE Read Buffer Size v1                             |
| `0x2006`, `0x2008`, `0x2009`, `0x200a` | Legacy LE advertising parameters, data, scan response and enable |
| `0x0406`                               | Disconnect                                                       |

The capability replies describe a virtual LE-only 4.0 peripheral with
dedicated LE buffers. The command mask follows Core Vol 4 Part E §6.27
and leaves reserved bits clear, including octet 14 bit 4.

Both models support undirected connectable advertising with a public or
host-supplied random address, one public-address central and immediate delivery.
The baseband settings support host initialization. Classic links, audio, RF
propagation, baud timing, link encryption and bonding remain unmodeled.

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
stops on other L2CAP channels. All checks fail on a missed milestone
or an unmodeled transfer. Test the phone with scripted replies using
`cargo test -p fujimod-emulator-camera --example bluetooth`.

With the combined interrupt on 297, the seven-byte Reset reply remained
unread. With line 298, X-E5 1.12 reached SEARCHING through the menu, sent
the controller download, switched baud again and issued LE Rand (`0x2018`).
Subsequent runs reached Write Voice Setting (`0x0c26`), Write Inquiry Mode
(`0x0c45`) and Write Page Timeout (`0x0c18`). Advertising, discovery and
registration with camera firmware still need confirmation.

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
