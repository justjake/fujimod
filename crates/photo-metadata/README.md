# Photo metadata

Dependency-free Rust library for EXIF inspection and geotagging. All inputs are
byte slices or explicit values; the crate performs no I/O and reads no process
configuration. Licensed under the workspace's GPL-2.0-only license.

`read` accepts classic TIFF, JPEG, Fujifilm RAF (embedded JPEG), and HEIF Exif
items. It returns raw typed IFD0, Exif, GPS, and Fujifilm MakerNote fields, retaining
unknown enum values. `recipe_integer` reads scalar Fujifilm values by tag number;
for example film mode is `0x1401` and white balance is `0x1002`. The implementation
uses the public [ExifTool FujiFilm tag documentation](https://exiftool.org/TagNames/FujiFilm.html)
and the existing workspace JPEG reader as format references. No external code or
photographs are embedded. MakerNote field bytes use Fujifilm's little-endian,
MakerNote-relative addressing independently of the containing TIFF byte order.

`write_jpeg_gps`, `write_tiff_gps`, `write_raf_gps`, and `write_heif_gps` return new
bytes. They write latitude, longitude, optional altitude and GPS version. TIFF
appends replacement IFD0/GPS directories while keeping existing payloads and their
offsets. JPEG replaces just EXIF APP1 (or inserts it if absent), with a checked
16-bit segment limit. RAF appends a new JPEG and redirects the documented preview
header fields. HEIF appends an Exif item in a new `mdat` and updates its `iloc`
offset/length, leaving encoded image items in place. These are append-based
updates: old location bytes remain. They are not privacy-erasure operations.

HEIF reading supports local file-offset and `idat` extents. Writing requires an
existing, single-extent, file-offset Exif item and 32/64-bit offset/length fields.
External references, unsupported construction methods, open-ended top-level boxes,
multiple Exif items, and other unsupported layouts return errors. BigTIFF is not
supported. Malformed/truncated metadata returns an error rather than partial data.
The API does not decompress or validate encoded image pixels.

`Metadata::capture_time` reads DateTimeOriginal, OffsetTimeOriginal and subsecond
fields. Missing timezone information stays missing: `utc_seconds` requires an
explicit fallback and accepts a signed camera clock correction (negative for a
camera running fast). `Track` validates increasing timestamps and coordinates,
interpolates across the antimeridian, rejects excessive gaps, and never
extrapolates. Track timestamps and matching use whole Unix seconds; capture
subseconds are retained separately.

Run `cargo test -p fujimod-photo-metadata` and
`cargo clippy -p fujimod-photo-metadata --all-targets -- -D warnings`.
Tests construct small synthetic containers and check metadata readback, byte
preservation, truncation handling, calendar validation and track matching. They do
not assert compatibility with every camera or HEIF producer.
