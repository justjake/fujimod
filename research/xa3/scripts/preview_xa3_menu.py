"""Extract the X-A3 2.22 shooting-menu labels or generate an offline preview."""

import argparse
import hashlib
import json
import re
import struct
import unicodedata
from pathlib import Path

from build_xa3_ipl_elf import FIRMWARE_SHA256
from build_xa3_main_elf import main_sections
from inspect_xa3_firmware import inspect


SECTOR_SIZE = 0x200
LANGUAGE_DIRECTORY = 3 * SECTOR_SIZE
MENU_TABLE = 0x00B9FF0C
MENU_RECORD_SIZE = 0x1C
MENU_RECORD_COUNT = 64
SHOOTING_MENU_TITLE = 0x013B


def menu_resources(main_payload):
    sections = main_sections(main_payload)
    _, address, _, _, rodata = next(section for section in sections if section[0] == ".rodata")
    table = MENU_TABLE - address
    resources = [{"index": None, "resource_id": SHOOTING_MENU_TITLE}]
    for index in range(MENU_RECORD_COUNT):
        number, resource_id = struct.unpack_from("<II", rodata, table + MENU_RECORD_SIZE * index)
        if number != index:
            raise ValueError(f"Menu record index abnormal ({index}).")
        if resource_id < 0x8000:
            resources.append({"index": index, "resource_id": resource_id})
    return resources


def language_sections(nd1):
    directory = LANGUAGE_DIRECTORY
    relative_sector, = struct.unpack_from("<H", nd1, directory + 4)
    origin = (relative_sector - 0x20) * SECTOR_SIZE
    end = directory + SECTOR_SIZE
    for relative_start, sector_count in struct.iter_unpack("<II", nd1[directory + 8:end]):
        if relative_start == sector_count == 0:
            break
        start = origin + relative_start * SECTOR_SIZE
        stop = start + sector_count * SECTOR_SIZE
        if not 0 <= start < start + 2 * SECTOR_SIZE <= stop <= len(nd1):
            raise ValueError("ND1 language block range is abnormal.")
        yield nd1[start:stop]


def language_labels(block, resources):
    metadata = block[SECTOR_SIZE:2 * SECTOR_SIZE]
    match = re.search(rb"\bLANG=([A-Z]{3})\b", metadata)
    if not match:
        raise ValueError("ND1 language block lacks a language code.")
    language = match[1].decode("ascii")
    origin_sector, = struct.unpack_from("<H", block, 0x0C)
    count_sector, = struct.unpack_from("<H", block, 0x74)
    table_sector, = struct.unpack_from("<H", block, 0x84)
    origin = (1 + origin_sector) * SECTOR_SIZE
    table = origin + table_sector * SECTOR_SIZE
    count, = struct.unpack_from("<I", block, origin + count_sector * SECTOR_SIZE)
    strings = table + 4 * count
    if not table < strings < len(block):
        raise ValueError(f"{language} text table out of range.")

    labels = []
    for resource in resources:
        resource_id = resource["resource_id"]
        if resource_id >= count:
            raise ValueError(f"{language} is missing resource 0x{resource_id:04X}.")
        offset, = struct.unpack_from("<I", block, table + 4 * resource_id)
        start = table + offset
        if not strings <= start < len(block) or offset % 2:
            raise ValueError(f"{language} resource 0x{resource_id:04X} offset is invalid.")
        for stop in range(start, len(block), 2):
            if block[stop:stop + 2] == b"\0\0":
                break
        else:
            raise ValueError(f"{language} resource 0x{resource_id:04X} lacks a terminator.")
        raw = block[start:stop].decode("utf-16le")
        text = "".join(ch for ch in raw if unicodedata.category(ch) != "Co").strip()
        labels.append({"text": text, "raw": raw})
    return language, labels


