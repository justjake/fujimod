# X100VI native recipe edit review

`SettingsFile::plan_recipe("1.31", slot, &recipe)` converts a partial portable
recipe into a `RecipePlan` for the existing X100VI 70,524-byte layout. Slots
are C1–C7. Review `edits()`, `changes()` and `dependencies()` before calling
`apply(&original)` to produce a new in-memory file. Application requires the
exact original bytes. It performs no I/O or camera authorization.

Preview a C1 edit without connecting a camera. Add `--output edited.dat` to
save a separate file. For a USB upload, use the plan with
[`RestoreRequest::X100viRecipe`](RESTORE.md) on the current download.

```sh
cargo run -p fujimod-fuji-ptp --example settings_file -- x100vi-plan 1.31 camera.dat 1 recipe.json
```

Supported settings are sharpness (−4…+4), highlight/shadow (−2…+4 in half
steps), color chrome and blue (OFF/WEAK/STRONG), grain (OFF or strength and
size), color space (SRGB/ADOBE_RGB), and smooth skin (OFF/WEAK only). Recipe
names are metadata and do not rename slots. Every unsupported setting or value
rejects the complete plan, including unsupported no-op requests.

Highlight/shadow require known D-Range Priority OFF. Color chrome fields
require a known color film. These conditions appear as typed dependencies;
the planner never changes a selector implicitly. Unknown or inactive original
values reject requested edits. Grain OFF leaves the size byte untouched, even
if its inactive value is unknown. Enabling grain requires a known original
size. Known no-ops produce no edits. Unrelated opaque bytes are preserved.

The planner uses the existing `FileEdit` editor and checksum adjustment.
Readable film, WB, Kelvin, DR, color and clarity mappings do not become
editable merely because they can be decoded. The plan introduces no new
native writable field or restore qualification. Checksum consistency remains
relative to a trusted original, not an independent authenticity check.

Evidence is the MIT-licensed [FujiKit verified map at
becd89398116602c0a6151a02d1cdb528f758c91](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/docs/SETTINGS-FILE-MAP.md),
sections 2.1 and 2.2, and its [protocol sections 4.3–4.6](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/docs/FUJIFILM-PROTOCOL.md).
The smooth-skin row in section 2.2 specifically verifies codes 0/1; its
section 2.1 hypothesis row does not justify code 2. The semantic types and
encodings match the SDK's bounded native look inspector. Synthetic tests
cover dependencies, grouped edits, opaque bytes, checksum preservation,
unsupported values, stale sources and the exact qualification boundary.
