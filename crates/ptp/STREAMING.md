# Bounded whole-object transfers

`StreamingTransport` adds `receive_into` and `send_from` to the existing
`Transport` contract. It is implemented by `UsbTransport`, `StreamTransport`
and the [standard PTP/IP command channel](IP.md).
Existing collected-container sessions and managed transports remain available.

Use `Session::download_to(operation, params, sink)` for an incoming data phase.
The `ChunkSink::begin` header provides its length before payload delivery; reject
an unexpected length there. `write` receives bounded slices and should consume
them synchronously or copy only what the caller needs. Stream framing uses 64 KiB
buffers; USB uses at most 1 MiB bulk transfers. Response and event parameters are
limited to 20 and 12 bytes respectively. Transactions, operation codes, duplicate
or missing data phases and actual delivered lengths are checked by the session.

Use `Session::upload_from(operation, params, length, reader)` for outgoing data.
The reader implements `futures_lite::io::AsyncRead + Unpin`. Exactly `length`
bytes are read; later bytes are untouched. Short sources and I/O errors fail the
transaction. For standard uploads, perform SendObjectInfo first and then stream
SendObject. No whole-image allocation is needed in either direction.

USB uploads combine the container header and first payload into one transfer,
write full-size intermediate transfers and send a zero-length packet when the
container ends exactly on an endpoint packet boundary. Receives consume a pending
ZLP when the final read filled its request. The UsbPipe backend reports completed
bulk transfers, including short-packet termination, rather than arbitrary byte
stream fragments. Endpoint packet sizes are validated before arithmetic.

A sink error cancels delivery without draining unread bytes. Dropping an active
future also abandons the transaction. Either leaves the session pending so later
calls fail with a reconnect requirement; this prevents mixing the remainder into
a later transaction. A complete non-OK camera response clears pending state.
Cancellation does not claim to send USB class cancellation or a vendor abort.
The caller owns reconnection and any partially written output cleanup.

The streaming path is additive: `Session::call` still collects payloads for
small operations. Use the streaming API for large objects; a transport wrapper
must explicitly implement `StreamingTransport` to expose it. No fallback silently
buffers large objects.

Synthetic tests cover fragmented stream reads/writes, bounded multi-chunk
transfers, packet-aligned USB uploads and downloads, ZLP consumption, cancellation,
transaction mismatches, invalid endpoint sizes and short sources.

For a small response that must be collected, use
`Session::download_bounded(operation, params, max_bytes) -> Result<Reply>`.
It checks the advertised data length against the caller's limit before allocating
payload storage, checks each delivered chunk, and returns both `Reply::data` and
response parameters. A zero limit accepts only an empty data phase. Interleaved
events remain queued on the session. Missing data, malformed transactions,
non-OK responses and cancellation follow the same rules as `download_to`.
An oversize rejection abandons the unread payload and requires reconnecting.
GetObjectPropList uses this helper before its typed dataset decoding.

## Collected TCP replies

`StreamTransport` checks a 64 MiB default payload cap per container before
reading its body. Configure `with_max_buffered_payload` before session setup
when a different reply budget is needed. Streaming sinks have independent
limits. A rejected length leaves the body unread and requires reconnecting.

## USB transfer boundaries and large objects

A completed bulk read shorter than the request ends that transfer, even if its
byte count is packet aligned. A camera can send a zero-length packet (ZLP) at
that point. Both collected and streamed reads fail on early termination so the
next response cannot be mistaken for image bytes. `UsbPipe::input_packet_size`
can differ from the OUT size. Collected USB replies default to a 64 MiB payload
cap. The native adapter uses the connection's `TransferOptions.max_reply_bytes`.
A streaming sink chooses its own bound.

Some devices use `0xffffffff` as the USB GetObject container length for a
[large object](https://github.com/gphoto/libgphoto2/blob/29e59e2d03620cb65da0ebde4ea4113a697757ca/camlibs/ptp2/usb.c#L409-L442).
`ChunkSink::begin_unknown` rejects this by default. A sink can opt in by
returning an exact, independently established u64 size. The session checks
the operation and actual byte count, and the transport checks the terminator.
A maximum alone cannot establish the expected length. No additional partial
read opcode is assumed. See [media downloads](../fuji-ptp/MEDIA.md#whole-object-streaming-and-large-movies)
for ObjectSize lookup and post-transfer validation. Tests simulate more than
4 GiB with short-packet and ZLP endings without storing a movie.
