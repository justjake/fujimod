# Recipes from Fujifilm MakerNotes

`recipe::from_fujifilm_metadata` extracts semantic recipe values from parsed
photo metadata. Its existing `ExtractedRecipe { recipe, unmapped }` API is
unchanged. `unmapped` lists present recipe-related tags that could not be
represented exactly, sorted without duplicates. Unrelated MakerNotes (such as
image counters) are not unsupported recipe settings. Absence never creates a
default. The raw fields remain available in the input metadata for review.

MakerNote encodings differ from both PTP settings and RAW-profile words. The
adapter converts them to `Setting`/`Value` first; `to_settings` performs the
separate RAW-profile conversion. FilmMode `1401` and Saturation `1003` remain
separate tables. A recognized monochrome/ACROS Saturation value takes precedence
over FilmMode and is not also treated as a Color setting.

| MakerNote tags           | Portable result and checks                                                                                                                                                                                                                                                                                                                                                                                                       |
| ------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `1002`                   | Auto 0, white-priority Auto 1 and ambience-priority Auto 2 are distinct. Custom presets depend on camera-local calibration and remain unresolved.                                                                                                                                                                                                                                                                                |
| `1005`, with `1002=0FF0` | Kelvin 2500–10000 in increments of 10. Missing/invalid temperature leaves the Kelvin WB selection unresolved; no 5600 K default.                                                                                                                                                                                                                                                                                                 |
| `100A`                   | Exactly two signed little-endian 32-bit values, red then blue, in the documented modern scale of 20 per step. Scale is unresolved by default. `from_fujifilm_metadata_with_options` accepts an explicit `WbShiftScale` policy (Unknown, Direct, Times20, or Heuristic). Times20 requires exact divisibility and −9…9 results; Direct requires −9…9 raw integers. Heuristic is opt-in and never truncates mixed/fractional pairs. |
| `100E`                   | High ISO NR −4…4 through its documented nonmonotonic table. The older `100B` Low/Normal labels do not establish exact menu positions and remain unresolved.                                                                                                                                                                                                                                                                      |
| `100F`                   | Clarity −5…5, exact multiples of 1000; no truncation.                                                                                                                                                                                                                                                                                                                                                                            |
| `1045`                   | Lens Modulation Optimizer 0/1 → OFF/ON.                                                                                                                                                                                                                                                                                                                                                                                          |
| `1048`, `104E`           | Color Chrome / FX Blue 0/32/64 → OFF/WEAK/STRONG.                                                                                                                                                                                                                                                                                                                                                                                |
| `104A`                   | Smooth Skin 0/32/64 → OFF/WEAK/STRONG, documented by FujiSync's X-H2 reader.                                                                                                                                                                                                                                                                                                                                                     |
| `1047`, `104C`           | Grain strength 32/64 combines with size 16/32 into WEAK/STRONG SMALL/LARGE. Active grain with absent, zero or invalid size is unresolved. Strength 0 is OFF (any supplied size must still be recognized). Documented combined strengths 16/48 are WEAK/STRONG SMALL and must not conflict with a supplied size.                                                                                                                  |
| `1049`, `104B`           | Monochrome WC/MG values −18…18 use the first byte as signed even when the declared scalar type is BYTE/SBYTE/UNDEFINED, SHORT/SSHORT, or LONG/SLONG; count and storage width must match. Extracted only with known monochrome/ACROS film. Positive WC means warm; positive MG means green.                                                                                                                                       |
| `1402`, `1403`, `140B`   | Manual setting 1 uses DevelopmentDynamicRange `1403`; Auto setting 0 stays AUTO; rendered AutoDynamicRange `140B` is not a selector. Only manual 100/200/400 are portable. Direct setting `0100`/`0201` gives 100/400. The summary `1400` is consumed only if consistent; “Wide” alone is never guessed to be 200 or 400.                                                                                                        |
| `1443`, `1445`           | Priority mode 0 stays AUTO; fixed mode 1 plus fixed value 1/2 → WEAK/STRONG. Rendered auto levels and inactive fixed levels do not override the selector. Priority suppresses independent DR, highlight and shadow settings. AUTO is preserved in the portable recipe; `to_settings` explicitly rejects it because its RAW conversion types do not support AUTO.                                                                 |

Existing sharpness, color, film, white-balance modes and highlight/shadow mappings
remain intact. Unsupported WB variants, Kelvin outside the portable domain,
nonintegral scales, unrecognized grain combinations, HDR DR800 and legacy DR230
remain visible rather than being rounded, clamped or replaced with OFF/100.
Dormant temperature outside Kelvin mode and monochrome shifts on color films are
also unresolved rather than silently applied to an incompatible recipe.

Public source evidence, independently implemented without copying source code:

