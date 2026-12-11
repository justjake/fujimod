"""SHA-bound module placement checks, including original startup stacks.

Recovery recipe region/BSS exclusions alone miss stacks initialized by ARM
entry57978. This is a static exclusion check; runtime byte checks remain needed.
"""

import hashlib
import struct
from typing import NotRequired, TypedDict

STOCK_SHA = "ed400cde0abfb07bd54a9aeb9a99f1d993843c47d29f3c71732edd0ed0d5f172"
SETUPS = [
    ("irq", 0x579B0),
    ("abort", 0x579D0),
    ("undefined", 0x579F0),
    ("system", 0x57A10),
    ("supervisor", 0x57A30),
]


class PlanSource(TypedDict):
    decoded_size: int


class PlanRegion(TypedDict):
    name: str
    address: int
    size: NotRequired[int]
    source: NotRequired[PlanSource]


class Plan(TypedDict):
    size: int
    regions: list[PlanRegion]
    bss: NotRequired[list[PlanRegion]]


class StartupStack(TypedDict):
    name: str
    start: int
    end: int
    cores: int
    bytes_per_core: int
    setup_pc: int
    size_pointer: int


class ModulePlacement(TypedDict):
    address: str
    end: str
    bytes: int
    startup_stacks: list[StartupStack]
    static_exclusions_passed: bool
    limitations: list[str]


def startup_stacks(stock: bytes) -> list[StartupStack]:
    if hashlib.sha256(stock).hexdigest() != STOCK_SHA:
        raise ValueError("Unknown X-Pro2 startup image")
    result: list[StartupStack] = []
    for mode, pc in SETUPS:
        first, second = struct.unpack_from("<2I", stock, pc)
        assert first & 0xFFFFF000 == 0xE59F1000 and second & 0xFFFFF000 == 0xE59F2000
        base = struct.unpack_from("<I", stock, pc + 8 + (first & 0xFFF))[0]
        size_pointer = struct.unpack_from("<I", stock, pc + 12 + (second & 0xFFF))[0]
        size = struct.unpack_from("<I", stock, size_pointer)[0]
        assert size == 0x800
        result.append({
            "name": mode,
            "start": base,
            "end": base + 2 * size,
            "cores": 2,
            "bytes_per_core": size,
            "setup_pc": pc,
            "size_pointer": size_pointer,
        })
    return result


def check_module_allocation(
    stock: bytes, plan: Plan, start: int, end: int
) -> ModulePlacement:
    if not 0 <= start < end <= plan["size"]:
        raise ValueError("Module outside resident image")
    if any(stock[start:end]):
        raise ValueError("Module allocation is not stock zero space")
    blocked = []
    for region in [*plan["regions"], *plan.get("bss", [])]:
        size = region["size"] if "size" in region else region["source"]["decoded_size"]
        blocked.append((region["address"], region["address"] + size, region["name"]))
    stacks = startup_stacks(stock)
    # Reserve the entire early-stack envelope, including its inter-mode gap.
    blocked.append((
        min(s["start"] for s in stacks),
        max(s["end"] for s in stacks),
        "early CPU stacks",
    ))
    blocked.extend([
        (0x103000, 0x103600, "resident entry stub"),
        (0x103800, 0x103920, "opacity helper"),
        (0x103B00, 0x103B10, "opacity state"),
        (0x104000, 0x1E0000, "resident patch table and source blobs"),
    ])
    for a, b, name in blocked:
        if start < b and a < end:
            raise ValueError(f"Module overlaps {name}: {a:#x}..{b:#x}")
    return {
        "address": hex(start),
        "end": hex(end),
        "bytes": end - start,
        "startup_stacks": stacks,
        "static_exclusions_passed": True,
        "limitations": [
            "Runtime virtual mapping and byte preservation still require verification"
        ],
    }
