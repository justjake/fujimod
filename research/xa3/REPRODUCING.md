# Reproducing the X-A3 offline laboratory

Everything below runs on a local machine. No camera connection is needed; the
one optional USB script is read-only and is described separately.

## 1. Obtain the single input locally

| Input | Source | Required SHA-256 |
| --- | --- | --- |
| X-A3 2.22 `FWUP0011.DAT` | [Fujifilm X-A3 firmware download](https://fujifilm-x.com/global/support/download/firmware/cameras/x-a3/) | `d51108e476e1028a18472df2797c8d81a22736e0b90a48b02b0ddc278ba91fba` |

Download the file into an ignored directory outside this source tree. Check the
hash before running anything:

```sh
sha256sum "$INPUTS/FWUP0011.DAT"
# d51108e476e1028a18472df2797c8d81a22736e0b90a48b02b0ddc278ba91fba
```

The upstream catalog record `catalog/firmware/xa3/2.22/firmware.json` binds the
same size (`20633088` bytes) and hash. All verification scripts refuse a
different input. Never commit or upload the DAT file.

## 2. Toolchain

Python 3.10+ is sufficient for the container inspection and ELF builders. The
emulator-based verifiers additionally need `pyelftools` and `unicorn`. The
scripts carry PEP 723 inline dependency metadata, so with `uv` available:

```sh
uv run "$KIT/scripts/inspect_xa3_firmware.py" "$INPUTS/FWUP0011.DAT"
uv run "$KIT/scripts/verify_xa3_ipl_handoff.py" "$INPUTS/FWUP0011.DAT"
```

Without `uv`, create an isolated environment and install the two packages:

```sh
python3 -m venv .xa3-venv
.xa3-venv/bin/python -m pip install pyelftools unicorn
```

Do not use a shared developer virtual environment. The scripts import only
these two third-party packages plus the Python standard library.

## 3. Inspect and reconstruct the firmware

Let `KIT` point to a copy of this `research/xa3` directory and `$OUT` to a new
scratch directory. Outputs are never written into the source tree.

```sh
python3 "$KIT/scripts/inspect_xa3_firmware.py" "$INPUTS/FWUP0011.DAT" | tee "$OUT/container.txt"
python3 "$KIT/scripts/build_xa3_ipl_elf.py" "$INPUTS/FWUP0011.DAT" "$OUT/ipl.elf"
python3 "$KIT/scripts/build_xa3_main_elf.py" "$INPUTS/FWUP0011.DAT" "$OUT/main.elf"
sha256sum "$OUT/main.elf"
# ca75a2e7cfdf5d21957deb9590aa6591434b8c93a8c962189daea2a89abd6fc9
```

The container inspection must print five sections in order: `(first)`, `ND1`,
`IPL`, `PTBL`, `A9262`. The IPL section is `0x20000` bytes at offset `0x1386600`;
the main payload is LZSS-packed and the builder unpacks it into the
reconstructed `main.elf`. The main ELF hash above is asserted by every
emulator-based verifier; a mismatch stops the experiment.

## 4. Run the offline verifiers

All verifiers use the hash-bound DAT and the reconstructed ELF where noted.

```sh
# Stock boot handoff (firmware only; models storage reads)
python3 "$KIT/scripts/verify_xa3_ipl_handoff.py" "$INPUTS/FWUP0011.DAT"

# Update-file lifecycle, file records and short-name search
for s in verify_xa3_close_record verify_xa3_direct_read \
         verify_xa3_file_handle_alloc verify_xa3_file_record_pool \
         verify_xa3_shortname_search verify_xa3_update_close_wrapper \
         verify_xa3_update_file_lifecycle verify_xa3_update_file_size \
         verify_xa3_update_open verify_xa3_update_read_control \
         verify_xa3_update_read_wrapper verify_xa3_update_short_parse; do
  python3 "$KIT/scripts/$s.py" "$INPUTS/FWUP0011.DAT" "$OUT/main.elf"
done

# Graphics stack, mask/clip and title metrics
python3 "$KIT/scripts/verify_xa3_graphics_resources.py" "$INPUTS/FWUP0011.DAT" "$OUT/main.elf"
python3 "$KIT/scripts/verify_xa3_mask_clip.py" "$INPUTS/FWUP0011.DAT" "$OUT/main.elf"
python3 "$KIT/scripts/verify_xa3_title_width.py" "$INPUTS/FWUP0011.DAT" "$OUT/main.elf"
```

See [VALIDATION.md](VALIDATION.md) for the exact expected outcomes and for the
limits of what each pass establishes.

## 5. Regenerate the offline menu preview

```sh
python3 "$KIT/scripts/preview_xa3_menu.py" "$INPUTS/FWUP0011.DAT" "$OUT/menu.html"
```

The preview is an offline artifact generated from the ND1 string tables; it
contains 35 languages and is **not** a firmware image or an installable file.
The generated HTML loads its companion TypeScript module
`scripts/xa3-menu-preview.ts` from the same directory; keep the two files
together, or type-check the module with `tsc --ignoreConfig --noEmit --strict
--target ES2022 --module ESNext --moduleResolution Bundler --lib ES2022,DOM`.
Optional edits exported from the preview page can be replayed with
`--overrides "$OUT/edits.json"`; the output must use a fresh filename.

## 6. Optional read-only USB count on a real body

`scripts/xa3-media-count.py` queries a connected camera in PTP storage mode and
prints the number of JPEG/RAF/MOV/other objects. It never writes to the camera
and is not required for any other step. On the observed body it reported 371
objects (363 JPEG, 4 RAF, 4 MOV) with VID:PID `04CB:02CE` and no physical-menu
PTP events. This is a `measured` observation of object counts only; it is not
a boot, control or modification test. Do not run it if the camera contains
private photographs you do not want enumerated.

## 7. Cheap checks before publishing

```sh
python3 -m unittest discover -s "$KIT" -p 'test_*.py'
python3 "$KIT/audit-public.py"
```

The audit refuses binary inputs, oversized files, personal paths, common
credential formats and large binary arrays in JSON. It cannot replace manual
review of provenance and ownership.
