# Release downloads

Agreed 2026-10-26. Release metadata supplies download availability at runtime.

## Releases without a website deployment

The website reads the current release at runtime instead of bundling
`artifacts/patches.json` at deploy time. GitHub Releases stays the only place
releases live. The browser reads its release assets through the website's
same-origin Worker routes.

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
to the corresponding firmware files.

**Base firmware in Recovery.** The firmware picker reads from the shared
firmware library and offers saved firmware rows, a drop zone and file input.
The most recently added firmware is selected automatically.

**Get from fujifilm.com.** Recovery shows the camera list and offers search
when the list is long. The body badge sits beside the camera name.

## Download modals

The SD boot v2 download opens a modal built from the shared installation
components: numbered steps, a file list and `PowerComboKeys` from the body's
boot data.

Before each SD boot or firmware-update button combination, switch the camera
OFF, then remove and reinsert the battery. Show the hand-drawn battery-cycle
SVG beside this instruction.

Download the SD card files, copy them to a FAT32 SD card and power on with the
`sd` combination. Hold the buttons only while turning the power switch on;
once the switch is in the ON position, release them.

Disclaimer, in bold above each download button:

> _No custom firmware is completely safe_. FujiMod is tested in our emulator
> and spot-checked on real camera hardware before each release, and we believe
> SD card dual boot is very low risk. We still do not guarantee this software
> for any purpose expressed or implied.

Followed by: "[Recovery tools](/recovery/) are available in the very unlikely
event this bricks your camera."

### SD boot v1 and installable variants

The shared installation component also defines these flows. The homepage
opens the SD boot v2 variant.

- **FujiMod SD boot v1:** 1. Download the SD card files, with the disclaimer
  below and a blue button. 2. Copy them to a FAT32 SD card (`ffsys.bin`,
  `ffboot.bin`). 3. Boot from the SD card with the `sd` combination only.
  Hold the buttons only while turning the power switch on; once the switch is
  in the ON position, release them.
- **FujiMod installable:** 1. Download the files, orange button. 2. Copy all files including the update DAT. 3. Try it from the SD card first
  (`sd` combination) and shoot normally until satisfied. 4. Install it: turn
  the camera OFF, remove and reinsert the battery, then power on holding the
  `firmware_update` combination. Release the buttons once the switch is in the
  ON position. 5. Optional: SET-UP → DEVTOOLS → BUILD OVERLAY → OFF.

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
