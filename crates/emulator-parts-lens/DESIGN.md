# One X-mount lens

Every X-mount body mounts the same emulated lens part, described in one
format. Any body can mount any described lens. Per-processor code is only the
connector that carries the lens link: the EXR II serial controller, the XP4
lens SPI and the XP5 PL022.

## The part

`x_mount` holds the single lens model. It replaces the EXR II bounded link
(`x_mount_link`, `x_mount_lens`) and the XP4/XP5 model (`x_mount_model`).

- Framing: the X-mount link both used: 4-byte header and acknowledgment
  frames with the 5-bit check, replies queued for the next exchange, and a
  128-byte bulk read after an identification (0x14) or extended record (0x96)
  reply.
- Families: sync, parameters, identification, extended record, status,
  detail status, aperture ring, focus ring, focus position and drive, aperture
  drive, state requests, control20 writes and read-only catalogs (0xc0). A
  family the description does not answer refuses; there is no default
  payload.
- Power, ready line and timing (startup, busy, operation ticks) as one model.
- Motion: focus and aperture moves advance with board time.
- Checkpoints hold the whole lens state.

## The aperture ring

The ring is part state, one implementation for every body:

- A description lists the lens's ring stops in order, widest first; the wire
  value is 0 for A, then 1 for the first stop and one per stop after it.
- Moving the ring to a new stop sets status bit 0x10 until the body reads the
  ring (family 0x30), which returns the stop.
- A body's `aperture_ring` control has the X-mount third-stop scale (A, 1,
  1.1, 1.2, 1.4 … 22) as its positions, the same on every body. The control
  sends the f-number; the mounted lens turns it into its own stop. A stop the
  lens does not have refuses, as a real ring cannot reach it.
- The lens's `LensApertureRing` capability is reachable from the session node
  that hosts the lens, whatever processor that is.

## The description

One versioned JSON format, with its schema in `catalog/schemas`:

- identity: the 128-byte identification record, either a file or the fields
  that build it (model, codes, focal range, f-numbers, stabilizer, ring);
- the extended record, status and detail status words;
- ring stops; focus and aperture axes; closest focus;
- read-only catalogs (selector, attributes, data file);
- declared replies for families the lens answers with a fixed payload, and
  the families that start a lens operation;
- timing.

Binary records are separate files referenced by path, zstd-compressed.

## Choosing a lens

Lens parts in `catalog/parts/<id>/` carry descriptions. A body names its
default lens part; a run may mount any lens part id or a description file
instead, or an empty mount. The selection is the same request field on every
processor.
