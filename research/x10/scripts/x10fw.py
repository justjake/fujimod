#!/usr/bin/env python3
"""Read-only loader for the Fujifilm X10 firmware 2.01 update file (FPUPDATE.DAT).

Nothing here writes to a camera, repacks an update, or produces a flashable file.
It verifies the official update by hash, undoes the XOR 0xFF obfuscation, decodes
the two "method 4" LZ streams, and rebuilds the RAM image the camera runs.

Provenance of the layout: justjake/fujimod catalog/recovery/recipes.generated.json
at commit cb824f4e (GPL-2.0), entry "x10-201". Every region is re-verified here by
SHA-256, so a wrong or modified input stops the script instead of being analysed.

Usage:
    python3 -I x10fw.py verify  FPUPDATE.DAT
    python3 -I x10fw.py extract FPUPDATE.DAT OUTDIR      # regions + flat image + ELF
"""
from __future__ import annotations

import hashlib
import json
import struct
import sys
from pathlib import Path

DAT_SIZE = 25887752
DAT_SHA256 = "bfa394d40b7e9cdda2fd78ac1e5ebe21dbe1e41dbb1d6cc615b88d6c10295897"

# name, DAT offset, stored size, encoding, load address, decoded size, decoded SHA-256
REGIONS = [
    ("loader",        0x00825C, 262144,  "raw",     0x00000000, 262144,
     "bfc189330c48126905cb104642cbd64465e090679e402b91f9b4e76e3f896d22"),
    ("kernel-0",      0x04825C, 53952,   "raw",     0x00040000, 53952,
     "3e80d68d6c31008198ad57cf9cec626effb41410523826bb1a2313f65661b315"),
    ("kernel-1",      0x05825C, 53920,   "raw",     0x000D0000, 53920,
     "3f8d1e1f1710c9e9a6f2652b21ab5aba535239a9b7fd854f77de1041665cf9b1"),
    ("section-table", 0x0C825C, 1024,    "raw",     0x005A4000, 1024,
     "ab8ed1c08edbf93d18644da104699fddcc6a71ebd915be83b6b254d7f55d2867"),
    ("row-0",         0x0CC25C, 995921,  "method4", 0x005A4400, 2004352,
     "9c7ed863c46aa38e809a7c5d3681ab513f390ad0bfef214a5f53e1f59265aa58"),
    ("row-2",         0x1C025C, 4025933, "method4", 0x00DE0000, 7244576,
     "4a8952e1ac7eb5ebd3a443fc0975089500ca4074f76747c8eaf9df283dfc44b7"),
    ("row-6",         0x77425C, 1909924, "raw",     0x00130000, 1909924,
     "5f6eb115fce37a3e2545b4e1ee793f416e3c80dedad20e5e67df546a53f36adc"),
    ("row-7",         0xCB025C, 480848,  "raw",     0x00344000, 480848,
     "c94074ddd21ffca18e61c326703746b46379b00faadca7e4910280b09a7e524b"),
]
# Zero-initialised areas (not stored in the update).
BSS = [("row-1", 0x0078D980, 3190176), ("row-4", 0x014C8B20, 2792000)]
IMAGE_SIZE = 24585568  # fujimod plan size: highest initialised or BSS address


class FirmwareError(Exception):
    pass


def load_dat(path: str | Path) -> bytes:
    """Return the XOR 0xFF view of the whole file after checking its identity."""
    raw = Path(path).read_bytes()
    if len(raw) != DAT_SIZE:
        raise FirmwareError(f"size {len(raw)} is not the X10 2.01 update ({DAT_SIZE})")
    digest = hashlib.sha256(raw).hexdigest()
    if digest != DAT_SHA256:
        raise FirmwareError(f"SHA-256 {digest} is not the official X10 2.01 update")
    return bytes(b ^ 0xFF for b in raw)


