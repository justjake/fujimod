# Edit an X RAW Studio template

`xraw::apply_recipe(xml, format, &recipe)` converts portable settings and applies
only named controls to an existing FP1/FP2/FP3 XML profile.
`xraw::apply_settings(xml, format, &settings)` also accepts RAW-only controls.
Both return XML text without reading or writing files.

```rust,ignore
let edited = xraw::apply_recipe(&template, xraw::Format::Fp3, &recipe)?;
// The caller writes edited to a new file, then imports it in X RAW Studio.
```

The supplied template determines the device, label and application version.
Each edited property must already exist. Unknown properties, attributes,
comments, escaped text, dormant values and nested `RejectedValue` content are
preserved byte for byte. A comment or processing instruction inside an edited
value causes an error rather than being discarded. Output is reparsed and
requested settings are checked. Missing fields, duplicate properties,
invalid values and unsupported dependencies cause an error.
An empty override leaves the entire template unchanged. No default JPEG choice
is inserted into a template when output format was not requested.

Only verified XML tokens are emitted. The existing XML controls and custom WB
spellings `Custom1`, `Custom2`, `Custom3` follow
[libfuji's pinned lookup tables](https://github.com/petabyt/libfuji/blob/a3bd237/fp/src/data.c).
Import now accepts those three measured-WB slots as well. Selecting a slot does
not copy the camera's stored calibration. Known priority-WB wire codes do not
establish their XML spellings. Priority WB, HEIF, Reala ACE and Eterna Bleach
Bypass export return explicit errors until their XML tokens are evidenced.
No spellings are guessed from JSON names or display labels.

Unsupported fields remain visible on reimport. The output also preserves
the template’s identity fields. Review those fields before sharing the file.
