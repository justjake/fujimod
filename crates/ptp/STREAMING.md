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
