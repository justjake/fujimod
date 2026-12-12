# Photo metadata

Rust library for EXIF inspection and geotagging. All inputs are
byte slices or explicit values; the crate performs no I/O and reads no process
configuration. Licensed under the workspace's GPL-2.0-only license.

`read` accepts classic TIFF, JPEG, Fujifilm RAF (embedded JPEG), and HEIF Exif
items. It returns raw typed IFD0, Exif, GPS, and Fujifilm MakerNote fields, retaining
unknown enum values. `recipe_integer` reads scalar Fujifilm values by tag number;
for example film mode is `0x1401` and white balance is `0x1002`. The implementation
uses the public [ExifTool FujiFilm tag documentation](https://exiftool.org/TagNames/FujiFilm.html)
and the existing workspace JPEG reader as format references. No external photographs are embedded. GPX parsing uses the MIT-licensed
quick-xml crate. MakerNote field bytes use Fujifilm's little-endian,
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
extrapolates. Both track points and capture times include nanoseconds.

Run `cargo test -p fujimod-photo-metadata` and
`cargo clippy -p fujimod-photo-metadata --all-targets -- -D warnings`.
Tests construct small synthetic containers and check metadata readback, byte
preservation, truncation handling, calendar validation and track matching. They do
not assert compatibility with every camera or HEIF producer.

## Track geotagging

`Track::from_gpx` imports GPX track points and keeps segment boundaries: it never
interpolates across separate segments. XML size, nesting and point counts are
bounded. Points require strictly increasing timestamps with an explicit UTC offset. Missing elevation stays missing.

`Track::geotag(bytes, GeotagOptions)` accepts an optional explicit capture time,
fallback UTC offset, camera clock correction, maximum track interval and existing
GPS overwrite policy. It returns `Written(bytes)` or a specific `Skipped` reason.
It reads back the result to validate GPS, EXIF and MakerNotes before returning.
Matching uses fractional seconds from both the track and EXIF, up to nanosecond precision. Existing GPS is preserved by default.

A runnable CLI caller writes a separate, create-new output file:

```sh
cargo run -p fujimod-photo-metadata --bin geotag -- track.gpx input.jpg output.jpg -18000 -30
```

Here the fallback timezone is UTC-5 and the camera was 30 seconds fast. The CLI
uses a maximum five-minute track interval; `--overwrite-gps` permits replacing
existing GPS. An embedded EXIF timezone takes precedence over the fallback. The
input and an existing output file are never overwritten.

For bounded remote reads, `read_jpeg_prefix(bytes)` stops at the first complete
EXIF APP1 segment. Later JPEG markers may be absent or truncated. The complete
APP1 and all referenced TIFF metadata must be present; this helper does not
validate subsequent segments or detect later duplicate EXIF. `read` keeps its
whole-header validation and duplicate detection.

`raf_preview_range(header, file_size)` accepts at least 92 RAF header bytes and
the advertised complete object size, returning the embedded JPEG's checked
`Range<u32>`. It validates the signature, minimum offset/length, addition overflow
and end against that size, without requiring preview bytes in the header. Fetch
that range (or a bounded prefix of it), then use `read_jpeg_prefix` to validate
and decode its EXIF. The range alone does not verify the preview's JPEG content.
