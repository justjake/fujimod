# Reviewed offline X100F and X-T3 backup edits

`backup::legacy` can plan edits to the published sample layouts for X100F
(5,660 bytes) and X-T3 (33,404 bytes). The existing header/model/size checks
remain mandatory. The source records no firmware version. These APIs create
a local candidate in memory. No device or file operations are performed.

The offline example previews a recipe patch. Append `--output edited.dat`
to save the result under a new name. Existing files are never overwritten.

```sh
cargo run -p fujimod-fuji-ptp --example settings_file -- legacy-plan xt3.dat 1 recipe.json
```

```rust,ignore
let inspector = backup::legacy::Inspector::new(&original)?;
let plan = inspector.plan_recipe(3, &recipe)?;
// Present plan.changes(), plan.consequences(), and plan.checksum_change().
// After the caller explicitly requests the reviewed result:
let edited = plan.apply(&original)?;
// The application chooses whether and where to save edited.bytes().
```

`plan_recipe(slot, &Recipe)` converts the recipe's settings into a grouped plan.
The recipe name is descriptive and never renames a bank implicitly.
`plan_edits(&[SlotEdit { slot, setting, value }])` can edit multiple slots in one
plan. `plan_with_names(edits, &[NameEdit { slot, name }])` adds explicit X-T3
name changes. Use C1–C7. Duplicate
settings or names in a group are rejected, even if their requested values agree.

Planning validates the entire group before returning anything applicable. It
rejects unsupported properties, values without an exact documented encoding,
and edited fields whose original code is unknown. Unrelated unknown fields are
left untouched. There is no rounding, clamping, nearest-Kelvin conversion,
unsupported-field omission, or partial success. Exact known no-ops are accepted.
The plan exposes its field/name differences, semantic consequences, and checksum
change; its private source and candidate bytes cannot be replaced or deserialized.
Debug formatting excludes the backup header/body identity.

The final grouped state determines dependencies. An actual Color change requires
a known color film in that slot; a group may select that film and change Color
in either input order. Kelvin changes require final Kelvin white balance.
Known no-ops on inactive stored values are allowed. Film and WB changes produce
explicit `Consequence` entries. Stored color/Kelvin bytes remain unchanged unless
edited, and the newly selected mode decides which values are active. WB-shift
storage is unmapped here: its bytes are preserved, but changing WB can select
other stored shifts. This is a file plan, not a reproduction of live camera
write side effects.

Supported values are the exact inverse of the inspector's verified mappings:
film choices per body, nine WB modes, DR Auto/100/200/400, the non-linear Color
lookup, integer Sharpness and NR, whole-step Highlight/Shadow, Grain OFF, and
X-T3 Color Chrome. Half-step tones are rejected. Strength-only WEAK/STRONG grain
cannot accept a portable size-bearing choice without discarding its size, so
those edits are rejected. Only Kelvin index 10 / 5000 K is established by this
reader: other temperatures and unknown original indices are rejected. X-T3
ETERNA is not accepted for X100F. No newer film simulation is inferred.

X-T3 names accept zero to fifteen printable ASCII bytes, with no silent
transliteration or truncation. Only the existing name and necessary new name/
terminator bytes are cleared; opaque trailing bytes beyond that span survive.
X100F name edits are unsupported. A name-only plan still validates the layout
and X-T3 checksum.

An X-T3 source must initially match the published checksum calculation. The
candidate adjusts the stored 16-bit checksum by the exact changed-byte delta
and then independently checks the candidate with the same published layout
rule. X100F has no established whole-file rule in this map, so no checksum
bytes are changed. Neither rule establishes authenticity or compatibility with
an unidentified firmware.

`EditPlan::apply(&source)` requires byte-for-byte equality with the original
file, including body identity, unknown bytes and checksum. A changed file is
rejected even if its model, size and checksum agree. Applying returns a new
`SettingsFile` without changing the original. No files are written by the
library. The application must use an explicit save action and its own path/
overwrite policy. An edited file will fail the original download receipt check.
For a qualified USB upload, pass the plan to [`RestoreRequest::LegacyBanks`](RESTORE.md)
on the exact recovery download.

The independently implemented mappings, X-T3
name span and checksum parameters are documented by
[grawji, pinned 7cd98fe46b48ee0112b784b12019fbfd78a77838](https://github.com/p5k369/grawji/blob/7cd98fe46b48ee0112b784b12019fbfd78a77838/src/grawji/camera/backup_recipe.py)
([GPL-3.0 source](https://github.com/p5k369/grawji/blob/7cd98fe46b48ee0112b784b12019fbfd78a77838/LICENSE)). The
[public protocol reference](https://github.com/zgrimz/fujifilm-ptp-reference/blob/d78c79b7558169bace8cace483daf6975eb148aa/docs/01-transport.md#settings-backup-and-restore)
(CC BY 4.0) distinguishes the reported X100F/X-T3 bodies from untested aliases
and discusses model-specific checksum evidence. This editor deliberately has
stricter value, source-file and atomic-plan checks than the upstream writer.

Synthetic tests cover signed mappings, atomic rejection, final-state dependencies,
no-ops, unknown-byte and identity preservation, stale-file refusal, name bounds
and padding, initial checksum rejection and candidate checksum consistency.
No hardware is involved.
