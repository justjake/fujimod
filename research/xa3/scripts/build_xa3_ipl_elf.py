"""Create an ARM ELF for static analysis of the X-A3 2.22 IPL."""

import argparse
import hashlib
import struct
from pathlib import Path

from inspect_xa3_firmware import inspect


FIRMWARE_SHA256 = "d51108e476e1028a18472df2797c8d81a22736e0b90a48b02b0ddc278ba91fba"
DESCRIPTORS = 0xBF7C
RUNTIME_BASE = 0x23000000
RUNTIME_SOURCE = 0x4000
SECTION_NAMES = (
    ".vector", ".boot_text", ".boot_rodata", ".boot_data", ".ipl_version",
    ".text", ".rodata", ".data", ".bss", ".noinit", ".stack",
)


def read_sections(ipl):
    sections = []
    offset = DESCRIPTORS
    for expected_name in SECTION_NAMES:
        _, _, address, size, attributes, _ = struct.unpack_from("<6I", ipl, offset)
        name_start = offset + 24
        name_end = ipl.index(b"\0", name_start)
        name = ipl[name_start:name_end].decode("ascii")
        offset = (name_end + 4) & ~3
        if name != expected_name:
            raise ValueError(f"Unexpected IPL descriptor {name!r}")
        if not size:
            continue

        # ELF SHF_ALLOC, SHF_WRITE and SHF_EXECINSTR.
        flags = 2 | ((attributes & 8) >> 3) | ((attributes & 1) << 2)
        if name == ".vector":
            flags |= 4  # The first half contains the ARM exception entry instructions.
        data = None
        if not attributes & 4:
            source = address
            if address >= RUNTIME_BASE:
                source = RUNTIME_SOURCE + address - RUNTIME_BASE
            data = ipl[source:source + size]
            if len(data) != size:
                raise ValueError(f"IPL data outside the image for {name}")
        sections.append((name, address, size, flags, data))
    return sections


def build_elf(sections, entry):
    elf_header = struct.Struct("<16sHHIIIIIHHHHHH")
    program_header = struct.Struct("<8I")
    section_header = struct.Struct("<10I")
    image = bytearray(elf_header.size + len(sections) * program_header.size)
    names = bytearray(b"\0")
    headers = [bytes(section_header.size)]  # ELF section zero is reserved.

    for index, (name, address, size, flags, data) in enumerate(sections):
        name_offset = len(names)
        names.extend(name.encode("ascii") + b"\0")
        image.extend(b"\0" * (-len(image) % 4))
        offset = len(image)
        if data is not None:
            image.extend(data)
        # PT_LOAD uses PF_R/PF_W/PF_X. SHT_NOBITS sections consume no file bytes.
        permissions = 4 | ((flags & 1) << 1) | ((flags & 4) >> 2)
        program_header.pack_into(
            image, elf_header.size + index * program_header.size,
            1, offset, address, address, len(data or b""), size, permissions, 4,
        )
        headers.append(section_header.pack(
            name_offset, 1 if data is not None else 8, flags, address,
            offset, size, 0, 0, 4, 0,
        ))

    name_offset = len(names)
    names.extend(b".shstrtab\0")
    headers.append(section_header.pack(name_offset, 3, 0, 0, len(image), len(names), 0, 0, 1, 0))
    image.extend(names)
    image.extend(b"\0" * (-len(image) % 4))
    table_offset = len(image)
    image.extend(b"".join(headers))
    elf_header.pack_into(
        image, 0, b"\x7fELF\x01\x01\x01", 2, 40, 1, entry, elf_header.size,
        table_offset, 0x05000000, elf_header.size, program_header.size,
        len(sections), section_header.size, len(headers), len(headers) - 1,
    )
    return image


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("firmware", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    try:
        image = args.firmware.read_bytes()
        if hashlib.sha256(image).hexdigest() != FIRMWARE_SHA256:
            raise ValueError("Expected the verified X-A3 2.22 image")
        _, _, _, start, end, _, _ = next(row for row in inspect(image) if row[0] == "IPL")
        ipl = image[start:end]
        entry = struct.unpack_from("<I", ipl, 0x20)[0]  # Reset vector literal.
        elf = build_elf(read_sections(ipl), entry)
        with args.output.open("xb") as output:
            output.write(elf)
    except (OSError, ValueError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
