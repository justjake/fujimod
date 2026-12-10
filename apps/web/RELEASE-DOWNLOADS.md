# Release downloads

Release metadata supplies download availability at runtime.

## Releases without a website deployment

The browser reads release assets through the website's same-origin Worker routes.

- `/releases/current` returns `{tag, name, published_at, prerelease}` for the
  newest published release that has a `patches.json` (pre-releases included),
  selected by publication time across all release-list pages.
- `/releases/list` returns release history for the home and Releases pages.
- `/releases/<tag>/<file>` fetches that release file from GitHub server-side.
  These routes accept GET and HEAD. No GitHub token or browser credentials are
  forwarded. Tags use up to 96 ASCII letters, digits, periods, underscores or
  hyphens, starting with a letter or digit; filenames use the same characters.
- The `RELEASES` KV namespace keeps the current release and each release file.
  `/releases/current` answers from it and refreshes it from GitHub in the
  background; release files fall back to it when GitHub fails.
- Cloudflare's edge cache keeps current metadata for five minutes and release
  files for one year. Development routes read `FUJIMOD_PATCHES` with no cache.
  The browser verifies patches and SD card assets against their declared identities.

## Release contents

`patches.json` schema 2 has, per firmware entry, two download switches, both false
unless the release sets them:

- `sd_boot_v1`: offer FujiMod SD boot v1 for this body.
- `sd_boot_v1_installable`: offer FujiMod installable (SD boot files plus the update DAT).
  Accepted only when the release contains that body's update DAT output and the
  entry's `update_filename`, the name the body's updater looks for
  (`FPUPDATE.DAT`, `FWUP0009.DAT`, …).

Each firmware entry lists the mods built into its release in `mods`; the
SD card download orders its cameras by that count.

An optional `sd_card_files` list names the files the release offers for the SD card.
Each entry has the card `path` in upper-case 8.3 names
(`FUJIMOD/RECIPES/AGFAOPT.JSN`), the release `asset` that holds it, its
`sha256` and `bytes`, and optionally `title`, `author` and `source`. Entries with a
`processor` (a catalog processor name such as `EXR Processor II`) are that
processor's SD boot files at the card root (`FFBOOT.BIN`, `FFSYS.BIN`,
`FM_EXR2.BIN`) and are written only for its cameras; the others are optional
files the user may leave out. Entries with a `firmware` (a `firmwares[].id`)
belong to that body's own SD card, `card` naming which (`install` or
`rescue`), and are never written for other cameras; one body's cards may share
a path. Local development adds a card file directory
(`card.json` and its assets) to the configured release with
`FUJIMOD_CARD_FILES`.

The optional `notes.name` field references one Markdown asset per release. Without it no notes are shown. The
site renders it with a restricted Markdown renderer: headings, lists,
emphasis, code and links (opening in a new tab); no raw HTML or images.

## Browser data API

`loadRelease(baseUrl)` in `src/patch/release.ts` returns a `LoadedRelease` or
`undefined` when no current release exists. Upstream errors throw. The loader
fetches release metadata and Markdown text; firmware patches are downloaded
and verified when used.

`LoadedRelease` includes all validated `PatchIndex` fields plus `tag`, `name`,
`published_at`, `prerelease`, the absolute `assetBase` URL and optional
`notesText` (Markdown text). `notes` retains the index's filename.
The home controller exposes this value as `state.release`. To find download
availability, find the entry in `state.release.firmwares` by the chosen DAT's
SHA-256 and read `entry.downloads.sd_boot_v1` or `entry.downloads.sd_boot_v1_installable`.
The validator fills missing switches with `false`; malformed values fail.
Use `notesText` with the restricted renderer described above. Resolve patch
filenames against `assetBase`, including when passing it to the patch worker.

## Emulator section

**Launch Fujimod** loads the X70 1.10 DAT from the firmware library or downloads
it. The launcher resumes the most recently used Fujimod record for that DAT
or creates one. The emulator's card browser applies the v1 download switches
to the corresponding firmware files. Recovery uses the same firmware library.

## SD card download

The homepage SD card section builds one card for any set of
release cameras. The checklist orders the available release cameras by mod count;
cameras whose root boot files differ from a chosen camera's are disabled. The
section is drawn as an SD card holding the card's file tree, with notes above
the files they describe. Optional card files and `FUJIMOD/.git` (Track
changes with Git) have include boxes; excluded files are dimmed.

Choosing a camera loads `/ota/<FIRMWARE>/latest.json`, the camera update
release whose store files fill `FUJIMOD/SYSTEM/STORE/`. The download writes
the processor's boot files, the chosen card files, each camera's first-install
`A.JSN` (generation 1) and `STATE.JSN`, and every store file once, checks each
fetched file's size and SHA-256, and zips the card's root as
`fujimod-sd-card-<release>.zip`. With Git tracking, `FUJIMOD/.git` holds one
commit of every file under `FUJIMOD/` and an index, so `git status` starts
clean.

## Download filenames

Archives use `fujimod-{sd-card-recovery,green-led,modified-sd-boot-v1,modified-installable}-{model}-{firmware}-build-{build}.zip`.
The model is lowercase with hyphens instead of spaces; firmware versions retain
periods, and the build is the website's eight-character Git commit SHA.
For example: `fujimod-sd-card-recovery-x-t1-5.52-build-1234abcd.zip`.
Camera-required filenames inside each archive stay intact. Modified installable
archives include the SD boot files and the body's `update_filename` DAT.
