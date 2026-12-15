# fujimod-ptp

Picture Transfer Protocol (PIMA 15740) sessions over any transport. The crate
has no USB or network dependency; a transport is a trait.

## Layers

- **Containers:** the little-endian container of length, type (command, data,
  response, event), code and transaction id.
- **`Transport`:** sends one whole container and receives one whole
  container. Choose a transport for the connection.
  - [Managed callbacks](MANAGED.md) carry commands through an OS camera session.
  - [Standard PTP/IP](IP.md) uses separate command and event sockets.
  - `UsbTransport<P: UsbPipe>` splits containers into bulk transfers, ends a
    transfer that fills its last packet with a zero-length packet and reads
    containers back by their length. `UsbPipe` is one bulk endpoint pair
    (`write`, `read`, `packet_size`); `fujimod-usb` implements it for its
    `BulkPipe`, so the same session runs on native USB, WebUSB and cameras
    shared through the USB proxy.
  - `StreamTransport<S>` carries containers on a byte stream, delimited by
    their length field, as Fujifilm cameras do over Wi-Fi. Either side ends
    the session with `END` (`08 00 00 00 ff ff ff ff`) in place of a
    container; receiving it reads as `Error::Ended`, and `end` sends it.
- **`Session<T: Transport>`:** opens and closes session 1 and runs
  transactions: a command, an optional data phase either way, and the
  response.
- **Data:** `Reader`, `write_string` and `DeviceInfo` parse and build PTP
  datasets.

## Camera protocols

Use `Session::attached` for a session opened by an OS camera framework and
[`ManagedTransport`](MANAGED.md) to implement its whole-command callback. Use `Event::parse`
for USB interrupt packets, `EventSource` for a separate stream and
`Session::take_event` for events interleaved on the command channel.
For [standard events](EVENTS.md), use `Event::kind` and a separate
`UsbEventReader` on the interrupt endpoint. If a transaction is interrupted,
reconnect before issuing further commands.

`Session::device_info` reports advertised operations, events, properties and
formats. `property` and `object_property` read PTP and MTP descriptors.
Use `set_property` to check writability, type, range and enumeration before
sending a value. Camera-specific controls still need readback. Use
`storage_ids`, `storage_info`, `handles`, `object_info`, `thumbnail` and
`partial` for bounded browsing and downloads. Devices that advertise MTP
GetObjectPropList can return [metadata for multiple objects](OBJECT_LIST.md)
in one transaction. See [object and property management](MANAGEMENT.md) for
counting, copying, moving, editing references and resetting one property.

For larger transfers see [streaming USB and TCP](STREAMING.md). A
`ChunkSink` receives a length before any payload and can reject it up front.
The [standard PTP/IP adapter](IP.md) uses separate command and event sockets
with PTP/IP framing. Fujifilm PC AUTO SAVE uses `StreamTransport`.