- [ExifTool WB modes and Saturation](https://github.com/exiftool/exiftool/blob/a0eb57a5eb9f043bd67530fec6efece88931bb64/lib/Image/ExifTool/FujiFilm.pm#L140-L200), [Kelvin, fine tune, NR and clarity](https://github.com/exiftool/exiftool/blob/a0eb57a5eb9f043bd67530fec6efece88931bb64/lib/Image/ExifTool/FujiFilm.pm#L211-L275).
- [ExifTool LMO, grain, chrome and signed monochrome values](https://github.com/exiftool/exiftool/blob/a0eb57a5eb9f043bd67530fec6efece88931bb64/lib/Image/ExifTool/FujiFilm.pm#L487-L553). Its grain table explicitly records the X-HF1 combined small-strength values; ordinary weak/strong values alone do not establish size across cameras.
- [ExifTool FilmMode and DR setting/development values](https://github.com/exiftool/exiftool/blob/a0eb57a5eb9f043bd67530fec6efece88931bb64/lib/Image/ExifTool/FujiFilm.pm#L726-L800), [DR priority selectors](https://github.com/exiftool/exiftool/blob/a0eb57a5eb9f043bd67530fec6efece88931bb64/lib/Image/ExifTool/FujiFilm.pm#L855-L873).
- [FujiSync tag identification and X-H2 evidence note](https://github.com/ILFforever/FujiSync/blob/ec570e91c2713332480a28cd5765d7df26c8e4a9/app/src/main/java/com/ilfforever/fujisync/data/exif/FujiExifReader.kt#L15-L26), [smooth skin and signed-byte interpretation](https://github.com/ILFforever/FujiSync/blob/ec570e91c2713332480a28cd5765d7df26c8e4a9/app/src/main/java/com/ilfforever/fujisync/data/exif/FujiExifReader.kt#L108-L140), [fine-tune scale](https://github.com/ILFforever/FujiSync/blob/ec570e91c2713332480a28cd5765d7df26c8e4a9/app/src/main/java/com/ilfforever/fujisync/data/exif/FujiExifReader.kt#L217-L224), [grain combinations](https://github.com/ILFforever/FujiSync/blob/ec570e91c2713332480a28cd5765d7df26c8e4a9/app/src/main/java/com/ilfforever/fujisync/data/exif/FujiExifReader.kt#L286-L300).

The [public FinePix X100 JPEG](https://github.com/drewnoakes/metadata-extractor-images/blob/7b56b649039c57903bcd5cbe9846ab81eb518ec4/jpg/FujiFilm%20FinePix%20X100.jpg)
reports `100B=0100`, the legacy noise-reduction field’s not-applicable marker.
Ignore that marker and keep `100E=0`, the separate numeric setting.
Other ambiguous legacy values still require review.

Synthetic tests check exact semantic values through `to_settings`, little-endian
MakerNotes inside metadata marked big-endian, film/color distinctions, signed
monochrome shifts, grain combinations, DR context and explicit unresolved values.
No camera qualification or QR format changes are implied.

## Public reference conformance comparison

Compared against [zgrimz/fujifilm-ptp-reference chapter 10 at d78c79b](https://github.com/zgrimz/fujifilm-ptp-reference/blob/d78c79b7558169bace8cace483daf6975eb148aa/docs/10-jpeg-recipes.md),
its [22 semantic conformance cases](https://github.com/zgrimz/fujifilm-ptp-reference/blob/d78c79b7558169bace8cace483daf6975eb148aa/fixtures/conformance/jpeg-extractor.json),
and [JPEG fixture provenance](https://github.com/zgrimz/fujifilm-ptp-reference/blob/d78c79b7558169bace8cace483daf6975eb148aa/fixtures/jpeg/README.md).
The eight public JPEG envelopes were downloaded and SHA-256 checked against the
pinned synthetic/capture-derived manifests, then parsed by this SDK offline.
No fixture binaries or reference implementation are vendored here.

The four capture-derived envelopes reconstruct selected numeric metadata from
public X-T50 firmware 1.31 and X-T30 firmware 2.01 editor walks. They are not
original image pixels or independent camera measurements. Tests check recovered
film, manual DR, and explicitly scaled WB settings on all four; ACROS overrides,
priority-controlled tones, unknown legacy DR and missing data on the synthetic
four. The separate JSON comparison executes all 22 input cases and checks their
portable WB/DR-priority/grain/toning/unknown-field outcomes. It does not claim to
reproduce the reference's richer observation/status/JSON schema or parser tests.

Reproduce with the eight pinned `fixtures/jpeg/*.jpg` files in an explicit local
directory, plus `fixtures/conformance/jpeg-extractor.json` in that directory:

```sh
PUBLIC_JPEG_FIXTURES="$FIXTURE_DIRECTORY" cargo test -p fujimod-raw-conversion --test makernotes_public -- --ignored
```

Observed results and intentional boundaries:

- The capture-derived supported fields agree with the pinned values. X-T30
  transaction 546 has grain strength without size; it stays unresolved rather
  than becoming an invented SMALL setting. Custom WB observations remain
  unresolved because slot identity does not contain measured calibration.
- Default extraction now leaves WB fine tune unresolved, including `[0,0]`.
  A body/model string is not a universal scale discriminator. Proven capture
  context can explicitly select Times20: `[60,-40]` becomes `[3,-2]`. Direct
  policy recovers the synthetic `[-2,5]`; mixed `[9,180]`, fractional `[21,0]`
  and out-of-range pairs are never rounded or silently reinterpreted.
- Default options and the default extraction API have the same behavior. The
  default JPEG look-import workflow therefore retains an unmapped WB tag until
  the caller chooses policy. Existing complete, explicitly scaled values remain
  recoverable without a camera connection.
- Missing or unrecognized Saturation cannot establish an active color FilmMode;
  the film remains unmapped. Recognized monochrome/ACROS/sepia overrides keep
  their existing EXIF-specific meaning, distinct from PTP film codes.
- The signed-byte override now also handles larger declared scalar storage,
  matching the published interpretation without dividing toning values by 20.
- DR Auto remains AUTO, priority Auto remains AUTO, and priority-controlled DR
  and tones remain absent from independent recipe intent. No applied percentage
  or automatic strength is substituted as a user-selected fixed choice.
- Unlike the reference's observations, this portable recipe omits Kelvin WB
  without a qualified temperature and custom calibration slots; their tags stay
  unmapped. This is deliberate incomplete-intent reporting, not a decoder default.
