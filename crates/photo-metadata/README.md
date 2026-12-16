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

[`embedded_thumbnail`](THUMBNAIL.md) borrows a JPEG thumbnail from a JPEG or
RAF prefix when the EXIF directory and thumbnail fit within the supplied bytes.

`write_jpeg_gps`, `write_tiff_gps`, `write_raf_gps`, and `write_heif_gps` return new
bytes. They write latitude, longitude, optional altitude and GPS version. TIFF
appends replacement IFD0/GPS directories while keeping existing payloads and their
offsets. JPEG replaces just EXIF APP1 (or inserts it if absent), with a checked
16-bit segment limit. RAF appends a new JPEG and redirects the documented preview
header fields. HEIF appends an Exif item in a new `mdat` and updates its `iloc`
offset/length, leaving encoded image items in place and dropping zero padding after
the last box. These are append-based updates: old location bytes remain. They are
not privacy-erasure operations.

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

`CaptureTime::parse_ptp` reads the [PIMA 15740 DateTime format](https://people.ece.cornell.edu/land/courses/ece4760/FinalProjects/f2012/jmv87/site/files/pima15740-2000.pdf#page=25)
(section 5.3.4.1). It accepts `YYYYMMDDThhmmss`, optional tenths and an
optional `Z` or signed `HHMM` offset. Missing zones stay unspecified.
`Track::from_segments` accepts a sequence of recording intervals from a native
location provider. It checks ordering across intervals and never interpolates
between them. `Track::geotag_with_fallback` uses a per-photo capture time
only when EXIF lacks DateTimeOriginal. A caller-supplied
`GeotagOptions::capture_time` overrides both sources for every file using
those options. Leave it unset for ordinary batches.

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

## GPS fix details

Opt in with `write_gps_details(bytes, GpsDetails)` and read with
`Metadata::gps_details()`. The writer selects TIFF, JPEG, RAF or HEIF using the
same container implementations and preservation rules as the coordinate-only
APIs. `GpsDetails::from(location)` initializes all optional details as absent.
For example, a caller receiving a live location fix can set:

```rust
use fujimod_photo_metadata::{GpsDetails, GpsUtc, Location, write_gps_details};
let mut fix = GpsDetails::from(Location {
    latitude: 48.8566, longitude: 2.3522, altitude_meters: Some(35.0),
});
fix.utc = Some(GpsUtc {
    year: 2026, month: 12, day: 12, hour: 16, minute: 30, second: 5,
    microsecond: 125_000,
});
fix.horizontal_error_meters = Some(3.5);
let tagged = write_gps_details(b"\xff\xd8\xff\xd9", fix)?;
# Ok::<(), fujimod_photo_metadata::Error>(())
```

UTC date/time represents the GPS fix, not the image's local capture clock. Its
calendar is validated (years 1–9999), with exact microsecond output; leap-second
values are rejected. Speed preserves explicit km/h, mph or knots (`SpeedUnit`).
Travel direction (`track`) and camera direction (`image_direction`) are separate,
with explicit true/magnetic north references and degrees in [0, 360). Horizontal
positioning error is in meters. Nonfinite/negative speed or error and invalid
reference/value pairs fail. Speed/error encoding prefers 0.001-unit precision,
reducing precision for large values to fit EXIF's unsigned 32-bit rational
numerator; values above `u32::MAX` fail. Directions use 0.001-degree precision;
a value that would round up to 360 is rejected. Readers reject incomplete pairs,
invalid dates, malformed types and zero rational denominators.

The detailed writer replaces standard GPS tags 0–31, removing omitted fields
rather than carrying a previous fix's time, speed, bearing, status, dilution or
destination into a new location. Unknown GPS tags above 31 remain, as do unrelated
EXIF, MakerNotes and encoded images. Old bytes remain physically present under
the append-based preservation policy. Existing `write_*_gps` and `Track::geotag`
retain their coordinate-only behavior, including retention of other GPS tags.
Callers choose their own fix age/accuracy policy and perform all I/O explicitly.

Independent implementation based on public EXIF field definitions in ExifTool:
[UTC time](https://github.com/exiftool/exiftool/blob/a0eb57a5eb9f043bd67530fec6efece88931bb64/lib/Image/ExifTool/GPS.pm#L128-L142),
[speed and direction units](https://github.com/exiftool/exiftool/blob/a0eb57a5eb9f043bd67530fec6efece88931bb64/lib/Image/ExifTool/GPS.pm#L197-L235),
and [UTC date/horizontal positioning error](https://github.com/exiftool/exiftool/blob/a0eb57a5eb9f043bd67530fec6efece88931bb64/lib/Image/ExifTool/GPS.pm#L309-L347).
This is file metadata handling, not a camera GPS synchronization wire protocol.
