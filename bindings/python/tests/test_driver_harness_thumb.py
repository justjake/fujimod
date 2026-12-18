"""Thumb entries, breakpoints and interworking returns in isolated ARM calls."""

import struct
from collections.abc import Generator

import pytest
from fujimod.emulator import Definition, make_board
from fujimod.emulator.driver_harness import CallContext, DriverHarness
from fujimod.emulator.harness_inputs import CallerLayout, CodeImage, HarnessInputs
from fujimod.emulator.harness_memory import MemoryLayout
from fujimod.emulator.routine_board import RoutineBoard

CODE = 0x10000
RETURN = 0x1FF00
ARM_CALLS_THUMB = CODE  # push {r4,lr}; blx THUMB_CALLEE; add r0,r0,#1; pop {r4,pc}
THUMB_CALLS_THUMB = (
    CODE + 0x20
)  # push {r4,lr}; bl THUMB_CALLEE; adds r0,#1; pop {r4,pc}
THUMB_CALLS_ARM = CODE + 0x30  # push {r4,lr}; blx ARM_CALLEE; adds r0,#1; pop {r4,pc}
THUMB_CALLEE = CODE + 0x40  # movs r0,#7; bx lr
ARM_CALLEE = CODE + 0x60  # mov r0,#7; bx lr
THUMB_LEAF = CODE + 0x70  # movs r0,#42; bx lr
T = 0x20


def arm(*words: int) -> bytes:
    return struct.pack("<" + "I" * len(words), *words)


def thumb(*halfwords: int) -> bytes:
    return struct.pack("<" + "H" * len(halfwords), *halfwords)


def arm_blx(at: int, target: int) -> bytes:
    offset = target - (at + 8)
    return arm(0xFA000000 | (offset >> 1 & 1) << 24 | (offset >> 2 & 0xFFFFFF))


def thumb_bl(at: int, target: int, *, exchange: bool = False) -> bytes:
    offset = target - ((at + 4) & ~3 if exchange else at + 4)
    sign = offset >> 24 & 1
    j1 = (offset >> 23 & 1 ^ 1) ^ sign
    j2 = (offset >> 22 & 1 ^ 1) ^ sign
    low = offset >> 1 & 0x7FF
    return thumb(
        0xF000 | sign << 10 | (offset >> 12 & 0x3FF),
        (0xC000 if exchange else 0xD000) | j1 << 13 | j2 << 11 | low,
    )


def program() -> bytes:
    code = bytearray(0x80)
    pieces = {
        ARM_CALLS_THUMB: arm(0xE92D4010)
        + arm_blx(ARM_CALLS_THUMB + 4, THUMB_CALLEE)
        + arm(0xE2800001, 0xE8BD8010),
        THUMB_CALLS_THUMB: thumb(0xB510)
        + thumb_bl(THUMB_CALLS_THUMB + 2, THUMB_CALLEE)
        + thumb(0x3001, 0xBD10),
        THUMB_CALLS_ARM: thumb(0xB510)
        + thumb_bl(THUMB_CALLS_ARM + 2, ARM_CALLEE, exchange=True)
        + thumb(0x3001, 0xBD10),
        THUMB_CALLEE: thumb(0x2007, 0x4770),
        ARM_CALLEE: arm(0xE3A00007, 0xE12FFF1E),
        THUMB_LEAF: thumb(0x202A, 0x4770),
    }
    for address, data in pieces.items():
        code[address - CODE : address - CODE + len(data)] = data
    return bytes(code)


class Labels:
    def entries(self, name: str) -> tuple[int, ...]:
        return (THUMB_LEAF | 1,) if name == "thumb_leaf" else ()

    def ranges(self, entry: int) -> tuple[tuple[int, int], ...] | None:
        return None

    def containing(self, address: int) -> tuple[int, str] | None:
        return None


@pytest.fixture
def harness() -> Generator[DriverHarness]:
    graph = {
        "processors": [
            {
                "model": "cortex-a7",
                "released": True,
                "registers": [],
                "mprofile": None,
                "rprofile": None,
            }
        ],
        "ram": [{"base": CODE, "size": 0x10000}],
        "mappings": [
            {
                "core": 0,
                "address": CODE,
                "physical": CODE,
                "size": 0x10000,
                "permissions": 7,
            }
        ],
        "dma_mappings": [],
        "peripherals": [],
        "decoders": [],
        "instructions_per_tick": [1, 1],
    }
    definition = Definition(execution=graph, devices={"kind": "none"}, assets=())
    with make_board(definition, {}) as board:
        caller = RoutineBoard(
            board,
            cpu_identity=(None,),
            device_graph={},
            input_manifest={"scene": {}, "assets": {}},
        )
        code = program()
        inputs = HarnessInputs(
            board=caller,
            memory=MemoryLayout((CODE, 0x20000), (), ()),
            images=(CodeImage("authored", CODE, code),),
            reserved_images=((CODE, CODE + len(code)),),
            caller=CallerLayout(RETURN, 0x1B000, (0x1C000, 0x1F000)),
            symbols=Labels(),
            observed_memory=((CODE, 0x20000),),
        )
        yield DriverHarness(inputs, ram_fixture=())


def register(result: dict[str, object], name: str) -> int:
    registers = result["registers"]
    assert isinstance(registers, dict)
    value = registers[name]
    assert type(value) is int
    return value


