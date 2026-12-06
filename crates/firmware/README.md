# fujimod-firmware

Body-independent update-file mechanisms, with no filesystem or device access.
Native Rust and `wasm32-unknown-unknown` use the same decoder.

## Command-line decompression

From the workspace root, decode one Method-4 stream (including its 20-byte
header) from binary stdin to binary stdout:

```sh
cargo run --locked -p fujimod-firmware --bin fujimod-decompress -- < stream.bin > decoded.bin
```

The command validates and decompresses the stream before writing output. Errors
go to stderr with a nonzero exit status; malformed input produces no stdout.
No Python extension or emulator build is needed.

## Library

- `invert` applies whole-file XOR with `0xff`.
- `decompress` validates a method-4 stream header and decodes bounded literal
  runs and overlapping back references, returning compression statistics.
- `recompress` replaces a validated stream's decoded bytes while retaining
  matches that still produce the replacement. Changed matches become literals;
  overlapping and subsequent matches are checked against the new dictionary.
  Like every stock stream, its output starts a token on each 0x4000-byte page
  boundary: a token that would cross one is replaced by literal runs that fill
  the page exactly. An X-Pro3 flashed with unaligned streams did not cold boot
  (#808).
- `inner_header` reads 32-bit or 64-bit initialized mappings.
- `scan` finds and validates candidate streams in an encoded update file.
- `raw` verifies explicit raw extents, hashes, optional inner headers and entry
  addresses. `overlays` reads bounded 9-word section and 6-word overlay tables,
  checking the supplied flash/DAT bias against compressed mappings.
- `outer_header` reads type 4/6/8 headers and locates a type-8 ECDSA DER trailer.
  Identity records and uninterpreted header fields remain opaque. Parsing a
  trailer does not authenticate a file or verify an update checksum.
- `update_sums` recomputes the five type-6 integrity words. Each is the
  32-bit complement of a byte sum over a region the inner header describes:
  the flash image, a table segment and a trailer sum inverted bytes; two small
  segments sum stored bytes. `reseal_update_sums` rewrites them after an edit.
  Checked on X100V 3.01, X-E4 2.01, X-T3 5.11, X-T30 2.01 and X-T4 2.12: in
  each official file every word matches and resealing it is byte-identical.
  Matching sums do not show that a camera accepts a file.
- `decode` takes explicit `Mapping` values and returns an `Image` with the
  original file's SHA-256 and named `Unit` values (base, bytes, executable).
  Overlay banks are independent units and may share addresses. Mapping sizes
  bound initialized stream bytes; they do not create zero-filled BSS.

Callers supply source identity, expected hashes, mapping selection, expected
overlay records and output paths. No camera model or firmware address
is built into this library. These Rust types are not a serialized file format.

The Python binding exposes `fujimod.firmware` with the same operations. Its
`decode(source, mappings)` takes tuples `(name, DAT_offset, initialized_size,
base, executable, method4)` and returns an `Image`. Header and diagnostic
results are ordinary Python dictionaries; raw payloads are `bytes`.

Section and overlay addresses are byte offsets, not hardware erase-block
indices. The descriptor parser does not impose a processor's flash-block
alignment; it checks table bounds, group sizes, payload extents and the supplied
flash/DAT bias against every executable compressed stream.
