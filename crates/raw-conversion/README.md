# Tethered RAW conversion

`fujimod-raw-convert` has an X-Trans IV or V body (X-T4, X-S10, X-E4, X100V,
X-H2S, X-T5, X100VI, …) develop RAFs with its own processor, the way
FUJIFILM X RAW STUDIO does. It takes a job file. Each job names a RAF and
the settings to apply. The tool writes the camera's rendered images unchanged and adds
one manifest line per job.

Set the camera to **CONNECTION SETTING > CONNECTION MODE > USB RAW
CONV./BACKUP RESTORE** before connecting it. The tool changes only the
conversion profile, starts conversions and deletes each converted image from
the camera's RAM after saving it. It does not write to the SD card or
change any camera setting.

```sh
cargo run --release -p fujimod-raw-conversion --bin fujimod-raw-convert -- \
  --jobs jobs.json --out OUT --raf base=DSCF0001.RAF --raf iso3200=DSCF0005.RAF [--dry-run]
```

- `--checklist` prints what to shoot: each RAF name in job order, with its
  job count and the description from the job file's optional `rafs` map.
  `--dry-run` prints the checklist too.
- `--dry-run` loads and checks the job file, then lists every job with its
  RAF, its settings and the profile words it writes (`index=value`). It also
  says whether `OUT` already has the job. It does not touch USB.
- A run skips jobs that `OUT/manifest.jsonl` already records, so after an
  interruption it continues from the first unfinished job. A converted job
  counts as finished only while its image is still there at the recorded
  size. A session left open by an interrupted run is reused.
- Each RAF is uploaded once and converted for all of its consecutive jobs.
  `--upload-each` uploads again before every job.
- `--conversion-timeout SECONDS` (default 120) bounds the wait for each image.
- Camera selection follows FujiMod discovery. A single local Fujifilm device
  is used directly. With `FUJIMOD_USB_PROXY_URL` set to a share link
  ([SHARING.md](../usb-proxy/SHARING.md)), the shared camera is used
  instead. On macOS, quit Image Capture and other apps that claim PTP
  cameras on the computer the camera is plugged into.

## App sessions

Use `development::Development` with an open PTP session in USB RAW conversion
mode. The app supplies the RAF, storage and transport deadlines. Keep exclusive
control of the connection and the camera's RAW processor until the last result
is saved. A stale conversion or another controller producing a single new image
cannot be distinguished from the requested conversion by handle alone.

1. Call `Development::upload(&mut session, raf)` with a byte slice, or
   `upload_from(&mut session, length, &mut reader)` for streaming transfers.
   The SDK checks DeviceInfo, the Fujifilm manufacturer and USB mode 6 before
   announcing the RAF. The streamed upload reads exactly the declared length.
2. Use `as_shot()` to inspect the original profile. For each look, call
   `preview(&settings)` for a draft JPEG or `start(&settings)` for the final image.
   Both use the original profile and the same download lifecycle. A missing,
   refused or changed requested word prevents the start command.
3. Call `wait(timeout)` until it returns `Some(handle)`. A zero timeout polls
   once. `None` leaves the same request pending. A second start is refused.
   A changed existing handle set or multiple new handles stops the operation.
   The wait interval bounds polling. The adapter must bound individual I/O.
4. Use `download()` for an `Image` containing `format` and `bytes`, or
   `download_to(&mut sink)` to receive chunks and return the detected `Format`.
   Check the actual type against `settings.format()`. For large TIFFs, use
   a streaming transport and enforce the app's size limit in `ChunkSink::begin`.
   Keep streamed bytes in temporary storage until the operation succeeds.
5. Once the image is durable, call `acknowledge_saved()`. This checks the
   handle set again before deleting the temporary camera result. The next
   look can now use the same RAF. Dropping the owner sends no commands.
   Reconnect after interruption during I/O or `State::Uncertain`. Account for
   any late result before issuing another conversion.

`recipe::from_native_look` converts an inspected X100F, X-T3, X-T5 or X100VI backup look
to `Settings` when its reported fields are resolved and supported by D185.
If the inspector reports unresolved bytes, review those fields before using
`recipe::to_settings` with a deliberately edited recipe.

