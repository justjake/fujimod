# Settings SDK

`settings` reads live properties and C1–C7 through body/firmware capability maps.
`recipe` represents choices, integer values and exact half steps independently
of wire encoding. Partial recipe diffs leave omitted settings unchanged.

`Capabilities::documented` includes X100VI 1.31/1.32 and X-T5 4.00 protocol
profiles. They start read-only. These maps represent public protocol evidence;
this SDK has not been tested on physical cameras. Applications qualify their
body/firmware and set `qualification` to their evidence reference before writes.
Additional bodies use explicit maps, widths, semantic values, dependency order
and prerequisites; unknown bodies never inherit a nearby body's map.

Read a snapshot, persist the recovery data, inspect `plan`, and explicitly create
`WritePermit` before `apply`. Apply rechecks camera identity, USB mode and all
snapshot properties, writes in dependency order and reads each value back.
Failures attempt reverse-order recovery of every attempted property, including
the failing one, and report individual recovery errors. This is best-effort
recovery, not an atomic transaction. Some gated properties cannot be restored
until their gate is changed. Strict readback may reject camera normalization
(for example grain OFF reading back as OFF-LARGE); this is reported as failure.
Slot selection is itself a verified PTP write, including during snapshot reads.
The edit cursor stays on the requested slot.

`backup::download` obtains native settings object zero using GetObjectInfo and
GetObject, checks format and declared size, and parses the backup header.
Bytes stay binary, separate from recipe JSON. Files can contain private camera
identity, network names and pairing data; applications choose their storage.
`restore` uploads a 1076-byte vendor ObjectInfo followed by the whole file.
It requires an explicit qualification and a permit bound to exact file bytes and
camera identity. The application supplies the documented fresh power-on session
and reconnects after power cycling to verify persistence. Successful upload only
means the camera accepted the transfer.

File parsing retains unknown payload bytes. Editing is limited to X100VI 1.31,
70,524-byte files and a small qualified set of single-byte look fields. Other
layouts remain readable but uneditable. Incremental checksum validation is
relative to the trusted original: it preserves the checksum high half and adds
only covered-byte deltas to its low half. It does not claim an independently
known body-specific checksum constant. No global, name, or speculative offsets
are writable. Unit tests use synthetic files, never camera captures.

## Public sources and attribution

Protocol facts and field encodings were independently implemented from:

- [FujiKit protocol](https://github.com/maam00/fujikit/blob/main/docs/FUJIFILM-PROTOCOL.md),
  sections 2 and 4, and [settings map](https://github.com/maam00/fujikit/blob/main/docs/SETTINGS-FILE-MAP.md)
  (MIT, copyright 2026 Dial In contributors).
- [omarchy-fujifilm-recipes deploy.rs](https://github.com/ctl0v0/omarchy-fujifilm-recipes/blob/main/src/deploy.rs)
  (MIT), consulted for deployment ordering and rollback behavior.
- This repository's `crates/raw-conversion/src/chart_slot.rs`, for verified
  write/readback and raw property preservation patterns.

FujiKit distinguishes hardware observations from hypotheses and cited sources;
this implementation does not promote those distinctions into hardware support
claims. No AGPL implementation or unlicensed source was used.
