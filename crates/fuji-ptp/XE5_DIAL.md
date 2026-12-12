# X-E5 FS dial backups

`backup::xe5::Inspector` reads FS1–FS3 from an exact 70,524-byte `X-E5`
settings file. The film simulation dial positions are separate from C1–C7.
The source records the model and file length but no firmware version.

The numeric facts come from [grawji fs_recipe.py at
7cd98fe46b48ee0112b784b12019fbfd78a77838](https://github.com/p5k369/grawji/blob/7cd98fe46b48ee0112b784b12019fbfd78a77838/src/grawji/camera/fs_recipe.py).
That GPLv3 source reports controlled hardware differences for the film codes,
monochrome toning and checksum delta. This module independently implements the
published numeric facts. DR400
is present in its table, while its measurement comment specifically names
Auto, DR100 and DR200. No device tests were performed for this SDK module.
The [X-E5 manual](https://app.fujifilm-dsc.com/en/manual/x-e5/menu_shooting/image_quality_setting/)
supplies the Kelvin range and 10 K increments.

`slot(1..=3)` returns every mapped field with byte offsets, raw bytes and an
optional semantic value. `inspect_look(slot)` returns a portable `NativeLook`
with unknown codes in `unresolved`. Known inactive monochrome toning, Kelvin,
and color fields are omitted; all remain available in the raw slot readout.
Unknown film/WB selectors leave dependent interpretations unresolved.

The map covers film, dynamic range, WB mode/Kelvin/shifts, noise reduction,
clarity, monochrome toning, color, sharpness, half-step highlight/shadow,
color chrome/blue, grain strength/size and smooth skin. Numeric domains are
checked before encoding: color/sharpness/NR ±4, clarity ±5, monochrome ±18,
WB shifts ±9, highlight/shadow −2 through +4 in half steps, Kelvin
2500–10000 in tens. Unsupported choices and fields are errors, never defaults.

`plan_recipe(slot, &recipe)` and `plan_recipes(&[(slot, recipe)])` return an
immutable `EditPlan`. Inspect `changes()`, `consequences()` and
`checksum_change()` before explicitly calling `apply(&original)`. Apply returns
a new in-memory `SettingsFile`. The caller can save it to a new file. Plans require the exact original bytes, preserve body identity and all
unmapped bytes, reject duplicate positions and validate dependencies against
the complete candidate. Recipe names are descriptive metadata. No FS name field is mapped. Film/WB changes are reported because they change which stored
values become active. No-op values are accepted. Edited unknown original
values are rejected. Grain OFF preserves its size byte, including an unknown
inactive size. No independent change or rounding is added to a recipe.

The source establishes a little-endian checksum word at `0x120` whose change
is the sum of changed content-byte differences, modulo 65536. Plans apply
that delta, including both bytes of Kelvin. The source does **not** establish
an absolute checksum formula or initial-validity test. A trusted original
backup is required because the inspector cannot detect a corrupt initial checksum. An unchanged checksum can accompany
an edit with zero net byte delta. The plan's changes remain the authoritative
diff. Debug output excludes file bytes and body identity.

Use the offline example to review edits. Add `--output edited.dat` to save
a new local file. For a qualified USB upload, use
[`RestoreRequest::Xe5Dial`](RESTORE.md) with the exact recovery download.

```sh
cargo run -p fujimod-fuji-ptp --example settings_file -- xe5-look camera.dat 1
cargo run -p fujimod-fuji-ptp --example settings_file -- xe5-plan camera.dat 1 recipe.json
```