The batch CLI streams both RAF and rendered image transfers and hashes each as it passes.
It synchronizes a temporary output before renaming it, then rechecks the
camera handle before cleanup. Inspection uses the first 1 MiB of each JPEG.
Later frame headers can cause an inspection error without truncating the file.

## Output formats

Set `Settings::output_format` or the JSON field `output_format`. For example,
`{"film":"PROVIA","output_format":"TIFF16"}` requests a 16-bit TIFF. Jobs
inherit the base format and can override it. JPEG is the default. Drafts only
accept JPEG. The camera may reject a profile or substitute a different format.

| JSON     | Rust             | D185 file type | Extension |
| -------- | ---------------- | -------------- | --------- |
| `JPEG`   | `Format::Jpeg`   | 7              | jpg       |
| `TIFF8`  | `Format::Tiff8`  | 9              | tif       |
| `TIFF16` | `Format::Tiff16` | 11             | tif       |
| `HEIF`   | `Format::Heif`   | 18             | hif       |

The [published conversion profile](https://github.com/zgrimz/fujifilm-ptp-reference/blob/d78c79b7558169bace8cace483daf6975eb148aa/docs/06-conversion-profile.md#parameter-table)
describes these values and an X-T50 TIFF16 conversion. Actual camera support
depends on the body and mode. `Format::identify` checks up to 64 KiB of a
file header. `output::Probe` accepts consecutive chunks and also follows the
first TIFF directory offset, keeping up to another 128 KiB around a late
directory. Both app and batch transfers use this bounded reader. The checks
identify a format without decoding pixels.

- JPEG requires SOI and the next marker prefix.
- TIFF requires classic TIFF with uniform 8-bit or 16-bit BitsPerSample in
  IFD0. Values outside the retained regions and BigTIFF are unsupported.
- HEIF requires a complete first `ftyp` box with a `heic` or `heix` brand.
  Generic `mif1` alone is ambiguous. Dimensions come from the primary item's
  associated `ispe` before rotation or cropping. The complete `meta` must
  fit in the prefix for this optional measurement.

The following commands reproduce the independent file checks with FFmpeg
and macOS `sips`. The tests stream each image at multiple chunk sizes and
also retrieve it through a scripted PTP camera.

```sh
export RENDER_FIXTURES="$(mktemp -d)"
for item in rgb24:tiff8.tif rgb48le:tiff16.tif yuvj420p:jpeg.jpg; do
  ffmpeg -f lavfi -i testsrc2=s=192x128:d=1 -frames:v 1 -pix_fmt "${item%:*}" "$RENDER_FIXTURES/${item#*:}"
done
sips -s format heic "$RENDER_FIXTURES/jpeg.jpg" --out "$RENDER_FIXTURES/heif.hif"
cargo test -p fujimod-raw-conversion independent -- --ignored
```

## RAFs on the camera's SD card

In USB RAW CONV. mode the camera exposes no SD card files; conversions take
RAFs from the computer. To use RAFs shot on the body, first set CONNECTION
MODE to USB CARD READER, where the SD card is a PTP store, and read them:

```sh
fujimod-raw-convert card list
fujimod-raw-convert card fetch --dir RAFS base=DSCF0001.RAF iso3200=DSCF0005.RAF
```

`card list` prints each RAF's file name, ISO, capture date and size. The ISO
comes from the Exif of the RAF's embedded preview, read with two
GetPartialObject (`0x101B`) calls: the 92-byte RAF header holds the preview's
big-endian offset at 84 and length at 88 (LibRaw `parse_fuji`, dcraw). `?`
means the camera refused the partial read. `card fetch` downloads the named
files whose local copy is missing or the wrong size, then prints the `--raf`
flags for the conversion run. Neither command deletes or changes anything on
the SD card. Then set CONNECTION MODE back to USB RAW CONV./BACKUP RESTORE
to convert. Both mode changes are made on the camera.

## A custom-setting slot for a test chart

`chart-slot` sets up one of an X100VI's custom-setting slots (C1–C7) for
shooting a test chart, over the same USB RAW CONV./BACKUP RESTORE connection:

```sh
fujimod-raw-convert chart-slot write --slot 7 --dry-run      # what it would write; no USB
fujimod-raw-convert chart-slot save --slot 7 --saved c7.json # never overwrites c7.json
fujimod-raw-convert chart-slot write --saved c7.json
fujimod-raw-convert chart-slot restore --saved c7.json
```

`write` sets PROVIA, D RANGE PRIORITY OFF, white balance 6700 K, L 3:2,
FINE+RAW, grain, COLOR CHROME, FX BLUE and smooth skin OFF, every tone, color,
sharpness, noise reduction, clarity and white-balance-shift setting 0, lens
modulation optimizer OFF, sRGB and DR100, and names the slot CHART. Every
write is read back at the width the camera reports and stops on a mismatch.
`restore` puts back the bytes `save` read, in an order the camera accepts.
ISO, shutter speed, aperture, focus mode and the self-timer are not part of a
slot and stay on the camera's dials.

It runs only on an X100VI with firmware 1.31 and refuses any other body or
firmware. The slot properties (`0xD18C` selects the slot, `0xD18D` its name,
`0xD18E`–`0xD1A4` its settings) follow other X-Trans V bodies and are
unverified on the X100VI; the tests run against a fake camera that applies
the slot's film, white balance and D range priority rules.

## Job file

See [Shooting Condition and white balance](PROFILE_CONTROLS.md) for optional
overrides, including the camera's three custom measurements and Auto priorities.

```json
{
  "base": {
    "white_balance": "AS_SHOT",
    "dynamic_range": 100,
    "color_space": "SRGB",
    "image_size": "L_3_2",
    "image_quality": "FINE",
    "grain": "OFF"
  },
  "jobs": [
    { "id": "provia", "raf": "base", "settings": { "film": "PROVIA" } },
    {
      "id": "acros-iso3200-nr-4",
      "raf": "iso3200",
      "settings": { "film": "ACROS", "noise_reduction": -4 }
    }
  ]
}
```

Each job's settings are layered over `base`. Field names and values are listed
in `src/profile.rs` (`Settings`). Values are the camera's menu steps; for
example, `clarity: 3` is CLARITY +3. `color_space` is `SRGB` or `ADOBE_RGB`;
`highlight` and `shadow` accept half steps such as `-1.5`. The tool rejects
unknown fields, out-of-range values, missing films and repeated or non-file-name
ids before it connects to a camera.

The camera fills the profile from the uploaded RAF. A job overwrites only the
words its settings produce. Every other word stays as the camera reported it.
Words 22 and 25 hold MONOCHROMATIC COLOR on monochrome films and white-balance
data on color films. They are written only for MONOCHROME and ACROS jobs, with 0
when the job leaves them unset.

## Manifest

`manifest.jsonl` records each job's ID, RAF file name and SHA-256, merged
settings, camera identity and firmware. The saved profiles show the input
(`as_shot`), host write (`sent`) and any different readback (`camera`).
The output entry records the actual format, file name, SHA-256, size and
dimensions. JPEG inspection also reports integer Exif and MakerNote tags.
If metadata inspection fails, the image remains saved with an `inspect_error`.

| Status        | Meaning                                                                                                                                             |
| ------------- | --------------------------------------------------------------------------------------------------------------------------------------------------- |
| `converted`   | Saved the requested format.                                                                                                                         |
| `substituted` | Saved a different format under `ID.fallback.EXT` and recorded the reason. The job counts as finished while its file is intact.                      |
| `unsupported` | The profile lacks an explicit field, the camera refused the profile, or readback changed an explicit setting or the output type. No render started. |
| `failed`      | Conversion was refused or timed out. A subsequent run retries this job.                                                                             |

A refusal lets the batch continue. A timeout stops it so a late result
cannot be attributed to the next job. Resolve the pending conversion before
restarting. If format identification fails, the temporary file and the
camera result remain available. The batch stops before deleting anything.
Missing or changed base settings other than output type are reported and
the job can still convert.

## Protocol

PTP over the camera's bulk endpoints (PIMA 15740, USB Still Image Capture
Device Definition). A data phase or container that fills its last packet ends
with a zero-length packet. Fujifilm-specific parts:

