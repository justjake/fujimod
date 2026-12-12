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
until their gate is changed. Readback is exact except the explicitly documented grain OFF aliases 1/6/7.
Slot selection is itself a verified PTP write, including during snapshot reads.
The edit cursor stays on the requested slot.

`backup::download` obtains native settings object zero using GetObjectInfo and
GetObject, checks format and declared size, and parses the backup header.
Bytes stay binary, separate from recipe JSON. Files can contain private camera
identity, network names and pairing data; applications choose their storage.
`restore` uploads a 1076-byte vendor ObjectInfo followed by the whole file.
It is restricted to the documented X100VI 1.31 70,524-byte layout, requires a nonempty serial identity, an explicit qualification and a permit bound to exact file bytes and
camera identity. The application supplies the documented fresh power-on session
and reconnects after power cycling to verify persistence. Successful upload only
means the camera accepted the transfer.

File parsing retains unknown payload bytes. Editing is limited to X100VI 1.31,
70,524-byte files and qualified single-byte look, AF, shutter and setup fields. Other
layouts remain readable but uneditable. Incremental checksum validation is
relative to the trusted original: it preserves the checksum high half and adds
only covered-byte deltas to its low half. It does not claim an independently
known body-specific checksum constant. Global, name, and speculative offsets are not writable. AUTO ISO edits accept only the documented observed default/max/shutter encodings. Subject detection requires face/eye detection off. Unit tests use synthetic files, never camera captures.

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

`read_slot`, `rename_slot`, `copy_slot`, and `swap_slots` operate on named slot
snapshots. Names accept at most 14 printable ASCII characters and every rename
is read back. Copy/swap transfer the active recipe plus its name; inactive
remembered values stay at their destination. Failed transfers attempt restoration
of the prior active look and name and report recovery errors. Writes are restricted
to documented model/firmware identities with a nonempty camera serial; an arbitrary
qualification string cannot enable writes on an unknown body.

## Additional body reports and C0

The profile table also includes the reported X-H2 5.20, X-T5 4.20 and X-T30 II
2.04. The X-T30 II profile deliberately has no live/C0 codes and its write order
contains only the properties exercised in the contributor report. It supports
DR AUTO as 65535 and excludes film simulations outside that report. Its empty
DeviceInfo property list does not disqualify slot access: these commands have
been reported working despite it. Grain OFF writes use canonical 1 and accept
the documented OFF readbacks 1/6/7; remembered OFF size is not rewritten as 6/7.

`Target::Live` is the current shooting state commonly called C0. It never writes
the edit cursor. `Target::Slot(0)` is invalid. X-H2 5.20 has the documented 23
live property codes and all 14 white-balance choices; prerequisites still apply.

The GFX100RF measurement profile is read-only because the source provides no
firmware version. It has a separate film map (for example Monochrome = 4),
selects USB tether mode 5 for live reads and RAW conversion mode 6 for stored
slots, omits disputed color-space/image-format and unqualified clarity fields,
and does not treat a zero monochrome-axis value as writable. No string or permit
can enable its writes. The edit cursor does not select the camera's shooting slot.

These additions independently implement factual observations from
[ILFforever's tested bodies](https://github.com/ILFforever/fujifilm-ptp-recipes/blob/main/docs/tested-bodies.md)
and [current shooting state](https://github.com/ILFforever/fujifilm-ptp-recipes/blob/main/docs/current-shooting-state.md)
(CC BY 4.0; adapted into the capability maps here, with the boundaries above),
and [Junsudo's GFX100RF measurements](https://github.com/Junsudo/fuji-ptp-notes/blob/main/README.md)
(sections 4–9). The latter has no stated license: only protocol facts were
consulted; no implementation or prose was copied. FujiSync is the MIT-licensed
application linked by the ILFforever documentation; its reported app results are
attributed to those contributors, not presented as this SDK's hardware tests.

## Portable all-slot archives

`archive::capture` reads every custom slot into a versioned semantic archive.
`Archive::to_json` serializes names and typed values; it does not embed binary
camera data or executable operations. `Archive::from_json` checks the complete
C1–C7 set, exact model/firmware/serial identity, target property layout and wire
widths, qualified names and every semantic value. Unknown or opaque encodings
fail closed. Deserialization cannot create a write permit or supply operation
addresses: recorded addresses are compared with the caller's trusted capability
map and never used to issue commands.

`desired.diff(&recovery, &caps)` is the offline dry run. Persist the recovery
archive and review that diff before calling `archive::restore` with a separate
`WritePermit`. Restore authorizes before any PTP, rechecks all slots against the
recovery snapshot, then uses verified `copy_slot` operations. A failure attempts
reverse-order rollback of attempted slots and reports each recovery error. A
stale slot detected before its copy is not overwritten. Archive restoration has
the same active-look semantics as copy: inactive remembered controls remain at
the destination. The archive is specific to the original physical camera;
transferring a recipe between bodies is a separate semantic conversion.
