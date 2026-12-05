"""X-Processor Pro ROM-to-SD start on the native XPP graph, from local ROM and card inputs."""

import json
import os
from pathlib import Path

import pytest
from fujimod._native import emulator as native

ROM = os.environ.get("FUJIMOD_XPP_ROM")
CARD = os.environ.get("FUJIMOD_XPP_CARD")
TERMINAL = int(os.environ.get("FUJIMOD_XPP_TERMINAL", "0"), 0)
RAM = 0x20000000
ROM_BASE = 0xFFF00000
ROM_SIZE = 0x8000
CBAR = 0xFFFF0000


def boot_board(
    rom: str, files: dict[str, bytes], terminal: int, *, strict: bool = False
) -> native.Board:
    # GFX 50R wiring from the Agate ROM-to-card-loader execution record.
    bus_bases = list(range(0xFF242000, 0xFF249000, 0x1000))
    memory_port_bases = [0xFF142000, 0xFF143000, 0xFF147000, 0xFF148000]
    register_bases = [0xFFF0A000, 0xFFF10000, 0xFFF0E000, 0xFF000000]
    selector, clock, ddr, remap = register_bases
    sd = 0xFFF92000
    gpio = 0xFFF0C000

    def views(rows: list[tuple[int, int, int, int]]) -> list[dict[str, int]]:
        return [
            dict(address=address, physical=physical, size=size, permissions=permissions)
            for address, physical, size, permissions in rows
        ]

    def cores(mappings: list[dict[str, int]]) -> list[dict[str, int]]:
        return [dict(mapping, core=core) for core in range(2) for mapping in mappings]

    low_rom = views([(0, ROM_BASE, ROM_SIZE, 5)])
    low_ram = views([(0, 0, ROM_SIZE, 7)])
    fixed = views([
        (ROM_SIZE, ROM_SIZE, RAM - ROM_SIZE, 7),
        (0x40000000, 0, RAM, 7),
        (ROM_BASE, ROM_BASE, ROM_SIZE, 5),
        (0xFFF0D000, 0xFFF0D000, 0x1000, 7),
    ])
    low_rom_bus = [dict(mapping, permissions=1) for mapping in low_rom]
    low_ram_bus = [dict(mapping, permissions=3) for mapping in low_ram]
    execution = dict(
        processors=[
            dict(
                model="cortex-a7",
                registers=[[{"Arm32": {"R": 15}}, ROM_BASE]],
                released=True,
            )
            for _ in range(2)
        ],
        ram=[
            dict(base=0, size=RAM),
            dict(base=ROM_BASE, size=ROM_SIZE),
            dict(base=0xFFF0D000, size=0x1000),
        ],
        mappings=cores(low_rom + fixed),
        dma_mappings=low_rom_bus
        + [dict(mapping, permissions=mapping["permissions"] & 3) for mapping in fixed],
        decoders=[
            dict(
                initial=0,
                choices=[
                    dict(processors=cores(low_rom), dma=low_rom_bus),
                    dict(processors=cores(low_ram), dma=low_ram_bus),
                ],
            )
        ],
        peripherals=[
            dict(core=core, address=base, physical=base, size=0x1000)
            for core in range(2)
            for base in [
                *register_bases,
                *bus_bases,
                *memory_port_bases,
                sd,
                gpio,
                CBAR + 0x1000,
                CBAR + 0x2000,
            ]
        ],
        instructions_per_tick=[1, 1],
    )
    devices = dict(
        kind="xpp",
        cpus=[
            dict(mpidr=0x80000000 | core, configuration_base=CBAR, cycles_per_tick=64)
            for core in range(2)
        ],
        gic=dict(distributor=CBAR + 0x1000, cpu_interface=CBAR + 0x2000, lines=512),
        nodes=[
            dict(
                name="boot",
                model=dict(
                    kind="boot",
                    keys=["boot-from-card"],
                    options=dict(
                        selector_base=selector,
                        clock_base=clock,
                        ddr_base=ddr,
                        remap_base=remap,
                        bus_bases=bus_bases,
                        memory_port_bases=memory_port_bases,
                        decoder=0,
                        normal_selector=0x18,
                        card_selector=0,
                        settle_ticks=2,
                        refresh_level=0,
                    ),
                ),
            ),
            dict(
                name="gpio",
                model=dict(
                    kind="gpio",
                    base=gpio,
                    options=dict(input_levels=[0xFFFF] * 16),
                ),
            ),
            dict(
                name="sd",
                model=dict(
                    kind="sd",
                    options=dict(
                        base=sd,
                        register_offset=0x200,
                        transfer_ticks=16,
                        clock_ticks=2,
                        reset_ticks=2,
                        rca=1,
                        ram_bytes=RAM,
                    ),
                    format=dict(
                        sectors=0x800000,
                        max_dirty_sectors=524288,
                        partition_start=2048,
                        sectors_per_cluster=64,
                        label="RECOVERY",
                        read_only_files=[],
                    ),
                    files={name: name for name in files},
                ),
            ),
        ],
    )
    board = native.Board(
        json.dumps(execution),
        json.dumps(devices),
        "{}",
        files,
        {},
        execution_mode="strict" if strict else "discovery",
    )
    board.physical_write(ROM_BASE, Path(rom).read_bytes()[:ROM_SIZE])
    board.input_level("boot-from-card", True)
    board.watch_pcs([0, terminal])
    return board


