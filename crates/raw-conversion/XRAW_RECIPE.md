# X RAW Studio to camera recipes

`xraw::Imported::recipe()` returns `RecipeReport { recipe, issues }`. The recipe
contains exact semantic values and the XML profile label. Each issue contains a
field, its value and a typed reason: `UnsupportedXml`, `RawOnly`,
`MissingGrainSize`, `MissingDependency`, or `Unrepresentable`. Review issues before using the partial
recipe. Camera capabilities and dependent settings must still be checked by the
caller against the destination camera.

The bridge uses the canonical spellings in `fuji-ptp/src/settings.rs` and reverses
`raw-conversion/src/recipe.rs::to_settings`. It translates semantic values, not
PTP codes. All Settings fields are accounted for. Exact half steps are retained;
quarter steps, nonfinite values and half-step integer overflow are reported,
never rounded. Grain enabled without an explicit size is incomplete; size alone
or size with OFF cannot be represented by the combined portable grain setting.
As-shot white balance and exposure bias are RAW-only. Remembered Kelvin values
are inactive unless white balance explicitly selects Temperature; Temperature
without a nonzero Kelvin value reports a missing dependency. The RAW profile's ambiguous
Adobe RGB codes have no supported canonical camera mapping, so are reported.

Original unrecognized XML controls retain their names and text in the report.
Recognized inactive RAW controls are retained in `Imported::raw_only`; they do
not prevent `into_settings()` from producing a RAW job. Serial/source metadata
remain excluded. Explicit zero monochrome adjustments are preserved on monochrome films;
dormant zero adjustments on color films are reported as RAW-only so RAW job
validation remains unchanged. XML inputs
that the existing parser rejects still fail parsing rather than acquire guessed
meanings. No hardware commands or additional dependencies are involved.

Public protocol context: [FujiKit custom-slot setting table](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/docs/FUJIFILM-PROTOCOL.md#23-custom-slot-properties-c1c7)
(MIT project), including half-step highlight/shadow and compound grain values.
The existing local XML parser defines accepted X RAW Studio spellings; this
bridge introduces no new XML enum aliases. Synthetic tests cover exact semantic
round trips, unknown controls, metadata exclusion, fractional values and missing
or dormant grain size. These checks establish conversion behavior, not camera
support for every extracted value.

The [libfuji file type table](https://github.com/petabyt/libfuji/blob/a3bd237ae3fbb76272e5e08887defabd4d6aefdc/fp/src/data.c#L155-L160)
maps XRFC `FileType` values `JPG`, `TIF` and `TIF_16BIT` to JPEG, 8-bit TIFF
and 16-bit TIFF. `into_settings()` retains the output type for RAW conversion.
A portable recipe reports it as `RawOnly`. Other XML tokens stay unresolved.