def returned(result: dict[str, object]) -> tuple[object, int]:
    assert result["failure"] is None
    assert result["returned"]
    return result["return_value"], register(result, "cpsr") & T


def test_thumb_entry_starts_in_thumb_state_and_returns_to_arm(
    harness: DriverHarness,
) -> None:
    result = harness.call(THUMB_LEAF | 1)
    assert returned(result) == (42, 0)
    assert result["entry"] == THUMB_LEAF
    assert result["instructions"] == 2
    assert returned(harness.call("thumb_leaf")) == (42, 0)


def test_thumb_entry_needs_its_bit_and_arm_entry_its_alignment(
    harness: DriverHarness,
) -> None:
    with pytest.raises(ValueError, match="aligned address"):
        harness.call(THUMB_LEAF + 2)
    with pytest.raises(ValueError, match="without the T bit"):
        harness.call(THUMB_LEAF | 1, cpsr=0xD3 | T)


def test_unstubbed_calls_interwork_natively(harness: DriverHarness) -> None:
    for entry in (ARM_CALLS_THUMB, THUMB_CALLS_THUMB | 1, THUMB_CALLS_ARM | 1):
        assert returned(harness.call(entry)) == (8, 0)


@pytest.mark.parametrize(
    ("entry", "callee", "caller_lr"),
    [
        (THUMB_CALLS_THUMB | 1, THUMB_CALLEE | 1, THUMB_CALLS_THUMB + 6 | 1),
        (ARM_CALLS_THUMB, THUMB_CALLEE | 1, ARM_CALLS_THUMB + 8),
        (THUMB_CALLS_ARM | 1, ARM_CALLEE, THUMB_CALLS_ARM + 6 | 1),
    ],
)
def test_stub_returns_interwork_like_bx_lr(
    harness: DriverHarness, entry: int, callee: int, caller_lr: int
) -> None:
    states = []

    def answer(context: CallContext) -> int:
        states.append((context.reg("lr"), context.reg("cpsr") & T))
        return 41

    assert harness.stub(callee, answer) == callee & ~1
    result = harness.call(entry)
    assert returned(result) == (42, 0)
    assert states == [(caller_lr, T if callee & 1 else 0)]
    assert result["breakpoints"] == [
        {
            "pc": callee & ~1,
            "label": f"{callee & ~1:#010x}",
            "kind": "stub",
            "args": (0, 0, 0, 0),
            "return_value": 41,
        }
    ]
    assert harness.unstub(callee) == callee & ~1
    assert returned(harness.call(entry)) == (8, 0)


def test_observers_and_stops_take_thumb_addresses(harness: DriverHarness) -> None:
    seen = []
    harness.observe(
        THUMB_CALLS_THUMB + 6 | 1, lambda context: seen.append(context.reg("r0"))
    )
    assert returned(harness.call(THUMB_CALLS_THUMB | 1)) == (8, 0)
    assert seen == [7]

    harness.remove(THUMB_CALLS_THUMB + 6 | 1)
    harness.observe(THUMB_CALLEE | 1, lambda context: context.ret(99))
    assert returned(harness.call(THUMB_CALLS_THUMB | 1)) == (100, 0)

    harness.clear_breakpoints()
    harness.stop_at(THUMB_CALLS_THUMB + 6 | 1)
    result = harness.call(THUMB_CALLS_THUMB | 1)
    assert not result["returned"] and result["failure"] is None
    assert result["stopped_at"] == THUMB_CALLS_THUMB + 6
    assert register(result, "r0") == 7 and register(result, "cpsr") & T


def test_thumb_return_address_ends_the_call_in_thumb_state(
    harness: DriverHarness,
) -> None:
    result = harness.call(THUMB_LEAF | 1, lr=THUMB_CALLS_THUMB + 6 | 1)
    assert returned(result) == (42, T)
    assert result["return_address"] == THUMB_CALLS_THUMB + 6
    with pytest.raises(ValueError, match="word-aligned ARM or a bit-0 Thumb"):
        harness.call(THUMB_LEAF | 1, lr=THUMB_CALLS_THUMB + 6)


def test_stub_refuses_an_unpredictable_arm_return(harness: DriverHarness) -> None:
    harness.stub(ARM_CALLEE, 1)
    result = harness.call(ARM_CALLEE, registers={"lr": THUMB_CALLS_THUMB + 6})
    assert not result["returned"]
    failure = result["failure"]
    assert isinstance(failure, dict)
    assert "neither a Thumb nor a word-aligned ARM" in str(failure["message"])
    assert failure["lr"] == hex(THUMB_CALLS_THUMB + 6)
    assert failure["breakpoint"] == hex(ARM_CALLEE)


def test_a_handler_that_moves_pc_fails_with_its_breakpoint(
    harness: DriverHarness,
) -> None:
    harness.observe(THUMB_CALLEE | 1, lambda context: context.set_reg("pc", ARM_CALLEE))
    result = harness.call(THUMB_CALLS_THUMB | 1)
    failure = result["failure"]
    assert isinstance(failure, dict)
    assert "changed PC" in str(failure["message"])
    assert failure["breakpoint"] == hex(THUMB_CALLEE)


def test_substitution_refuses_thumb_targets(harness: DriverHarness) -> None:
    for target in (THUMB_LEAF | 1, THUMB_LEAF + 2):
        with pytest.raises(ValueError, match="ARM instruction address"):
            harness.substitute(target, lambda context: None)
