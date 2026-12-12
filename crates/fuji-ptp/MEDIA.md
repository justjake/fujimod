# Shared media operations

`media` operates on a generic `Session<T>`, so USB and wireless callers share the
same policy. It owns no filesystem, sockets, environment variables, or UI.

- `browse` requests handles for an explicit storage/folder, bounds the number of
  metadata requests, and filters kind, protection, size and filename. Folder zero
  means all objects under standard PTP; `u32::MAX` means the storage root.
- `pair` groups JPEG, HEIF, RAF and movie basenames within a storage and parent
  folder. Duplicate members are retained; naming association is not exposure
  identity. Extensions are case insensitive.
- `thumbnail` retrieves a size-checked PTP thumbnail; `raf_preview` reads the RAF
  header and embedded JPEG range without downloading raw image data. `read_range`
  supports other bounded metadata/header readers and completes short reads.
- Rating uses the MTP `0xdc8a` descriptor, a raw 0–100 `UINT16` value, and validates
  writability/range through the shared session. Protection and deletion require
  one concrete handle. Unsupported camera operations propagate their PTP errors.

## Original-object transfer

`download` uses GetPartialObject with a caller-selected chunk size (maximum
16 MiB) and offset alignment. Short positive reads advance progress; alignment
may require rereading the leading bytes of a subsequent chunk. A zero-progress
read fails. Every delivered byte belongs to the requested original object and
completion requires its exact advertised size. Object metadata is checked before
and after transfer to detect ordinary handle reuse and changes.

`Checkpoint` is serializable and includes camera identity, storage, folder,
handle, name, format, dates, sequence, size, offset and rolling IEEE CRC32. The
caller supplies a stable camera identifier. Metadata identity cannot detect a
replacement object with identical metadata. A supplied expected CRC verifies
transfer integrity against the caller's independent source; otherwise the rolling
CRC supports local checkpoint integrity, not device-side content verification.

The `DownloadSink` contract is explicit: validate local prefix bytes against the
checkpoint; commit idempotent offset writes and their checkpoint durably before
returning. Persistence and crash recovery are the caller's responsibility. A sink
may overwrite bytes beyond its last committed checkpoint after interruption.
Cancellation is checked between complete PTP transactions and returns the durable
checkpoint. Transport errors propagate; reconnect before resuming an unfinished
transaction. No hidden retry loop or filesystem cache is used.

Requested chunks are bounded. A transport must also enforce a received-container
size bound against a misbehaving device; this layer cannot undo allocations made
by `Transport::receive`.

A resized JPEG is a different representation. `ResizedCopy::checked` validates
bytes against the resized transfer's advertised size and caller limit. It never
uses the original size or an original download checkpoint. Vendor-specific resized
retrieval remains capability-qualified by the caller instead of guessing an
operation code or changing camera state implicitly.

Tests use a synthetic transport for aligned short reads, cancellation, JSON
checkpoint round-trip, resume, stale identity, local corruption, no progress,
CRC32, pairing, filtering and resized-copy size separation. No hardware is used.

## Whole-object streaming and large movies

`download_whole` uses `Session::download_to(GetObject)` with bounded memory. It
accepts the expected `ObjectIdentity`, the peer's current `DeviceInfo`, a
`WholeDownloadOptions { max_bytes, write_bytes, expected_crc32 }`, a fallible
`write(offset: u64, bytes: &[u8])` callback and a cancellation callback. No socket,
filesystem, environment or automatic capability probes are involved.

Every write starts at a sequential u64 offset and contains at most `write_bytes`
(1 byte to 16 MiB). Treat all writes as provisional until `WholeDownloadOutcome::Complete`;
that result includes the original identity, resolved u64 size and rolling CRC32.
It requires exact bytes, a successful PTP response, stable pre/post identity and,
when provided, the expected CRC. CRC is not device-side verification without an
independently supplied expected value. Sink failures and protocol errors do not
publish success. Whole-object transfers restart from zero. Their partial output
is not a resumable `Checkpoint`.

The normal ObjectInfo size is a 32-bit wire field. `0xffffffff` is treated as
unresolved, never as an exact completed movie length. For that sentinel,
`download_whole` requires independently read MTP ObjectSize `DC04` of type U64:
explicitly advertised `GetObjectPropValue` takes precedence, otherwise explicitly
advertised `GetObjectPropList` is queried for that object/property with depth zero.
There is no unadvertised probe or retry through another operation on failure.
The size is reread after transfer and must match. ObjectInfo and size-property
responses are streamed into small bounded buffers. The caller byte cap is checked
before GetObject. Existing partial `download` rejects the unresolved sentinel.

For USB unknown-length GetObject containers, the sink's `begin_unknown` returns
this independently resolved exact byte count. The PTP transport/session owns USB
termination and exact receipt validation. Finite container lengths must match the
metadata too. A u64 size does not enable a 64-bit partial-read opcode. Standard
stream framing still has its own length restrictions. This layer does not invent
an extension or claim every Fuji mode supports large transfers.

Cancellation is checked before I/O, between metadata operations and before each
bounded sink write. `Canceled { bytes, reconnect }` counts successfully accepted
bytes. `reconnect=true` means the data phase was interrupted and the session must
be discarded. False means cancellation occurred at a transaction boundary. The
caller supplies transport deadlines and may drop the future to cancel stalled
I/O, which also requires reconnection. No automatic retry is performed.

Public evidence:

- [libgphoto2 size-sentinel resolution](https://github.com/gphoto/libgphoto2/blob/29e59e2d03620cb65da0ebde4ea4113a697757ca/camlibs/ptp2/ptp.c#L10595-L10609).
- [libgphoto2 Fuji partial-read exclusion and whole-object fallback](https://github.com/gphoto/libgphoto2/blob/29e59e2d03620cb65da0ebde4ea4113a697757ca/camlibs/ptp2/library.c#L9260-L9345).
- [libgphoto2 USB sentinel handling](https://github.com/gphoto/libgphoto2/blob/29e59e2d03620cb65da0ebde4ea4113a697757ca/camlibs/ptp2/usb.c#L409-L442).

Synthetic streaming tests exercise finite/unknown headers, both advertised size
routes, large metadata without large allocation, caps, cancellation, bounded
writes, identity changes, short payloads, sink failures and CRC failures. These
are implementation checks, not hardware qualification of a Fuji large-movie mode.
