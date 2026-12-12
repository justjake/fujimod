# PC AUTO SAVE import

Run the example while the paired camera is offering PC AUTO SAVE:

```sh
cargo run -p fujimod-fuji-wireless --example import -- HOST:PORT DIRECTORY
```

Optional geotagging takes a GPX track, fallback UTC offset and clock correction
in seconds (a camera running 30 seconds fast needs `-30`):

```sh
cargo run -p fujimod-fuji-wireless --example import -- HOST:PORT DIRECTORY track.gpx -18000 -30
```

The example keeps the socket’s default Nagle behavior, retries connection for up to ten minutes, and
sets 30-second socket I/O deadlines. Run it again after interruption. It uses the
shared `import::receive` state machine rather than duplicating the wire protocol.

Files use a SHA-256 identity prefix and a sanitized camera filename. The identity
contains the PC AUTO SAVE camera name plus the original `Photo` (filename, capture time and
original size), so different named cameras or photos do not overwrite each other. Keep camera names
unique; the receipt contract intentionally uses the PC AUTO SAVE camera name.
Output publication is create-new; a matching existing output is accepted only
after size and SHA-256 verification, allowing recovery between publication and
receipt persistence. A conflicting file is never overwritten.

`.fujimod-import/` stores original `.part` files, atomic JSON checkpoints and
receipts. Every chunk is synced before its checkpoint is atomically replaced.
Resume rehashes the saved prefix before accepting its offset, truncates any
uncommitted tail, and refuses corruption. Receipt lookup checks identity, output name and size without rereading image
contents. The stored SHA-256 is used for publication-conflict recovery. Receipts
retain the camera's original identity and size even when geotagging changes the
output size. After a durable receipt, duplicate unmodified originals and checkpoints are
removed. Distinct originals from changed geotagged outputs remain available for
recovery and manual archiving. Original output digests reuse the transfer’s SHA
state; changed output digests are computed from the tagged bytes already in
memory. Use one importer per
output directory. Metadata identity is not a camera-provided content hash.

Geotagging uses the embedded EXIF time/offset when available and a maximum
five-minute track interval. Existing GPS is preserved. Skips and unsupported
metadata preserve the original bytes and print a reason. The geotagging library
validates GPS and MakerNotes after writing; append-based metadata writes retain
old metadata bytes. Network transfer remains chunked; optional geotagging loads
one completed supported photo into memory, limited to 256 MiB. Movies and larger
files are copied unchanged.

Files are synced before publishing receipts; directory entries are also synced on
Unix. Other platforms use the filesystem's atomic rename/no-clobber behavior and
file syncing. A power loss still requires the filesystem to honor these operations.

Synthetic persistence tests run without a camera:

```sh
cargo test -p fujimod-fuji-wireless --example import
```
