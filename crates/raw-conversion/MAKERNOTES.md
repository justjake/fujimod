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

| MakerNote tags           | Portable result and checks                                                                                                                                                                                                                                                                                                                                       |
| ------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `1002`                   | Auto 0, white-priority Auto 1 and ambience-priority Auto 2 are distinct. Custom presets depend on camera-local calibration and remain unresolved.                                                                                                                                                                                                                |
| `1005`, with `1002=0FF0` | Kelvin 2500–10000 in increments of 10. Missing/invalid temperature leaves the Kelvin WB selection unresolved; no 5600 K default.                                                                                                                                                                                                                                 |
| `100A`                   | Exactly two signed little-endian 32-bit values, red then blue, in the documented modern scale of 20 per step. Both must divide exactly by 20 and yield −9…9. Older/ambiguous nonmultiples remain unresolved.                                                                                                                                                     |
| `100E`                   | High ISO NR −4…4 through its documented nonmonotonic table. The older `100B` Low/Normal labels do not establish exact menu positions and remain unresolved.                                                                                                                                                                                                      |
| `100F`                   | Clarity −5…5, exact multiples of 1000; no truncation.                                                                                                                                                                                                                                                                                                            |
| `1045`                   | Lens Modulation Optimizer 0/1 → OFF/ON.                                                                                                                                                                                                                                                                                                                          |
| `1048`, `104E`           | Color Chrome / FX Blue 0/32/64 → OFF/WEAK/STRONG.                                                                                                                                                                                                                                                                                                                |
| `104A`                   | Smooth Skin 0/32/64 → OFF/WEAK/STRONG, documented by FujiSync's X-H2 reader.                                                                                                                                                                                                                                                                                     |
| `1047`, `104C`           | Grain strength 32/64 combines with size 16/32 into WEAK/STRONG SMALL/LARGE. Active grain with absent, zero or invalid size is unresolved. Strength 0 is OFF (any supplied size must still be recognized). Documented combined strengths 16/48 are WEAK/STRONG SMALL and must not conflict with a supplied size.                                                  |
| `1049`, `104B`           | Single signed-byte monochrome WC/MG values −18…18; unsigned byte storage is interpreted as two's complement. Extracted only with known monochrome/ACROS film. Positive WC means warm; positive MG means green.                                                                                                                                                   |
| `1402`, `1403`, `140B`   | Manual setting 1 uses DevelopmentDynamicRange `1403`; Auto setting 0 stays AUTO; rendered AutoDynamicRange `140B` is not a selector. Only manual 100/200/400 are portable. Direct setting `0100`/`0201` gives 100/400. The summary `1400` is consumed only if consistent; “Wide” alone is never guessed to be 200 or 400.                                        |
| `1443`, `1445`           | Priority mode 0 stays AUTO; fixed mode 1 plus fixed value 1/2 → WEAK/STRONG. Rendered auto levels and inactive fixed levels do not override the selector. Priority suppresses independent DR, highlight and shadow settings. AUTO is preserved in the portable recipe; `to_settings` explicitly rejects it because its RAW conversion types do not support AUTO. |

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