def card_inputs(directory: str) -> dict[str, bytes]:
    return {
        name: (Path(directory) / name).read_bytes()
        for name in ("ffsys.bin", "ffboot.bin")
    }


@pytest.mark.skipif(
    not (ROM and CARD and TERMINAL),
    reason="needs FUJIMOD_XPP_ROM, FUJIMOD_XPP_CARD and FUJIMOD_XPP_TERMINAL",
)
def test_rom_loads_card_image_and_reaches_its_terminal_loop() -> None:
    assert ROM and CARD
    files = card_inputs(CARD)
    board = boot_board(ROM, files, TERMINAL)
    reached: set[tuple[int, int]] = set()
    for _ in range(300):
        board.run(100_000, 1000, None, None)
        assert json.loads(board.failure()) is None
        reached = {(row["core"], row["pc"]) for row in json.loads(board.pc_entries())}
        if (0, TERMINAL) in reached:
            break
    assert (0, 0) in reached and (0, TERMINAL) in reached
    ffboot = files["ffboot.bin"]
    assert bytes(board.physical_read(0, len(ffboot))) == ffboot


@pytest.mark.skipif(
    not (ROM and CARD) or TERMINAL != 0,
    reason="needs FUJIMOD_XPP_ROM and FUJIMOD_XPP_CARD for a firmware startup image",
)
def test_rom_loads_firmware_image_through_the_reset_vector() -> None:
    assert ROM and CARD
    files = card_inputs(CARD)
    ffboot = files["ffboot.bin"]
    assert len(ffboot) >= 0x24
    reset_entry = int.from_bytes(ffboot[0x20:0x24], "little")
    assert 0 < reset_entry < len(ffboot) and reset_entry % 4 == 0
    board = boot_board(ROM, files, reset_entry, strict=True)
    milestones: dict[tuple[int, int], int] = {}
    for _ in range(600):
        board.run(50_000, 1000)
        assert json.loads(board.failure()) is None
        milestones = {
            (entry["core"], entry["pc"]): sum(entry["instructions"])
            for entry in json.loads(board.pc_entries())
        }
        if (0, reset_entry) in milestones:
            break
    handoff = milestones[(0, 0)]
    assert milestones[(0, reset_entry)] == handoff + 1

    # Replay to the reset-vector instruction, before the reset handler can
    # clear memory or modify any of the bytes we want to check.
    replay = boot_board(ROM, files, reset_entry, strict=True)
    replay.run(handoff, 1000)
    assert json.loads(replay.failure()) is None
    assert sum(replay.instructions) == handoff
    assert all(entry["pc"] != reset_entry for entry in json.loads(replay.pc_entries()))
    assert bytes(replay.physical_read(0, len(ffboot))) == ffboot
