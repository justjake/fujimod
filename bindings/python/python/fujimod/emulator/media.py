"""Create external card inputs through the Rust storage library."""

import json
from collections.abc import Iterable
from pathlib import Path

from fujimod._native import emulator as _native


def format_card(
    files: Iterable[tuple[str, bytes]] = (),
    *,
    sectors: int = 0x800000,
    partition_start: int = 8192,
    sectors_per_cluster: int = 64,
    label: str = "CAMERA",
    read_only: Iterable[str] = (),
    max_dirty_sectors: int = 1 << 21,
    filesystem: str = "fat32",
) -> _native.CardMedium:
    options = json.dumps(
        dict(
            sectors=sectors,
            max_dirty_sectors=max_dirty_sectors,
            partition_start=partition_start,
            sectors_per_cluster=sectors_per_cluster,
            label=label,
            read_only_files=list(read_only),
            filesystem=filesystem,
        )
    )
    return _native.CardMedium.formatted(options, list(files))


def load_card_image(
    path: str | Path,
    *,
    sectors: int = 0x1000000,
    max_dirty_sectors: int = 1 << 21,
) -> tuple[_native.CardMedium, dict[str, int | str]]:
    """Copy a bounded external raw image into a new, detached Rust medium."""
    path = Path(path)
    size = path.stat().st_size
    if not size or size % 512 or size > sectors * 512:
        raise ValueError("Raw card image must contain whole sectors within capacity")
    card = _native.CardMedium.blank(
        json.dumps(dict(sectors=sectors, max_dirty_sectors=max_dirty_sectors))
    )
    count = 0
    offset = 0
    with path.open("rb") as source:
        while block := source.read(1 << 20):
            if any(block):
                card.write_sectors(offset // 512, block)
                count += sum(any(block[i : i + 512]) for i in range(0, len(block), 512))
            offset += len(block)
    if offset != size:
        raise ValueError("Raw card image changed during import")
    return card, dict(
        path=str(path),
        bytes=size,
        sectors=size // 512,
        nonzero_sectors=count,
    )


def write_card_image(
    medium: _native.CardMedium, path: str | Path
) -> dict[str, int | str]:
    """Write a medium as a raw image of its full capacity, leaving unwritten sectors as holes.

    The file is created exclusively, so an existing image is never replaced.
    """
    path = Path(path)
    sectors = medium.sectors
    written = medium.sparse_sectors()
    with path.open("xb") as target:
        target.truncate(sectors * 512)
        for lba in sorted(written):
            target.seek(lba * 512)
            target.write(written[lba])
    return dict(
        path=str(path),
        bytes=sectors * 512,
        sectors=sectors,
        nonzero_sectors=sum(any(sector) for sector in written.values()),
    )
