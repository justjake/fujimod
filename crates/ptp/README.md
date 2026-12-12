# fujimod-ptp

Picture Transfer Protocol (PIMA 15740) sessions over any transport. The crate
has no USB or network dependency; a transport is a trait.

## Layers

- **Containers:** the little-endian container of length, type (command, data,
  response, event), code and transaction id.
- **`Transport`:** sends one whole container and receives one whole
  container. Two implementations live here:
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

Camera events (USB interrupt endpoint, Wi-Fi event socket) are not modeled
yet.
