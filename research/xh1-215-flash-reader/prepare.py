#!/usr/bin/env python3
"""Regenerate the X-H1 2.15 (xh1-215) X-Processor Pro flash-reader build inputs.

Usage:
    python3 prepare.py --dat FWUP0015.DAT --catalog /path/to/fujimod/catalog \
        --out build/xh1-215

The script derives everything from the stock 2.15 update image: it inverts it
(the image is stored bytewise-inverted), decodes the resident section that
holds the FF80 console dispatcher, and writes the five documents that
`crates/workflows/src/flash/build.rs` consumes, then prints the command that
stages runtime/xh1-215/flash-reader.{json,bin} with `flash_reader_build`.

The A32 helper in helper.S must be assembled with clang for armv7-a (A32).
"""

from __future__ import annotations

import argparse
import hashlib
import json
import struct
import subprocess
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent

FIRMWARE = "xh1-215"
UPDATE_SHA256 = "98187635e5b3e8356fbd9ad91d2d9b45863f2b451d8ce04f3a418d06e99646d0"
CONTROL_SHA256 = "94538232186be70c6c4573f577179647e14b94f5ae20ac0e2ffc37bdb7af3df7"

CALLBACK_SLOT = 0x113C55C  # FF80 console "CMD "-prefixed handler slot
CALLBACK_BODY = (0xC4E0C0, 0x12C)  # dispatcher that skips a zero slot
STOCK_READER = 0xC7EF48  # flash_read_wait(dest, src, size, 1)
SECTION_HEADER = 0x230274  # method4 header, absolute offset in the inverted DAT
SECTION_BASE = 0xB51000  # runtime address of the decoded section
REGION_CAPACITY = 0x10000  # 64 KiB executable reservation at 0x700000
UNCACHED_ALIAS = 0x40000000


def sha256(data: bytes | bytearray) -> str:
    return hashlib.sha256(data).hexdigest()


def decode_method4(body: bytes, decoded_size: int) -> bytearray:
    """Decode the update image's method4 stream (high bit marks a back reference)."""
    out = bytearray()
    pos = 0
    end = len(body)
    while pos < end:
        first = body[pos]
        pos += 1
        if first & 0x80 == 0:
            out += body[pos : pos + first]
            pos += first
        else:
            second = body[pos]
            pos += 1
            length = second & 0x0F
            distance = ((first & 0x7F) << 4 | (second >> 4)) & 2047
            base = len(out) - distance
            if length == 0 or distance == 0 or distance > len(out):
                raise ValueError("bad method4 back reference")
            for _ in range(length):
                out.append(out[base])
                base += 1
        if len(out) > decoded_size:
            raise ValueError("method4 stream overruns its decoded size")
    if len(out) < decoded_size:
        out += b"\x00" * (decoded_size - len(out))
    return out


def write(path: Path, document: dict[str, object]) -> None:
    path.write_text(json.dumps(document, indent=2) + "\n")


