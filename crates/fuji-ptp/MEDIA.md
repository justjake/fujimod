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
