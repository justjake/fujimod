"""Reconstruct the X-A3 2.22 main executable for static analysis."""

import argparse
import hashlib
import struct
from pathlib import Path

from build_xa3_ipl_elf import FIRMWARE_SHA256, build_elf
from inspect_xa3_firmware import inspect


ROM_BASE = 0x10000000
SECTION_TABLE = 0x1000
DESCRIPTOR = struct.Struct("<6I")


def decode_lzss(packed, size):
    # Sanyo LENGTH= LZSS profile documented by tiredboffin/fffw.
    ring = bytearray(4096)
    cursor = len(ring) - 18
    result = bytearray()
    pos = 0
    try:
        while len(result) < size:
            flags = packed[pos]
            pos += 1
            for bit in range(8):
                if len(result) >= size:
                    break
                if flags & (1 << bit):
                    value = packed[pos]
                    pos += 1
                    result.append(value)
                    ring[cursor] = value
                    cursor = (cursor + 1) & 0xFFF
                else:
                    low, high = packed[pos], packed[pos + 1]
                    pos += 2
                    source = low | ((high & 0xF0) << 4)
                    for index in range((high & 0xF) + 3):
                        value = ring[(source + index) & 0xFFF]
                        result.append(value)
                        ring[cursor] = value
                        cursor = (cursor + 1) & 0xFFF
    except IndexError as error:
        raise ValueError("Truncated LZSS data") from error

    if len(result) != size or packed[pos:] != b"\xff":
        raise ValueError("Unexpected LZSS output length or section trailer")
    return bytes(result)


def read_descriptors(payload):
    descriptors = {}
    offset = SECTION_TABLE
    while offset:
        if offset in descriptors or not SECTION_TABLE <= offset < 0x1700:
            raise ValueError(f"Invalid main image descriptor link {offset:#x}")
        current = offset
        offset, name_start, address, size, attributes, target = DESCRIPTOR.unpack_from(payload, current)
        if name_start != current + DESCRIPTOR.size:
            raise ValueError(f"Invalid descriptor name offset at {current:#x}")
        name = payload[name_start:payload.index(b"\0", name_start, 0x1700)].decode("ascii")
        descriptors[current] = (name, address, size, attributes, target)
    return descriptors


def main_sections(payload):
    descriptors = read_descriptors(payload)
    by_name = {record[0]: record for record in descriptors.values()}
    sections = []
    for name in (".vector", ".itcm", ".secinfo", ".syscall", ".text", ".rodata", ".data"):
        _, source, length, _, target = by_name[".ROM" + name]
        target_name, address, size, attributes, _ = descriptors[target]
        if target_name != name:
            raise ValueError(f"ROM descriptor targets {target_name} instead of {name}")
        start = source - ROM_BASE
        if not 0 <= start <= len(payload) - length:
            raise ValueError(f"Invalid source range for {name}")
        data = payload[start:start + length]
        if name in (".text", ".rodata", ".data"):
            data = decode_lzss(data, size)
        if len(data) != size:
            raise ValueError(f"Size mismatch for {name}")
        flags = 2 | ((attributes & 8) >> 3) | ((attributes & 1) << 2)
        sections.append((name, address, size, flags, data))
    return sections


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("firmware", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    try:
        firmware = args.firmware.read_bytes()
        if hashlib.sha256(firmware).hexdigest() != FIRMWARE_SHA256:
            raise ValueError("Expected the verified X-A3 2.22 image")
        _, _, _, start, end, _, _ = inspect(firmware)[0]
        payload = firmware[start:end]
        entry = struct.unpack_from("<I", payload, 0x20)[0]
        elf = build_elf(main_sections(payload), entry)
        with args.output.open("xb") as output:
            output.write(elf)
    except (OSError, ValueError, KeyError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