def main() -> None:
    argparse_ = argparse.ArgumentParser()
    argparse_.add_argument("--dat", required=True, help="FWUP0015.DAT for X-H1 2.15")
    argparse_.add_argument(
        "--catalog", required=True, help="a fujimod checkout's catalog/ directory"
    )
    argparse_.add_argument("--out", required=True, help="output directory")
    argparse_.add_argument(
        "--base",
        default="0x700000",
        help="executable reservation base (default 0x700000)",
    )
    argparse_.add_argument(
        "--asm", default=str(HERE / "helper.S"), help="A32 helper source"
    )
    argparse_.add_argument(
        "--clang", default="clang", help="clang for the arm-none-eabi target"
    )
    args = argparse_.parse_args()

    dat = Path(args.dat).read_bytes()
    update_sha256 = sha256(dat)
    if update_sha256 != UPDATE_SHA256:
        raise SystemExit(
            f"update image hashes {update_sha256}, expected {UPDATE_SHA256}"
        )
    inverted = bytes(byte ^ 0xFF for byte in dat)

    decoded_size, coded_size, pages, page_size, tag = struct.unpack_from(
        "<5I", inverted, SECTION_HEADER
    )
    if (page_size, tag, pages) != (0x4000, 4, (coded_size + 0x3FFF) // 0x4000):
        raise SystemExit("resident section header differs from the X-H1 2.15 layout")
    resident = decode_method4(
        inverted[SECTION_HEADER + 20 : SECTION_HEADER + coded_size], decoded_size
    )
    if sha256(inverted[628 : 628 + 32768]) != CONTROL_SHA256:
        raise SystemExit(
            "update control chunk differs from the published flash contract"
        )

    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    runtime = out / "runtime"
    runtime.mkdir(exist_ok=True)

    base = int(args.base, 16)
    request, result = base + 0x40, base + 0x50

    helper_source = Path(args.asm).read_text()
    (out / "helper.S").write_text(helper_source)
    subprocess.run(
        [
            args.clang,
            "--target=arm-none-eabi",
            "-march=armv7-a",
            "-marm",
            "-c",
            str(out / "helper.S"),
            "-o",
            str(out / "helper.o"),
        ],
        check=True,
    )
    obj = (out / "helper.o").read_bytes()
    (section_offset,) = struct.unpack_from("<I", obj, 0x20)
    section_size, section_count, names_index = struct.unpack_from("<HHH", obj, 0x2E)

    def section(index: int) -> tuple[Any, ...]:
        return struct.unpack_from(
            "<IIIIIIIIII", obj, section_offset + index * section_size
        )

    names = section(names_index)
    name_table = obj[names[4] : names[4] + names[5]]
    text = next(
        section(i)
        for i in range(section_count)
        if name_table[section(i)[0] :].split(b"\0")[0] == b".text"
    )
    code = obj[text[4] : text[4] + text[5]]
    image = code + bytes(0x80 - len(code))
    (out / "helper.bin").write_bytes(image)
    if len(image) != 0x80 or len(code) > 0x80:
        raise SystemExit(
            f"helper image is {len(code)} bytes; the ABI objects require 128"
        )

    write(
        out / "callback.json",
        {
            "schema": "xpp-cmd-callback-v1",
            "firmware_id": FIRMWARE,
            "firmware_sha256": update_sha256,
            "callback": {
                "address": CALLBACK_SLOT,
                "original": 0,
                "body": {"address": CALLBACK_BODY[0], "size": CALLBACK_BODY[1]},
            },
            "uncached_alias": UNCACHED_ALIAS,
        },
    )
    write(
        out / "load-map.json",
        {
            "format_version": 2,
            "firmware_id": FIRMWARE,
            "firmware_sha256": update_sha256,
            "facts": {
                "load_map": {
                    "value": {
                        "units": [
                            {
                                "role": "resident",
                                "address": SECTION_BASE,
                                "declared_size": len(resident),
                                "bss": CALLBACK_SLOT & ~0xFFF,
                                "bss_size": 0x1000,
                                "source": {
                                    "dat_offset": SECTION_HEADER,
                                    "size": coded_size,
                                    "compression": "method4",
                                    "decoded_size": decoded_size,
                                    "sha256": sha256(resident),
                                },
                            }
                        ]
                    }
                }
            },
        },
    )
    write(
        out / "linked-symbols.json",
        {
            "firmware_id": FIRMWARE,
            "firmware_sha256": update_sha256,
            "symbols": {
                "flash_reader": {"address": base, "size": len(code)},
                "flash_reader_request": {"address": request, "size": 16},
                "flash_reader_result": {"address": result, "size": 24},
                "flash_read_wait": {"address": STOCK_READER, "size": 52},
            },
        },
    )
    write(
        out / "manifest.json",
        {
            "target": FIRMWARE,
            "firmware_sha256": update_sha256,
            "mode": "runtime",
            "region": {"address": base, "size": REGION_CAPACITY},
            "regions": [
                {
                    "file": "helper.bin",
                    "address": base,
                    "size": len(image),
                    "sha256": sha256(image),
                }
            ],
            "menu_manifest": {
                "file": "linked-symbols.json",
                "sha256": sha256((out / "linked-symbols.json").read_bytes()),
            },
            "words": [],
            "overrides": [],
            "inits": [],
        },
    )
    write(
        runtime / "catalog.json",
        {
            "schema": 1,
            "firmwares": [
                {
                    "id": FIRMWARE,
                    "body": "xh1",
                    "model": "X-H1",
                    "version": "2.15",
                    "sha256": update_sha256,
                    "bytes": len(dat),
                }
            ],
        },
    )
    write(
        out / "stage.json",
        {
            "catalog": str(Path(args.catalog).resolve()),
            "runtime": str(runtime.resolve()),
            "selections": [
                {
                    "firmware_id": FIRMWARE,
                    "update": str(Path(args.dat).resolve()),
                    "load_map": str((out / "load-map.json").resolve()),
                    "callback": str((out / "callback.json").resolve()),
                    "bulk": str(
                        (
                            Path(args.catalog) / "firmware/xh1/2.15/bulk.generated.json"
                        ).resolve()
                    ),
                    "manifest": str((out / "manifest.json").resolve()),
                    "command": ["true"],
                    "display": {"id": FIRMWARE, "sha256": update_sha256},
                }
            ],
        },
    )

    print(f"helper: {len(code)} code bytes, {len(image)} byte image at {base:#x}")
    print("staging inputs written to", out)
    print("stage the runtime artifact with:")
    print("  cargo run -p fujimod-workflows --features artifact-build \\")
    print(f"      --example flash_reader_build -- {out.resolve()}/stage.json")


if __name__ == "__main__":
    main()
