# X-A3 2.22 research handoff

This directory preserves a reproducible X-A3 2.22 firmware-analysis experiment
and the information needed to continue it. It is a research contribution, not
an installable camera modification, not an emulator engine patch, and not a
port to current FujiMod runtime APIs. All work here runs offline against a
locally supplied, hash-bound stock firmware update; no camera was connected
during the analysis except one explicitly labelled USB read-only observation.

The contribution complements the existing X-A3 catalog records
(`catalog/firmware/xa3/2.22/`, `catalog/bodies/xa3/`,
`catalog/progress/xa3/2.22/`). Those records are registration facts: they name
firmware identities, body facts and control IDs, but the upstream progress file
marks most dynamic tracks `not-run`, several static tracks `stale`, and the
stock firmware-update replay as `fail`. This handoff supplies the missing
machine-checkable, offline evidence layer: disassembled call chains reproduced
in an ARM emulator, a boot-handoff reproduction, and reproducible graphics and
file-lifecycle traces.

## What is included

- **Offline firmware analysis scripts** that reconstruct static ELF images from
  the stock update, inspect the container layout, extract the shooting-menu
  label catalog in 35 languages, and render an offline menu preview.
- **Unicorn-based ARM verification scripts** for the IPL-to-application handoff,
  update-file open/size/read/close lifecycle, file-record pool, short-name
  search, graphics resource allocator, mask/clipping behaviour and title
  glyph width/metrics.
- Structured, typed findings in `data/findings.json`, using the catalog's
  evidence vocabulary (`located`, `inferred`, `measured`) so maintainers can
  decide what to promote into catalog records and what needs physical
  qualification first.
- English notes on the boot chain, input/mailbox path, file lifecycle and
  graphics stack under `notes/`.
- A [publication audit](audit-public.py) and tests that need no firmware,
  camera or network access.

## What is deliberately excluded

No `FWUP0011.DAT`, reconstructed ELF, Ghidra project, memory snapshot,
photograph, RAF scene, camera serial, calibration dump, raw USB capture,
device-specific private path or credentials are included. Required inputs are
supplied locally by the reader and bound by SHA-256. See
[REPRODUCING.md](REPRODUCING.md).

The scripts are research reproducers, not engine code. They deliberately model
and replace dependent device services (storage, graphics, timers, allocator)
with synthetic responses. An observed pass in a script proves only that the
stock firmware follows the modelled path under those assumptions — not that a
physical X-A3 boots, that a modified SD image loads, or that any pixel shown in
an SVG matches a real LCD.

## Read next

1. [Reproduce the offline experiments](REPRODUCING.md).
2. [Review validation and its evidence boundaries](VALIDATION.md).
3. [Map findings to upstream catalog gaps](notes/upstream-gaps.md).
4. [Continue with the open physical questions](NEXT-STEPS.md).
5. [Publish only the reviewed source capsule](PUBLISHING.md).

## Relationship to current upstream

The base is upstream `main` at `b317664a01be7f307a66a9e67b2663f1952ae60d`
(2026-12-05). The contribution branch adds only `research/xa3/`; no generated
catalog file, schema, runtime crate or TypeScript source is modified. In
particular, `control-ids.generated.json` and `progress.generated.json` are
**not** edited by hand: findings are published as annotations/evidence data,
and any catalog change must be made through its generator by maintainers.

Upstream is also reviewing [PR #960](https://github.com/justjake/fujimod/pull/960),
which proposes an ARM946E-S model for X-A3 laboratory use and explicitly marks
core identity, TCM and refresh behaviour as assumptions. The located reset
vector and IPL handoff facts in this handoff can support that work, but remain
`located` rather than `measured` until a physical body is qualified.

## Provenance and license

This work is a local independent analysis. It does not claim that upstream
lacks independently discovered facts or that any emulator change is novel.
Retain FujiMod's GPL-2.0 license and existing notices; original additions in
this handoff are provided under the same license (see [LICENSE](LICENSE)).
Third-party input files retain their own terms and are deliberately excluded.
