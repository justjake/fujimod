# Draft PR text

**Title:** `research(xa3): source-only 2.22 handoff with reproducible offline evidence`

**Base:** `justjake/fujimod:main` at or after `b317664a01be7f307a66a9e67b2663f1952ae60d`
**Head:** `contrib/xa3-research`
**State:** draft

## Body

This is a **research contribution** for X-A3 2.22, not an installable camera
modification, not an emulator engine patch and not a port to current FujiMod
runtime APIs. It complements the existing X-A3 catalog records
(`catalog/firmware/xa3/2.22/`, `catalog/bodies/xa3/`,
`catalog/progress/xa3/2.22/`) with a reproducible evidence layer.

The upstream progress file currently marks most dynamic X-A3 tracks
`not-run`, several static tracks `stale`, and the stock firmware-update replay
`fail`. This handoff supplies machine-checkable offline results: a disassembled
IPL-to-application handoff reproduction, update-file lifecycle traces, a
graphics/mask trace and a 35-language menu catalog cross-check. All scripts
take only a locally supplied `FWUP0011.DAT`, identified by its SHA-256; no
firmware, ELF, capture, photo, serial number or private path is included.

Evidence is annotated with the catalog vocabulary (`located`, `inferred`,
`measured`) in `data/findings.json`. The only measured finding is a read-only
USB PTP object count on one body (371 files: 363 JPEG, 4 RAF, 4 MOV). Boot ROM
behavior, physical SD boot, MENU/OK mapping and LCD pixels remain explicitly
unverified; see `VALIDATION.md` and `NEXT-STEPS.md`.

Everything under `research/xa3` is standalone documentation and Python
scripts. No `\`.generated` catalog file is edited, no runtime API is changed,
and no CI trigger is added. The audit script
(`research/xa3/audit-public.py`) checks the publication tree for personal
paths, recognized credentials, binary payloads and oversized JSON arrays.

Suggested reviewers: maintainers of the catalog and EXR II emulator. Discussion
topics for review:

1. Whether the reset-release and IPL addresses corroborate the existing
   `firmware.json` `reset_release` checks.
2. Whether the located key codes and callbacks are useful inputs to regenerate
   `control-ids.generated.json` (the checked-in file is never hand-edited).
3. Whether the hardware assumptions in the graphics trace are compatible with
   the program-independent emulator model.

This PR intentionally does not claim a working SD boot, a mod loader or a
recovery image. Follow-up PRs can port individual facts into generated catalog
inputs or runtime code after review.
