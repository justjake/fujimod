# PTP through an OS camera session

A phone or desktop framework may open the PTP session and expose a callback
for one command at a time. For example, Apple's
[ImageCaptureCore](https://developer.apple.com/documentation/imagecapturecore/iccameradevice/requestsendptpcommand%28_%3Aoutdata%3Acompletion%3A%29)
accepts a command and optional outgoing data. A
[Swift example](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/Sources/FujiKit/ImageCaptureTransport.swift#L116-L151)
shows the callback arguments. Supply the platform binding in the host app.

```rust
use fujimod_ptp::{HostPackets, ManagedTransport, PacketHandler, Session};

fn attach<H: PacketHandler>(host: H, next_id: u32)
    -> Session<ManagedTransport<HostPackets<H>>>
{
    let packets = HostPackets::new(host, 1 << 20, 64 << 10);
    Session::attached(ManagedTransport::new(packets), next_id)
}
```

1. After the OS opens the camera, attach with the next transaction ID.
   Serialize commands for that session. The example caps incoming data at
   1 MiB and outgoing data at 64 KiB.
2. Implement `PacketHandler::submit`. Pass the command bytes unchanged to
   `requestSendPTPCommand(_:outData:completion:)`. They include the PTP
   command header and up to five parameters. Pass `data_out` separately,
   without a container header. An absent phase is `None`.
3. Resolve the callback once, including timeouts or disconnection. Surface
   framework errors as transport errors. Enforce `max_data_in` before copying
   incoming bytes into Rust. Return `PacketReply` with raw incoming data and
   the full PTP response packet (12–32 bytes). For APIs returning empty data
   when no incoming phase occurred, use `None`. Use `Some(Vec::new())` only
   for a known empty incoming phase. A command can transfer data in one direction.
4. The adapter checks size, packet kind, transaction ID and response parameter
   alignment before delivering any data. It requires an explicit response.
   A complete camera error returns `Error::Response`. For malformed packets,
   transport errors or cancellation, discard pending callbacks and reconnect.
5. Use `Session::into_inner` when finished and let the host close the camera.
   Calling `open` or `close` would send extra protocol transactions.

The host may already have allocated its reply by the time the callback runs.
Use this adapter for bounded requests. For movies use the platform file API
or a [streaming transport](STREAMING.md). Keep OS event notifications separate
and parse complete event packets with `Event::parse`. Hosts that already work
with decoded containers can implement `TransactionHandler` directly.