def language_glyphs(block, language):
    origin = (1 + struct.unpack_from("<H", block, 0x0C)[0]) * SECTOR_SIZE
    codes, count_at, records, records_end = (
        origin + sector * SECTOR_SIZE
        for sector in (struct.unpack_from("<H", block, field)[0]
                       for field in (0x3C, 0x44, 0x54, 0x5C))
    )
    count, = struct.unpack_from("<I", block, count_at)
    if not count or not (codes + count * 2 <= count_at < records
                         and records + count * 4 < records_end <= len(block)):
        raise ValueError(f"{language} ND1 glyph table range is abnormal.")
    codepoints = struct.unpack_from(f"<{count}H", block, codes)
    offsets = struct.unpack_from(f"<{count}I", block, records)
    if tuple(sorted(set(codepoints))) != codepoints:
        raise ValueError(f"{language} ND1 glyph code point order is abnormal.")
    limits = (*offsets[1:], records_end - records)
    for offset, limit in zip(offsets, limits):
        start = records + offset
        if not count * 4 <= offset < limit <= records_end - records or offset + 5 > limit:
            raise ValueError(f"{language} ND1 glyph record is out of range.")
        tag = block[start]
        size = int.from_bytes(block[start + 1:start + 3], "big")
        if tag not in (0x80, 0x81) or not 5 <= size <= limit - offset:
            raise ValueError(f"{language} ND1 glyph record is invalid.")
    return codepoints


def extract_catalog(firmware):
    if hashlib.sha256(firmware).hexdigest() != FIRMWARE_SHA256:
        raise ValueError("Requires the verified Fujifilm X-A3 2.22 firmware FWUP0011.DAT.")
    main, nd1, *_ = inspect(firmware)
    resources = menu_resources(firmware[main[3]:main[4]])
    languages = {}
    glyphs = {}
    for block in language_sections(firmware[nd1[3]:nd1[4]]):
        language, labels = language_labels(block, resources)
        if language in languages:
            raise ValueError(f"ND1 duplicate language code {language}.")
        languages[language] = labels
        glyphs[language] = language_glyphs(block, language)
    if not languages:
        raise ValueError("ND1 language block not found.")
    return {"resources": resources, "languages": languages, "nd1_glyphs": glyphs}


def read_overrides(path, catalog):
    edits = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(edits, dict):
        raise ValueError("The modification file must contain a JSON object organized by language.")
    positions = {
        f"0x{resource['resource_id']:04X}": index
        for index, resource in enumerate(catalog["resources"])
    }
    overrides = {}
    for language, labels in edits.items():
        if language not in catalog["languages"] or not isinstance(labels, dict):
            raise ValueError(f"Invalid language or data in the modification file ({language}).")
        for resource, text in labels.items():
            if resource not in positions or not isinstance(text, str):
                raise ValueError(f"{language} modification is invalid ({resource}).")
            original = catalog["languages"][language][positions[resource]]["text"]
            if text != original:
                overrides.setdefault(language, {})[resource] = text
    return overrides


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("firmware", type=Path)
    parser.add_argument("output", type=Path, help="HTML or JSON output file")
    parser.add_argument("--overrides", type=Path, help="Text modification JSON exported from the preview page")
    args = parser.parse_args()
    if args.output.suffix.lower() not in (".html", ".json"):
        parser.error("Output file extension must be .html or .json.")
    try:
        catalog = extract_catalog(args.firmware.read_bytes())
        if args.overrides:
            catalog["overrides"] = read_overrides(args.overrides, catalog)
        data = json.dumps(catalog, ensure_ascii=False, separators=(",", ":"))
        if args.output.suffix.lower() == ".html":
            template = Path(__file__).with_name("xa3-menu-preview.template.html")
            data = template.read_text(encoding="utf-8").replace(
                "__XA3_MENU_DATA__", data.replace("<", "\\u003c"), 1
            )
        with args.output.open("x", encoding="utf-8") as output:
            output.write(data + "\n")
    except (OSError, ValueError, struct.error) as error:
        parser.exit(1, f"{error}\n")
    print(f"Generated {args.output} ({len(catalog['languages'])} languages).")


if __name__ == "__main__":
    main()
