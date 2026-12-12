# Settings SDK

`settings` reads live properties and custom slots through body/firmware capability maps.
`recipe` represents choices, integer values and exact half steps independently
of wire encoding. Partial recipe diffs leave omitted settings unchanged.

`Capabilities::documented` includes X100VI 1.31/1.32 and X-T5 4.00 protocol
profiles. They start read-only. These maps represent public protocol evidence;
this SDK has not been tested on physical cameras. Applications qualify their
body/firmware and set `qualification` to their evidence reference before writes.
Additional bodies use explicit maps, widths, semantic values, dependency order
and prerequisites; unknown bodies never inherit a nearby body's map.

Read a snapshot, persist the recovery data, inspect `plan`, and explicitly create
`WritePermit` before `apply`. Planning a film change includes reapplying known
active writable look fields, even when their values matched before the switch.
[Film selection can reset tone and color](https://github.com/Junsudo/fuji-ptp-notes/blob/main/README.md). Writes that would replace an opaque original
value or reset an opaque active field are refused before any camera operation.
Unknown unrelated values do not prevent recovery of known fields and are never
written as guessed encodings.

Apply rechecks camera identity, USB mode and all snapshot properties, writes in
dependency order and reads each value back. It then verifies the complete final
active state to detect side effects of later writes. Failures recover in forward
dependency order (film and gates before dependent values), then verify recovery.
The caller receives individual write and verification failures. Recovery is best
effort. Readback is exact except the explicitly
documented grain OFF aliases 1/6/7.

`ApplyFailure::mutation_attempted` distinguishes precondition/stale-state failures
from failures after a recipe/name write. Copy and archive restore never roll back
a destination rejected before its first write. Prior slots changed by the
transaction still receive recovery attempts. Slot selection is itself a
verified PTP write, including during snapshot reads. The edit cursor stays on
the requested slot.

## Native USB backup and restore

`backup::download` obtains native settings object zero using GetObjectInfo and
GetObject, checks format and declared size, and parses the backup header.
Bytes stay binary, separate from recipe JSON. Save `backup.file().bytes()` in
private storage because the file can include pairing and network settings.

For a reviewed replacement and a byte-level report after reconnect, use the
[three-session restore workflow](RESTORE.md). The underlying original-file
operations are also available directly.

1. Save the original file and serialize `Backup::receipt()` into trusted app
   storage. The SHA-256 receipt covers the full file and the PTP model, firmware
   and serial. Protect the receipt separately from imported files. Someone who
   can replace both can forge a matching pair.
2. Before restoring a saved original, download the current settings for
   recovery. Call `current.reopen_original(saved, &receipt)`. It checks the
   current camera, file identity, size and receipt. X100F and X-T3 also require
   the published file sizes. X-T3 requires its known checksum. X-T5, X-S20 and
   X-E5 use whole-file transfers without assuming a slot layout. X100VI
   requires the 1.31 layout described below.
3. Close the download session. After reviewing the exact candidate, create a
   `RestorePermit` and pass an explicit camera and firmware qualification.
   In a fresh power-on session call `restore` first. It checks the camera
   identity and USB mode, sends a 1,076-byte ObjectInfo and uploads the file.
   The SDK refuses reused sessions and sessions already used for other
   commands. When attaching to an OS session, the adapter must ensure that
   the session is fresh.
4. Camera acceptance confirms transfer. Power cycle, reconnect and download
   again to verify persistence. For X100VI edits, `verify_fields` compares
   the requested fields with the new download.

The [transport report](https://github.com/zgrimz/fujifilm-ptp-reference/blob/d78c79b7558169bace8cace483daf6975eb148aa/docs/01-transport.md#settings-backup-and-restore)
summarizes published round trips. See also [fujicli's body table](https://github.com/karaolidis/fujicli/blob/10fdc2120ec25dc73fa94676e226d92f23f3db73/README.md#L73-L101)
and [grawji's session handling](https://github.com/p5k369/grawji/blob/7cd98fe46b48ee0112b784b12019fbfd78a77838/src/grawji/camera/camera_backup.py#L309-L316).
These sources report body-level support. The application must qualify its
specific firmware before uploading. Tests use scripted cameras.

For **X100VI 1.31** only, `Backup::edit` can also create an upload candidate.
`reopen_trusted` compares an existing trusted file with the fresh download,
including the full header and checksum bias. This path supports 70,524-byte
files and qualified single-byte look, AF, shutter and setup fields. Incremental
checksum validation preserves the checksum high half and adds
only covered-byte deltas to its low half. It does not claim an independently
known body-specific checksum constant. Global, name, and speculative offsets are not writable. AUTO ISO edits accept only the documented observed default/max/shutter encodings. Subject detection requires face/eye detection off. Unit tests use synthetic files, never camera captures.

## Portable recipes and single-slot review

Use `Recipe::from_json` and `Recipe::to_json` for portable files. The parser
rejects duplicate keys, extra top-level fields, malformed setting types and
inputs larger than 1 MiB. A choice preserves its exact spelling. Numeric
highlight and shadow values use half steps, so −3 represents −1.5. An
automatic DR selection stays distinct from a fixed percentage.

```json
{
  "name": "Late light",
  "settings": {
    "FilmSimulation": { "Choice": "Classic Chrome" },
    "WhiteBalanceRed": { "Integer": 2 },
    "Highlight": { "HalfSteps": -3 }
  }
}
```

Use `SavedSlot::portable_recipe` to export active, decoded settings and a name.
A recovery archive also retains the original inactive or unknown values.
An unsupported target or unknown active value prevents export. To see how an
import would affect one slot, use [the review API](REVIEW.md).

## FujiKit JSON files

Use `fujikit::Document::from_json` and `to_json` for
[FujiKit files](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/Sources/FujiKit/Recipe.swift).
Read each recipe through `looks()`. Keep the document to preserve notes,
inactive Kelvin values and exposure suggestions in lists, day plans and
moment plans. Run `settings::plan` against a fresh snapshot before applying
a look. A file can name a film simulation or white balance unavailable on
a particular body. Importing a file never authorizes a camera write.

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

## X-S20 bank snapshots

Use [`Capabilities::xs20_bank_snapshot`](XS20.md) with the current DeviceInfo for
C1 to C4. The USB example’s `slot` command prints each advertised setting and
its original bytes. Reading a slot moves the edit cursor. No recipe writes are
enabled for this profile.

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

`archive::capture` reads every custom slot into a version 2 semantic archive.
`Archive::to_json` serializes names and typed values, plus `preserved` wire bytes
for unmapped values and noncanonical encodings (for example Grain OFF reading
as 6). This preserves exact read state without making those bytes writable.
`Archive::from_json` checks all slots through `caps.slots`, exact model/firmware/serial
identity, target property layout, numeric widths, PTP string bounds and every
semantic value. It accepts opaque read values; an unknown active value still
blocks a restore plan. Deserialization cannot create a write permit or supply
operation addresses: recorded addresses are compared with the caller's trusted
capability map and never used to issue commands.

Read boundaries differ from write qualification. The
[public X-H2 5.20 and X-T30 II 2.04 reports](https://github.com/ILFforever/fujifilm-ptp-recipes/blob/main/docs/tested-bodies.md)
(CC BY 4.0) document 25-character X-H2 names, an 18-character X-T30 II name read,
and X-H2 DR `65535` while DR Priority is active. Archives preserve those names
and the inactive sentinel without interpreting it as DR Auto. X-T30 II has its
own documented DR Auto mapping. Copy/restore may change known settings while
leaving an equal long name alone. Renaming still requires both the new and
recovery names to fit the qualified 14-character printable ASCII write limit.
Inactive unknown values are excluded only when a known dependency positively
proves them inactive; they are retained in the archive and stale-state checks.

`settings::discover_capability_keys` reads PTP strings at `0xD186` and `0xD187`
for X-H2 5.20, whose public report records `X-H2_0200` for both. It checks exact
camera identity and USB mode first, does not select a slot, and returns both
observations unchanged. A matching key does not grant write permission or
qualify another body/firmware. Other bodies refuse before any PTP operation
until their key properties have public evidence.

`desired.diff(&recovery, &caps)` is the offline dry run. Persist the recovery
archive and review that diff before calling `archive::restore` with a separate
`WritePermit`. Restore authorizes before any PTP, rechecks all slots against the
recovery snapshot, then uses verified `copy_slot` operations. A failure attempts
reverse-order rollback of attempted slots and reports each recovery error. A
stale slot detected before its copy is not overwritten. Archive restoration has
the same active-look semantics as copy: inactive remembered controls remain at
the destination. The archive is specific to the original physical camera;
transferring a recipe between bodies is a separate semantic conversion.

## Inspecting a native backup offline

`SettingsFile::inspect_slot("1.31", slot)` reads C1–C7 names and the fields in
`FileField::mapped()`. `inspect_field` reads one mapped field. These methods require
an X100VI, the caller-supplied firmware `1.31`, and the existing 70,524-byte layout;
they do not infer firmware from the file. Names use only their documented 26-byte
span. Readouts include the absolute offset, raw byte, optional decoded meaning,
and whether that encoding is in the existing edit allowlist. Unknown values stay
unknown. Legacy shutter code 3 is labeled Mechanical but remains noneditable.
`Display` produces a slot or field listing without the opaque body identity.

`SettingsFile::plan_edit(firmware, edits)` runs the existing editor and checksum
checks on a copy, returning `FileChange` entries for net changes. Repeated edits
to a field follow the editor's last-value-wins behavior; unchanged values are
omitted. Each change has before/after readouts and a printable description.
`diff_fields(firmware, other)` compares mapped fields on files with the same
header. It is not a full-file diff: names, unknown offsets and checksum changes
are excluded, and it does not validate whole-file integrity. Inspection and
planning do not construct a restore permit or change restore qualification.

```rust
use fujimod_fuji_ptp::backup::{FileEdit, FileField, SettingsFile};
# fn inspect(bytes: Vec<u8>) -> Result<(), String> {
let file = SettingsFile::parse(bytes)?;
println!("{}", file.inspect_slot("1.31", 1)?);
let changes = file.plan_edit("1.31", &[FileEdit {
    slot: 1, field: FileField::Sharpness, raw: 4,
}])?;
for change in changes { println!("{change}"); }
# Ok(())
# }
```

Field facts follow FujiKit's MIT-licensed
[verified settings map, sections 2 and 6](https://github.com/maam00/fujikit/blob/main/docs/SETTINGS-FILE-MAP.md)
and [native backup protocol, section 4.3](https://github.com/maam00/fujikit/blob/main/docs/FUJIFILM-PROTOCOL.md).
Sharpness uses `4 − raw`, tone uses `raw / 2 − 2`, grain strength reverses the
Off/Weak/Strong order, and Auto ISO banks are three parallel arrays. Hypothesis
fields and unverified values have not been added to the write allowlist.

### Read a look from a backup

`SettingsFile::inspect_look("1.31", slot)` converts the observed X100VI file
encodings to a partial `Recipe`. File values and PTP codes differ. For example,
Classic Chrome is byte 15 in the file and value 11 in a PTP slot. White balance
uses a separate shift pair per mode. Kelvin uses pair 6 and daylight uses pair 7.
The decoder includes Kelvin only when active. It omits color controls on known
ACROS variants and only includes tone values when D-Range Priority is off.

`NativeLook::unresolved` retains unsupported codes for the fields the decoder
examines. Keep the full backup to preserve all other fields. The mapping uses
[reported codes in sections 4.3 and 4.4](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/docs/FUJIFILM-PROTOCOL.md)
and [additional X100VI observations in section 2](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/docs/SETTINGS-FILE-MAP.md).
Review partial results before planning against another camera's capabilities.
Decoding a look does not enable native backup writes to those offsets.

## X-T5 native backup inspection (read-only)

`backup::xt5::Inspector::new(&file)` recognizes only the public X-T5 sample
geometry: `FUJIFILMX-BACKUP` version `0100`, model `X-T5`, the declared payload
bounds, first slot anchor `0x7C00`, seven `0x400`-stride slots, and a truncated
C7 containing its complete 26-byte name and four-byte tag. The supported file
length interval is `0x95ED..0x9800` (exclusive upper bound); the source describes
trimmed padding, not one qualified exact length. Every slot name must terminate
within its span and contain printable ASCII. Other geometries are rejected
rather than locating slots heuristically from the end of an arbitrary file.

`slot(1..=7)` reports bounded names and mapped image, exposure,
autofocus, white balance and Auto ISO fields. Values describe stored settings,
including inactive modes. Kelvin is labeled only in color temperature mode. Its `Display` output includes raw bytes and meanings;
unrecognized encodings remain `Unknown`. Auto ISO minimum shutter labels cover
only the measured positions, leaving intermediate indices unknown. Maximum ISO
inspection is bounded to indices 0–6 (12800–200). `diff` compares mapped field
values only, requires identical body/layout headers, and excludes names,
unmapped bytes and checksum changes.

`checksum()` reports the stored low u16 at `0xE8`, the computed value and whether
they match. The published sample rule sums payload bytes from `0xA8`, excludes
all four bytes `0xE8..0xEC` and lens bytes `0x7B1E..0x7B29`, and adds `0xF936`
modulo 65536. A match is agreement with that rule, not authenticity or independent
validation of another camera/firmware's checksum behavior.

These facts come from the MIT-licensed helios
[format notes](https://github.com/KyleOndy/dotfiles/blob/c3455dda025d9c834d5a357bdb9e8923743a05c6/nix/pkgs/helios/FUJI_BLOB_FORMAT.md)
and [reader](https://github.com/KyleOndy/dotfiles/blob/c3455dda025d9c834d5a357bdb9e8923743a05c6/nix/pkgs/helios/fuji_backup.py).
The source records X-T5 observations but no exact firmware version. The inspector
is read-only. Restoring an original download uses the separate USB backup API.

`backup::xt5::Inspector::inspect_look(slot)` returns the shared `NativeLook`
partial recipe plus unresolved source bytes. It uses canonical `Setting`/`Value`
names and exact half steps. Known monochrome films omit inactive color/chrome;
known color films omit monochrome toning. An unknown film leaves dependent
interpretations unresolved. Kelvin is included only in color-temperature WB
mode; file WB code 11 remains unresolved because the source calls it Custom
without identifying the portable custom WB bank. Unknown WB modes also leave
shifts unresolved. Grain Off ignores its remembered size.

DR Priority requires both the body byte and the published trailer flag. Missing
or inconsistent pairs remain unresolved, together with DR/highlight/shadow whose
activity cannot then be established. In particular, the usual trimmed C7 has no
trailer flag; the decoder does not assume priority Off. Known active priority
omits those three inactive controls. Clarity is extracted only for a known JPEG
quality combination, and not for HEIF or RAW-only mode. The result is an offline
interpretation, not authorization to apply it on any firmware.

Image quality inspects the pair `(+0x29, -0x4C)`; AF mode inspects
`(+0x6C, +0x70)`. Both appear in slot readouts and field diffs. A pair's `Field.raw`
packs its first byte in the low eight bits and its companion in the high eight
bits, with `offset` pointing to the first byte; changing either byte produces a
diff. Unrecognized combinations have no meaning, rather than treating one byte
as authoritative. AF mode has no portable recipe `Setting`, so it remains in
readouts. The pair tables and extraction facts follow the same pinned MIT helios
[reader and compound mappings](https://github.com/KyleOndy/dotfiles/blob/c3455dda025d9c834d5a357bdb9e8923743a05c6/nix/pkgs/helios/fuji_backup.py).

## X-E5 1.12 custom slots

The X-E5 profile uses the public native-USB qualification in
[FujiKit's compatibility report](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/docs/COMPATIBILITY.md#verified-usb-value-coverage-x-e5-112):
C7 write/readback, restart persistence and restoration of all seven slots.
It addresses C1–C7 with `D18C` in USB mode 6. Live/C0 controls, other firmware,
monochrome tint, image size/quality, color space and lens modulation settings
are outside this profile. Native settings-file editing is unchanged.

The allowed values follow the exact
[qualification test look and coverage loop](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/Sources/FujiKit/SlotWrite/USBQualification.swift),
[encoder](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/Sources/FujiKit/SlotEncoder.swift), and
[wire code table](https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/Sources/FujiKit/FujiCodes.swift)
(MIT): all 20 film simulations, five grain choices and three choices for each
chrome effect. The nine tested white balances are Auto, Auto Ambience Priority
(`0x8021`), Daylight, Shade, Fluorescent 1/2/3 (`0x8001/2/3`), Incandescent and
Kelvin. Underwater, Auto White Priority and custom white balances are excluded.
The numeric subset is DR100, Kelvin 5600, WB R +2/B −3, Highlight −0.5,
Shadow +1, Color +1, Sharpness −1, Noise Reduction −2 and Clarity 0;
D-Range Priority and Smooth Skin are OFF only. WB shifts and color/chrome
writes require a color film, following the upstream writer's monochrome gate
(including Sepia). Kelvin requires Kelvin WB. DR and tones require Priority OFF.

Unlisted numeric values remain opaque when read and are not silently converted.
Consequently a film switch or edit can be refused when its original values
cannot be restored within this narrow map. The profile starts read-only and
still requires caller qualification, a matching serial identity, an explicit
write permit, a recoverable snapshot and exact readback. Synthetic tests verify
encodings, prerequisites and refusal boundaries. They do not constitute a new
hardware qualification.

## Custom slots with different bank counts

| Body and firmware               | Slots | Bank access after qualification                     |
| ------------------------------- | ----- | --------------------------------------------------- |
| [X-T50 1.31](XT50.md)           | C1–C7 | Read only, including names                          |
| [X-T50 1.32](XT50.md)           | C1–C7 | Selected properties and names                       |
| [GFX100S 2.13](BANK_REPORTS.md) | C1–C6 | Limited to reported encodings and applicable fields |
| [X-M5 1.30](BANK_REPORTS.md)    | C1–C4 | Limited to reported encodings and applicable fields |

These maps read all 23 bank properties and expose no live writes. An empty
value map preserves raw bytes without guessing their meaning. A readable
setting outside `write_order` cannot be changed. Archive capture uses the
reported slot count and keeps unknown bytes even if a restore would fail.

On the three writable profiles above, an ordinary grain OFF request writes 1
and accepts the camera's remembered size. When recovering a failed edit from
an OFF snapshot, the SDK reconstructs Small (2 followed by 1) or Large (5
followed by 1), checks both writes and verifies the saved 6 or 7 again in the
final snapshot. It reports a recovery error if only the OFF label matches.
Copying an active look leaves an already inactive destination size alone.

## X100F and X-T3 native backup inspection

`backup::legacy::Inspector::new(&file)` expects an X100F file of exactly 5,660 bytes
or an X-T3 file of exactly 33,404 bytes after the normal `SettingsFile` header
and payload bounds checks. The published samples have no recorded firmware
version. See [reviewed offline edits](LEGACY_BACKUP.md) to create a local copy.
For USB, use the original receipt or pass the exact edit plan to
[`Backup::plan_restore`](RESTORE.md) on the current download.

`slot(1..=7)` returns field bytes, absolute offsets and known meanings. Use
`Display` for a human-readable report. The layouts use different field offsets
and a 256-byte stride. X-T3 has a mapped ASCII name. Invalid X-T3 name bytes
produce an error. No name field has been identified on X100F.

`inspect_look` extracts a partial portable recipe. It uses the backup's own film,
white balance, dynamic range, tone, sharpness, noise reduction and color codes,
including the nonlinear color mapping (`7` = −2, `8` = −1). X-T3 also has
Color Chrome and ETERNA. The reader omits inactive Kelvin settings and color
on known monochrome films. `NativeLook::unresolved` retains unknown codes and
grain strengths that lack a grain size. Grain OFF is unambiguous. For Kelvin,
the only confirmed pair here is index 10 for 5000 K.

`checksum()` compares the stored and computed X-T3 checksums. X100F returns
`None` because the reference supplies no whole-file rule. `diff` compares
mapped fields and names between two files of the same layout, ignoring body
identity and unmapped bytes.

The numeric encodings come from [grawji's backup layout module, pinned 7cd98fe46b48ee0112b784b12019fbfd78a77838](https://github.com/p5k369/grawji/blob/7cd98fe46b48ee0112b784b12019fbfd78a77838/src/grawji/camera/backup_recipe.py),
which reports controlled comparisons for X100F and X-T3. The upstream
implementation is [GPL-3.0](https://github.com/p5k369/grawji/blob/7cd98fe46b48ee0112b784b12019fbfd78a77838/LICENSE).
This reader implements those facts independently. The
[public protocol reference, pinned d78c79b](https://github.com/zgrimz/fujifilm-ptp-reference/blob/d78c79b7558169bace8cace483daf6975eb148aa/docs/01-transport.md#settings-backup-and-restore)
(CC BY 4.0) corroborates the two file sizes, model-specific checksum evidence and
the distinction between reported bodies and untested layout aliases.
