"""Print and validate the container layout of an X-A3 firmware image."""

import argparse
import hashlib
import re
from pathlib import Path


HEADER = re.compile(rb"LENGTH=(?P<size>[0-9]+) +C5931 VER=C5931-v[0-9]+[ -~]*\r\n")
PAYLOAD_ALIGNMENT = 0x100


def inspect(image):
    first_header = HEADER.match(image)
    if first_header is None:
        raise ValueError("Expected an X-A3 C5931 header at offset 0")

    section_names = first_header[0].split(b" SUM=", 1)[-1].split()[1:]
    if section_names != [b"ND1", b"IPL", b"PTBL", b"A9262"]:
        raise ValueError("Unexpected section list in the first header")

    offset = 0
    rows = []
    for name in [b"", *section_names]:
        marker = name + b" " if name else b""
        header_start = offset + len(marker)
        header = HEADER.match(image, header_start)
        if image[offset:header_start] != marker or header is None:
            raise ValueError(f"Invalid section marker or header at {offset:#x}")

        payload_start = ((header.end() + PAYLOAD_ALIGNMENT - 1)
                         // PAYLOAD_ALIGNMENT * PAYLOAD_ALIGNMENT)
        if image[header.end():payload_start] != b" " * (payload_start - header.end()):
            raise ValueError(f"Invalid header padding at {header_start:#x}")

        size = int(header["size"])
        payload_end = payload_start + size
        if size == 0 or payload_end > len(image):
            raise ValueError(f"Invalid payload length at {header_start:#x}")

        rows.append((name.decode() or "(first)", offset, header_start,
                     payload_start, payload_end, size, header[0].decode().strip()))
        offset = payload_end

    if offset != len(image):
        raise ValueError(f"Unexpected trailing bytes at {offset:#x}")
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("firmware", type=Path)
    args = parser.parse_args()
    try:
        image = args.firmware.read_bytes()
        rows = inspect(image)
    except (OSError, ValueError) as error:
        parser.exit(1, f"{error}\n")

    print(f"SHA-256: {hashlib.sha256(image).hexdigest()}")
    print("section\tblock_start\theader_start\tpayload_start\tpayload_end_exclusive\tsize\theader")
    for name, block, header, start, end, size, line in rows:
        print(f"{name}\t{block:#010x}\t{header:#010x}\t{start:#010x}\t{end:#010x}\t{size}\t{line}")


if __name__ == "__main__":
    main()
