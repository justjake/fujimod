# What was actually validated

This file separates **offline, machine-checkable results** from **physical
results**. The distinction matters: most upstream X-A3 tracks are `not-run`,
and an emulator pass is not evidence that a camera booted, accepted a card or
rendered a pixel.

Evidence kinds follow
[`crates/catalog/src/provenance.rs`](../../crates/catalog/src/provenance.rs):
`measured` (read from a real device), `located` (found in firmware bytes),
`inferred` (derived from located facts) and `stand-in` (explicit placeholder).
Nothing here is a catalog record, and no generated catalog file is edited.

## Environment

Reruns were performed on 2026-12-06 with Python 3.11, `pyelftools` and Unicorn
2.1.4. All scripts consume only the hash-bound `FWUP0011.DAT` described in
[REPRODUCING.md](REPRODUCING.md). No private path is embedded in the scripts.

## Container and rebuilt images

| Check | Result |
| --- | --- |
| `inspect_xa3_firmware.py FWUP0011.DAT` | `pass` — five sections: `(first)` @ 0 (6,721,536 B), `ND1` @ 0x669100 (13,751,296 B), `IPL` @ 0x1386600 (131,072 B), `PTBL` @ 0x13a6700 (4,096 B), `A9262` @ 0x13a7800 (23,808 B) |
| `build_xa3_ipl_elf.py` | `pass` — `ipl.elf` SHA-256 `790c7a63414f5eca61720bbc68a6e0ca91e03afd4a8fe7486c6eb30015e5f74c` |
| `build_xa3_main_elf.py` | `pass` — `main.elf` SHA-256 `ca75a2e7cfdf5d21957deb9590aa6591434b8c93a8c962189daea2a89abd6fc9` |

The rebuilt main ELF matches the locally held `XA3-2.22-Main.elf` byte for byte.
The ELF files are analysis outputs, not loadable camera payloads.

## Offline Unicorn verifiers

All verifiers below returned `pass` when rerun from the hash-bound DAT. Every
one replaces device, scheduling, display or synchronization services with
models, so each result is about the **firmware instruction path**, not about
hardware.

| Script | What it checks | Boundary |
| --- | --- | --- |
| `verify_xa3_ipl_handoff.py` | Stock IPL reset vector executes to `0x000000F8`; simulated storage success branches to `0x23000190`; failure branches to `0x00000060` | Starts with the IPL already installed; Boot ROM and real SD reads are not modeled |
| `verify_xa3_shortname_search.py` | `0x001741E0` scanner matches `FWUP0011DAT` and custom 11-byte names; mismatches on extension/attribute/lowercase bytes | Synthetic directory entries; no card mount or directory build |
| `verify_xa3_update_open.py` | `0x00175DF4 → 0x00175400 → 0x00174498 → 0x00174B00` copies the 20-byte entry and handles `0`, `1`, `8` lower-layer returns | Lower open and sync services are replaced; real file handle origin unverified |
| `verify_xa3_update_file_size.py` | `0x00174460 → 0x001E7D10 → 0x002EAB78` reads two words at record `+0x88/+0x8C`; low 32 bits returned | Synthetic record; no real 4 GiB file |
| `verify_xa3_update_read_wrapper.py` | `0x00176278 → 0x001E78D4` argument forwarding and `0/4/0x10/1/2/8/0x11` status handling | Simulated lower service; a `1` return does not prove a full read |
| `verify_xa3_direct_read.py` | Short-read branches for `16`, `5`, `0`, `-3` reads | Simulated backing store |
| `verify_xa3_update_read_control.py` | `0x00192994` branches on open/read returns and always calls the close wrapper | Subsequent parser not executed |
| `verify_xa3_close_record.py` | `0x002E8D3C → 0x002EF4C0` frees the record to the list and writes `0xFFFFFFFF` at `+8` | Simulated device; real close not attempted |
| `verify_xa3_update_close_wrapper.py` | `0x00176164 → 0x00174508 → 0x001E7624 → 0x002E8D3C → 0x002EF4C0` full chain | One normal-file branch only |
| `verify_xa3_file_handle_alloc.py` | `0x002EF3D4 → 0x002EF2CC` returns record handle and address; `-7` on exhaustion | Device operations simulated |
| `verify_xa3_file_record_pool.py` | 11 records, stride `0x448`, IDs 1–11, 12th allocation fails, freed record reused | Initial counter is a test setting, not a measured device value |
| `verify_xa3_update_file_lifecycle.py` | End-to-end open → size → read → close for `16/5/0/-3` byte reads; handle `0x123` stays consistent | Card access, parsing and final acceptance not exercised |
| `verify_xa3_graphics_resources.py` | `0x0044CC34 → 0x0044B5EC → 0x0045605C` allocates and uploads four resource groups; rotation table of 11 × 8192 bytes at `0xC1281E48`, limit `0x800` words | Graphics base and device readiness are manual assumptions |
| `verify_xa3_mask_clip.py` | `0x00455BF4` builds mask structs; row strides 96/96/104 for widths 720/721/769 with format 1, 360 for format 4; clipping at 720×480 | Synthetic layer/format descriptors |
| `verify_xa3_title_width.py` | Font metrics, scaling, contour generation, path calls, register writes, mask binding and clipping with `--outlines --native-buffer --firmware-context --bound-surface --inspect-mask-backend --mask-resource` | Software reconstructions; no LCD pixels |

## Measured device observation (one body, read-only)

A single X-A3 body (VID:PID `04CB:02CE`) was connected over USB PTP in a
read-only enumeration. `GetNumObjects` reported 374 objects: 371 files
(363 JPEG, 4 RAF, 4 MOV) and 3 folders. The device declared PTP events
`4002`, `4003`, `4004`, `4005`, `4006`, `4008`, `4009` and no physical
MENU/OK event. `xa3-media-count.py --breakdown` reproduced the counts twice.

This is the only `measured` finding in the package. It does not qualify boot,
key mapping, SD startup or modification.

## Menu catalog

`preview_xa3_menu.py` extracts the shooting-menu title resource `0x013B` and
62 entries from each of 35 language blocks (2,205 records). Each record was
cross-checked against the firmware's own ARM lookup path
`0x00025600 → 0x000263C0`; all matched. The glyph tables contain 11,431
records (912 Simplified Chinese). The generated HTML is an offline editor and
preview, not a firmware image.

## Explicitly not validated

- Boot ROM from SD cold start on any physical body.
- The upstream `sd-boot-v1-stock-boots-in-emulator` pass: at public commit
  `215884b` it has only a test name and `pass`, with no run configuration or
  instruction trace.
- The physical MENU/OK key mapping and ordinary shooting-standby event order.
- Full file read acceptance in the firmware update path.
- Real graphics device consumption, clipping or LCD pixels. Any SVG produced
  by `xa3_outline_svg.py` is a software reconstruction using OpenVG path
  segment types `0`, `2`, `4`, `10`, not a camera screenshot.
- Any installable DAT, recovery card or green-LED diagnostic card.