def decode_method4(stream: bytes) -> bytes:
    """Decode one method-4 stream (20-byte header included), already XOR-inverted.

    Header: unpacked size, packed size (INCLUDING the header on this generation),
    page count, page size 0x4000, method 4. Tokens: 00..7F = literal run of N
    bytes; 80..FF + B = copy (B & 15) bytes from ((T & 0x7F) << 4 | B >> 4) back.
    """
    unpacked, packed, pages, page_size, method = struct.unpack_from("<5I", stream, 0)
    if page_size != 0x4000 or method != 4:
        raise FirmwareError("not a method-4 stream")
    if pages != (packed + 0x3FFF) // 0x4000 or not 20 <= packed <= len(stream):
        raise FirmwareError("method-4 header is inconsistent")
    body = stream[20:packed]
    out = bytearray()
    pos = 0
    n = len(body)
    while pos < n:
        t = body[pos]
        pos += 1
        if t < 0x80:
            if t == 0 or pos + t > n:
                raise FirmwareError(f"bad literal at {pos + 19:#x}")
            out += body[pos:pos + t]
            pos += t
        else:
            if pos >= n:
                raise FirmwareError(f"truncated match at {pos + 19:#x}")
            b = body[pos]
            pos += 1
            dist = ((t & 0x7F) << 4) | (b >> 4)
            length = b & 15
            if not length or not 0 < dist <= len(out):
                raise FirmwareError(f"bad match at {pos + 18:#x}")
            start = len(out) - dist
            for i in range(length):
                out.append(out[start + i])
        if len(out) > unpacked:
            raise FirmwareError("output exceeds declared size")
    if len(out) != unpacked:
        raise FirmwareError(f"decoded {len(out)} bytes, header declares {unpacked}")
    return bytes(out)


def regions(view: bytes):
    """Yield (name, load address, decoded bytes) with every hash checked."""
    for name, off, size, enc, addr, dsize, sha in REGIONS:
        blob = view[off:off + size]
        if enc == "method4":
            blob = decode_method4(blob)
        if len(blob) != dsize:
            raise FirmwareError(f"{name}: size {len(blob)} != {dsize}")
        if sha and hashlib.sha256(blob).hexdigest() != sha:
            raise FirmwareError(f"{name}: decoded SHA-256 mismatch")
        yield name, addr, blob


def flat_image(view: bytes) -> bytearray:
    image = bytearray(IMAGE_SIZE)
    for name, addr, blob in regions(view):
        if any(image[addr:addr + len(blob)]):
            raise FirmwareError(f"{name} overlaps an earlier region")
        image[addr:addr + len(blob)] = blob
    return image


# Code/data boundaries inside regions, found by instruction density (see x10db.CODE).
CODE_END = {"row-0": 0x006CC400, "row-2": 0x012CB8E0}
DATA_ONLY = {"section-table", "row-6", "row-7"}


def split_segments(segs):
    """Yield (name, address, bytes, flags): 5 = R+X code, 6 = R+W data."""
    for name, addr, blob in segs:
        if name in DATA_ONLY:
            yield name, addr, blob, 6
        elif name in CODE_END:
            cut = CODE_END[name] - addr
            yield name + ".text", addr, blob[:cut], 5
            yield name + ".data", addr + cut, blob[cut:], 6
        else:
            yield name, addr, blob, 5


def write_elf(path: Path, segs: list[tuple[str, int, bytes]], bss: list[tuple[str, int, int]]) -> None:
    """Minimal ARM32 little-endian ET_EXEC with one PT_LOAD per region, for Ghidra/IDA."""
    ehsize, phentsize = 52, 32
    parts = list(split_segments(segs))
    phnum = len(parts) + len(bss)
    offset = ehsize + phentsize * phnum
    ph = b""
    body = b""
    for _, addr, blob, flags in parts:
        ph += struct.pack("<8I", 1, offset + len(body), addr, addr, len(blob), len(blob), flags, 4)
        body += blob + b"\0" * (-len(blob) % 4)
    for _, addr, size in bss:
        ph += struct.pack("<8I", 1, offset + len(body), addr, addr, 0, size, 6, 4)
    eh = b"\x7fELF" + bytes([1, 1, 1, 0]) + b"\0" * 8
    eh += struct.pack("<HHIIIIIHHHHHH", 2, 40, 1, 0, ehsize, 0, 0x05000000, ehsize, phentsize, phnum, 0, 0, 0)
    path.write_bytes(eh + ph + body)


def main(argv: list[str]) -> int:
    if len(argv) < 3 or argv[1] not in ("verify", "extract"):
        print(__doc__)
        return 2
    view = load_dat(argv[2])
    segs = list(regions(view))
    report = [{"name": n, "address": f"{a:#010x}", "size": len(b),
               "sha256": hashlib.sha256(b).hexdigest()} for n, a, b in segs]
    if argv[1] == "extract":
        out = Path(argv[3])
        (out / "regions").mkdir(parents=True, exist_ok=True)
        for n, a, b in segs:
            (out / "regions" / f"{a:08x}_{n}.bin").write_bytes(b)
        (out / "x10_201_ram.bin").write_bytes(flat_image(view))
        write_elf(out / "x10_201.elf", segs, BSS)
        (out / "regions.json").write_text(json.dumps(report, indent=1) + "\n")
    print(json.dumps(report, indent=1))
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main(sys.argv))
    except FirmwareError as error:
        raise SystemExit(f"error: {error}")