| What                         | Value                                                                                                                                    | Source                                                                                                                                             |
| ---------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------- |
| Upload ObjectInfo            | vendor operation `0x900C`, params `0, 0, 0`; ObjectInfo with format `0xF802`, the RAF size and file name `FUP_FILE.dat`                  | libfuji `lib/fuji_usb.c` `fuji_send_raf`, `fuji_send_object_info_ex`; `lib/fujiptp.h`                                                              |
| Upload data                  | vendor operation `0x900D`, no params, the whole RAF                                                                                      | same                                                                                                                                               |
| Conversion profile           | device property `0xD185`, read with GetDevicePropValue after the upload and written with SetDevicePropValue                              | libfuji `fuji_process_raf`; `lib/fujiptp.h` `PTP_DPC_FUJI_RawConvProfile`                                                                          |
| Start conversion             | device property `0xD183` set to UINT16 `1`; `0` is a draft, which an X100VI (firmware 1.31) developed at 3888 × 2592 for every L 3:2 job | libfuji `fuji_process_raf` ("Set to 1 to get full resolution JPEGs"; it sends 0); fujicli `fujicore/src/features/render/manager.rs` sends `!draft` |
| Result                       | a new object handle in GetObjectHandles(`0xFFFFFFFF`, 0, 0), downloaded with GetObject, then DeleteObject                                | libfuji `fuji_process_raf`                                                                                                                         |
| Mode check                   | DeviceInfo lists `0xD183` and `0xD185`                                                                                                   | libfuji reads USB mode `0xD16E` = 6 for RAW CONV.                                                                                                  |
| Profile layout               | [D185 reads and writes](#d185-reads-and-writes) use a fixed table offset and a direction-dependent count                                 | libfuji `fp/src/d185.c` `fp_parse_d185`, `fp_create_d185`                                                                                          |
| Property order and encodings | `Field` and `Settings::words` in `src/profile.rs`                                                                                        | libfuji `fp/src/d185.c` `enum D185Props`, `fp/src/fp.h`, `fp/src/data.c`                                                                           |

libgphoto2 `camlibs/ptp2/ptp.h` independently names `0xD184` IOPCode and
`0xD186`/`0xD187` TetherRawConditionCode/CompatibilityCode beside them.
libfuji is MIT-licensed, by Daniel Cook (petabyt), commit
`7a421a7690e271326c0c1cae0755dcba0f8b94a5`. Its results come from black-box
reversing.

Confirmed on an X100VI (firmware 1.31), from the output MakerNotes:

- Film codes 18 ETERNA BLEACH BYPASS, 19 NOSTALGIC Neg. and 20 REALA ACE
  (libfuji's guesses) give FilmMode `0x900`, `0xa00` and `0xb00`.
- COLOR CHROME FX BLUE (word 24) is 1 OFF, 2 WEAK, 3 STRONG, like COLOR
  CHROME EFFECT (word 9): the camera's own as-shot profiles carry 1, 2 and 3
  for RAFs whose MakerNote `0x104e` reads 0, 32 and 64, and 1 and 2 sent
  converted as OFF and WEAK.
- Adobe RGB code 3 is ignored: the output is sRGB (Exif ColorSpace 1), and
  its pixels differ from the sRGB job's no more than two identical jobs do.
- MONOCHROMATIC COLOR at step × 10 tints in proportion up to ±9, and the
  MakerNote records the step as BWAdjustment `0x1049` and BWMagentaGreen
  `0x104b` (int8). Positive magenta/green is green: +90 records `0x104b` = 9
  and tints green.
- White-balance shifts (words 12 and 13) are plain menu steps, -9 to 9: the
  camera's own as-shot profiles carry a RAF shot at R+1 B-4 as 1 and -4, and
  it left the output unchanged for shifts sent as tenths (40 and 90; MakerNote
  `0x100a` read 0, 0).

Not yet confirmed on a camera:

- SMOOTH SKIN EFFECT as word 23 with 1 OFF, 2 WEAK, 3 STRONG
  (`smooth_skin`). The X100VI's as-shot profiles carry 1 in word 23 for
  RAFs shot with it OFF; WEAK and STRONG follow word 24's encoding.

- Adobe RGB code 2 ("Adobe sRGB", `ADOBE_RGB_CODE2`), marked unsure in
  libfuji. The manifest's Exif ColorSpace (`0xa001`) shows whether the camera
  honored it. A code it refuses is recorded as `unsupported` without
  converting.
- That `0xD183` = 1 gives the profile's image size. The manifest's frame
  size shows it.
- That USB CARD READER is PTP, not USB mass storage, on each body.
- Whether a loaded RAF converts more than once. `--upload-each` is the
  fallback if the second job on a RAF produces no image.

## Import a portable camera recipe

`look::Source::read` takes bytes and an explicit source format. It uses
[`photo-metadata`](../photo-metadata/README.md) for JPEG, RAF, HEIF and TIFF,
the [XRFC converter](XRAW_RECIPE.md) for FP1/FP2/FP3, and
[`fuji-ptp`](../fuji-ptp/SETTINGS.md) for a FujiKit look, portable SDK recipe
or a single X100F, X-T3, X-T5 or X100VI backup slot. Look and slot numbers start at 1.
For an X-E5 film simulation dial position, use `Source::Xe5Dial` or
`recipe_file xe5-dial FILE POSITION` with a position from 1 to 3. The dial
uses its own [native file layout](../fuji-ptp/XE5_DIAL.md).
Use `Source::LegacyBackup` or `recipe_file legacy FILE SLOT` for X100F and X-T3.
The X-T3 and X-T5 imports check their respective sample checksum rules. For investigating
other X-T5 files, use the read-only inspector directly. X100VI currently
requires the 1.31 layout. Neither route authorizes restoring the source file.

```rust
use fujimod_raw_conversion::look::Source;
let imported = Source::Photo.read(photo_bytes)?;
let fields_to_review = imported.unresolved();
let preview = imported.known();
let recipe = imported.into_recipe()?;
let portable_json = recipe.to_json()?;
```

`into_recipe` refuses empty results and unresolved controls. The application can
instead select fields from `known()` after reviewing the report. A monochrome
profile, for example, may still record color controls. Those values appear
as inactive in the report. A missing prerequisite remains undecided until
the destination is known. Explicit portable requests always retain every
setting for [destination review](../fuji-ptp/REVIEW.md). Keep the source file
to preserve any metadata or advice outside the portable recipe.

The `recipe_file` example accepts `photo FILE`, `fp1 FILE`, `fp2 FILE`,
`fp3 FILE`, `fujikit FILE LOOK`, `portable FILE`, `x100vi FILE FIRMWARE SLOT`
and `xt5 FILE SLOT`. It reads up to 256 MiB for photos and 1 MiB for other
files. Diagnostics go to stderr. Use `--accept-partial` before the format
only after reviewing omissions. Use `--raw-settings` to convert the resulting
portable fields to a D185 settings object. RAW-only source controls such as
exposure bias are outside that conversion. To keep those controls when
developing a RAF, use `xraw::parse(...).into_settings()` directly.

See [MakerNote mappings](MAKERNOTES.md) for exact tags and limitations.

## Recipe and X RAW Studio adapters

To edit an existing FP1, FP2 or FP3 profile, see [X RAW Studio templates](XRAW_TEMPLATE.md).

The library exposes `recipe::to_settings` for portable SDK recipes and
`recipe::from_snapshot` for saved custom slots. The result is the same typed
`profile::Settings` used by conversion jobs; `Settings::words` validates values
before `Profile::patch` changes the camera-supplied D185 buffer. Image sizes
cover L/M/S at 3:2, 16:9 and 1:1. FINE+RAW and NORMAL+RAW slot quality select the
corresponding JPEG output quality; RAW-only slots require an explicit output
quality instead of silently choosing one. Recipe names are descriptive metadata,
not output file names or slot rename commands.

`xraw::parse(xml, Format::Fp1/Fp2/Fp3)` imports X RAW Studio's XRFC XML vocabulary
(version 1.10, 1.11 or 1.12). Pass the file format explicitly because FP2 and FP3
can share an XML version. It reads the profile's body and label, translates the
supported controls and lists unsupported active fields. `Imported::into_settings`
refuses to discard those fields. Empty controls and `RejectedValue` are not
applied; serial numbers and source file names are not retained. The parser
limits input to 1 MiB, rejects DTDs and duplicate controls, and does not load
external entities. Importing a profile does not establish that its settings
exist on the connected camera: the camera-reported D185 layout still determines
which fields can be patched.

`recipe::from_metadata` accepts `fujimod_photo_metadata::Metadata` and an explicit
MakerNote mapping for the caller's camera. It reports undecodable mapped tags.
MakerNote enum numbers are deliberately separate from PTP property codes; an
unrecognized value is never substituted with another film simulation.

The XRFC vocabulary and size codes follow the public MIT-licensed
[libfuji profile parser and tables](https://github.com/petabyt/libfuji/tree/master/fp/src)
(copyright 2025 Daniel C). This importer is an independent Rust implementation;
its tests use synthetic XML and do not embed source profile files or camera
identifiers. In particular, it does not reproduce libfuji's fallback of
Nostalgic Negative to Classic Chrome.

`recipe::from_fujifilm_metadata` supplies a documented mapping for film mode,
sharpness, saturation, white balance and highlight/shadow tones. It handles the
separate Saturation encodings for monochrome and ACROS filters. Its tag facts
follow the public [ExifTool Fujifilm tag documentation](https://exiftool.org/TagNames/FujiFilm.html);
this independently written adapter includes no ExifTool implementation code.
Absent values remain absent and unrecognized mapped values are reported.

Use `Source::PhotoWithOptions` for a known white-balance shift encoding.
The default photo reader leaves the pair unresolved. For example, a file with
the documented twenty-units-per-step encoding can be read with
`recipe_file --wb-shift-scale times20 photo PHOTO.JPG`. See the
[MakerNote evidence and fixture tests](MAKERNOTES.md).

## D185 reads and writes

The first cell is at byte `0x1fd`. The SDK uses libfuji field numbers starting
one cell later at `0x201`, so Film Simulation is field 7 at `0x21d`.
`Profile::count()` reports the header value. Use `get` to check for a field
because an echoed host count can exceed the number of words actually returned.
`patch` preserves the original header and opaque words.

`Profile::for_write` builds the 629-byte form for the matching IOP code,
length and count below. Both development APIs use the initial form after a
fresh upload and the edit form after an accepted profile write. This is an
SDK policy based on the observed captures. Cell 29 has no established
universal meaning. The additional cells never grant new settings to a short
camera profile.

| IOP code | Camera bytes / count | Source                           | Initial extension cells | Edit extension cells |
| -------- | -------------------- | -------------------------------- | ----------------------- | -------------------- |
| FF129506 | 601 / 23             | X-H1                             | 0 0 1 0 0 2 1           | same                 |
| FF129504 | 601 / 23             | libfuji sample, body unconfirmed | seven zeros             | same                 |
| FF159502 | 605 / 24             | X-T30 2.01                       | 0 1 0 0 2 1             | six zeros            |
| FF159503 | 621 / 28             | X-Pro3                           | two zeros               | same                 |
| FF189504 | 625 / 29             | X-T50                            | 1                       | 0                    |

Other layouts keep the camera's length and header. The expanded form sets
the header count to 29 and the IOP string length to 9. A post-write read
can return the original length with the host count. A changed IOP code or
unexpected shape stops conversion. Interactive development also requires
every requested field to match before it starts rendering. The batch runner
records adjusted defaults and skips jobs with adjusted explicit fields.

The offsets and extension values follow the
[conversion profile reference](https://github.com/zgrimz/fujifilm-ptp-reference/blob/d78c79b7558169bace8cace483daf6975eb148aa/docs/06-conversion-profile.md)
and [X-T50 and X-T30 editor walks](https://github.com/zgrimz/fujifilm-ptp-reference/blob/d78c79b7558169bace8cace483daf6975eb148aa/captures/x-rawstudio-editor-walk-xt50-xt30.md)
by zgrimz and contributors (CC BY 4.0). The table summarizes the observations
using the SDK's field numbers and pass selection. To compare complete host
writes with the three [libfuji capture pairs](https://github.com/petabyt/libfuji/tree/a3bd237ae3fbb76272e5e08887defabd4d6aefdc/fp/d185),
point this test at that revision's directory.

```sh
LIBFUJI_D185="$LIBFUJI/fp/d185" cargo test -p fujimod-raw-conversion --test profile_forms -- --ignored
```
