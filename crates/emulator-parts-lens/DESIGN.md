# One X-mount lens

Every X-mount body mounts the same emulated lens, described in one format.
Any body can mount any lens. Per-processor code is only the connector that
carries the lens link: the EXR II serial controller, the XP4 lens SPI and the
XP5 PL022.

## The part

`x_mount` holds the shared lens model.

- Framing: 4-byte header and acknowledgment
  frames with the 5-bit check, replies queued for the next exchange, and a
  128-byte bulk read after an identification (0x14) or extended record (0x96)
  reply.
- Families: sync, parameters, identification, extended record, status,
  detail status, aperture ring, focus ring, focus position and drive,
  aperture drive, state requests, control20 writes and read-only catalogs
  (0xc0), plus the description's declared replies.
- A request the lens does not model and the description does not declare
  refuses and names the request. In discovery mode it answers zero and is
  logged, as discovery mode treats other unmodeled hardware.
- Power, detect contacts, the ready line and timing are one model.
- Focus and aperture moves advance with board time.
- Checkpoints hold the whole lens state: which lens is mounted, its ring
  stops and its motor positions.

## The aperture ring

- The ring's stops are derived from the lens's optics: A, then the nominal
  third stops from the widest to the smallest f-number. The wire value is 0
  for A and then the stop's index from 1. A lens without a ring has none.
- Moving the ring sets status bit 0x10 until the body reads the ring
  (family 0x30), which returns the stop.
- Every X-mount body has the same `aperture_ring` control: A and the full
  X-mount third-stop scale, 1 to 22. The control sends the f-number and the
  mounted lens turns it into its stop. A stop the lens does not have refuses.
- The ring is reachable from whichever session node hosts the lens.

## Planned ring controls

The focus ring joins the same path later. The zoom ring is out of scope.

## The description

A lens is a part in `catalog/parts/<id>/`: `part.json` holds the lens
description and its record files sit beside it, zstd-compressed. A custom
lens is the same folder passed by path.

```json
{
  "schema": 1,
  "id": "xf23mmf1.4-r-lens",
  "name": "XF23mmF1.4 R",
  "source": "captured",
  "optics": {
    "focal_mm": [23, 23],
    "widest_f": [1.4, 1.4],
    "smallest_f": 16,
    "aperture_ring": true,
    "stabilizer": false,
    "closest_focus_cm": 28,
    "defocus_circle_um": 0
  },
  "motion": {
    "focus": { "min": -28, "max": 782, "initial": -9, "units_per_ms": 10 },
    "aperture": { "min": 0, "max": 21, "initial": 0, "units_per_ms": 2 }
  },
  "link": {
    "parameters": 47105,
    "status": 1216,
    "detail_status": 20,
    "focus_ring": 65535,
    "replies": [{ "family": 35, "payload": 0 }],
    "operation_families": [97, 98]
  },
  "records": {
    "identification": "identification.bin.zst",
    "extended": null,
    "catalogs": [{ "selector": 6, "attributes": 0, "data": "catalog-6.bin.zst" }]
  },
  "electrical": { "sense_unpowered": [true, false, true] },
  "timing": { "startup_us": 20000, "busy_us": 20000, "operation_us": 1000 }
}
```

- `optics`: what the lens is; ring stops come from it.
- `motion`: focus and aperture motor ranges and speeds.
- `link`: fixed words the lens answers with.
- `records`: the bytes the body reads, as files.
- `electrical`: the detect contacts' unpowered levels.
- `timing`: microseconds, so a lens times the same on every body.

A captured lens (`"source": "captured"`) carries its real record files. An
invented lens (`"source": "invented"`) adds `identity` (model code, class
code, serial) and its record files are generated from `identity` and
`optics` as `*.generated.bin.zst`. One schema in `catalog/schemas` covers both.

## Choosing a lens

A body's catalog can name its default lens part. For an EXR II body, the
camera description's `lens` field accepts a path to a lens part directory or
to its description file, relative to the camera description.

Python's `Board.open_camera(..., lens=...)` uses the same lens path.

## Planned lens selection and changes

- Python: `Board.open_camera(..., lens=...)` takes a lens part name, a path
  to a lens folder, or `None` for an empty mount; omitted, the body's default.

- CLI: `--lens NAME`, `--lens PATH` or `--lens none`; omitted, the default.
  `fujimod-emulator lenses` lists the catalog's lenses.
- While running: `board.detach_lens()` drops the detect contacts and lens
  power; `board.attach_lens(NAME_OR_PATH)` mounts a lens, which the firmware
  then identifies. Both take effect at the next quantum.
- `board.lens_state()` reports the mounted lens, ring stop, focus position and
  aperture.

## Controls

FujiMod connects the physical-controls panel at the loader and again at REC
when the firmware's control configuration is available. The mounted lens's
capability supplies the aperture ring positions.

### Planned control updates

Attaching another lens updates its stops.
