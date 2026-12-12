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

## Board setup

The [XP5 UART1 record](../../catalog/soc/xp5/blocks/uart1.json) locates the
X-E5 1.12 Bluetooth link at `0xff921000`, interrupt 297, 115200 baud, 8N1.
Resolve the windows with `boot::device_windows` and select that PL011 window.
Before board assembly call `board::uart::attach_bluetooth` with a
`BluetoothConfig` containing a six-byte public address in HCI byte order.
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
| `0x1009`, `0x2002`                     | Read BD_ADDR, LE Read Buffer Size v1                             |
| `0x2006`, `0x2008`, `0x2009`, `0x200a` | Legacy LE advertising parameters, data, scan response and enable |
| `0x0406`                               | Disconnect                                                       |

The model supports one public-address link with undirected connectable advertising.
It delivers traffic immediately. RF propagation, baud timing, encryption, bonding,
vendor commands and controller patch loading are outside this model. The UART
refuses unsupported transfers and reports the pending HCI opcode in diagnostics.

The X-E5 catalog records HCI Reset followed by vendor command `0xfc27`.
Its parameters and reply still need qualification. A firmware-backed test needs
to reproduce that startup, reach advertising under camera firmware and complete
the same SDK exchange with firmware handling the requests.

Run the controller, UART and resolved board tests with
`cargo test -p fujimod-emulator-parts-bluetooth -p fujimod-emulator-ip-arm -p fujimod-emulator-xp5-board --lib bluetooth`.
Run the phone tests with `cargo test -p fujimod-fuji-bluetooth --test att --test virtual_controller`.

See the Bluetooth Core specifications for [H4 transport](https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core_v6.3/out/en/host-controller-interface/uart-transport-layer.html),
[HCI commands and events](https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-54/out/en/host-controller-interface/host-controller-interface-functional-specification.html),
[ATT](https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-54/out/en/host/attribute-protocol--att-.html) and [GATT](https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-54/out/en/host/generic-attribute-profile--gatt-.html).
