# Graphics and title metrics (located/inferred evidence, offline)

- Graphics register base: `0x301D0000`. A status wait observes bit `0x800` at
  `0x301D0014`.
- `verify_xa3_graphics_resources.py` simulates metadata allocation and upload
  and observes four resource groups. A 96 x 480 mask is 46080 bytes; 11
  rotation slots of 8192 bytes are initialized. Width/format probes show the
  firmware allocates by its own rules (e.g. width 720, format 1 → 46080 bytes
  and equal row stride; width 769, format 1 → 53760 allocated vs 49920 row
  bytes; width 720, format 4 → 176640 allocated vs 172800 row bytes).
- OpenVG constants observed in the contour path: `VG_MASKING = 0x1130`,
  `VG_SCISSORING = 0x1131`, fill mask `0x1501`. Supported contour segment
  types are 0, 2, 4 and 10.
- `verify_xa3_mask_clip.py` reproduces rectangle clipping (e.g. `(142,438,344,38)`
  → `(142,485,438,475)` in the modeled coordinate frame; an off-screen
  rectangle yields no intersection). It substitutes the mask backend, so no
  actual clipping is performed by a device.
- `verify_xa3_title_width.py` reconstructs glyph outlines and font widths from
  ND1 font banks. Resource `0x013B` is the shooting-menu title. At font
  parameter 30 the stock title is 120 px wide and a custom "my shooting menu"
  title is 180 px; three repeats measure 540 px and are clamped to 342 px by
  dropping the font parameter to 19. Draw origin is `(142, 6)` in the
  reconstructed frame.

**Boundary:** outline coordinates are transformed graphics data, not screen
pixels. The custom title's final layer placement, pixel correctness and real
LCD appearance are unverified. Do not promote these results to `measured`
evidence without physical display confirmation.
