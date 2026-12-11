"""Synthetic instruction contracts for checked isolated AArch64 calls."""

import struct
from collections.abc import Callable
from typing import cast

import pytest
from fujimod.emulator import aarch64_harness
from fujimod.emulator.aarch64_harness import (
    Aarch64DriverHarness,
    Aarch64Image,
    Aarch64Inputs,
    HarnessResult,
    StubContext,
)
from fujimod.emulator.driver_harness import DriverHarness

BASE = 0x1_0000_0000
CODE, DATA, SP, RETURN = BASE + 0x1000, BASE + 0x4000, BASE + 0x9000, BASE + 0xB000


def failure(result: HarnessResult) -> str:
    value = result["failure"]
    assert value is not None
    return value


def words(*values: int) -> bytes:
    return struct.pack("<" + "I" * len(values), *values)


def harness(
    code: bytes,
    *,
    patches: tuple[tuple[int, bytes], ...] | list[tuple[int, bytes]] = (),
    fixture: list[tuple[int, bytes]] | None = None,
) -> Aarch64DriverHarness:
    image = Aarch64Image("code", CODE, code)
    inputs = Aarch64Inputs(
        images=(image,),
        stack=(SP - 0x1000, SP + 64),
        stack_pointer=SP,
        return_address=RETURN,
        scratch=(BASE + 0xC000, BASE + 0x10000),
    )
    result = DriverHarness(
        inputs, ram_fixture=fixture or [(DATA, bytes(32))], patches=patches
    )

    assert isinstance(result, Aarch64DriverHarness)
    return result


@pytest.mark.parametrize(
    "changes",
    [
        {"name": ""},
        {"name": "../code"},
        {"name": "x" * 129},
        {"address": -1},
        {"address": (1 << 64) - 1},
        {"address": True},
        {"data": b""},
        {"data": bytearray(4)},
        {"executable": 1},
    ],
)
def test_image_retains_name_byte_address_and_execution_checks(
    changes: dict[str, object],
) -> None:
    values = dict(name="code", address=CODE, data=words(0xD65F03C0))
    with pytest.raises(ValueError):
        cast(Callable[..., Aarch64Image], Aarch64Image)(**(values | changes))


def test_arguments_and_returns_preserve_all_64_bits() -> None:
    # Sum x0..x7, then return through x30.
    code = words(*(0x8B000000 | (r << 16) for r in range(1, 8)), 0xD65F03C0)
    with harness(code) as h:
        args = tuple(BASE + n for n in range(8))
        result = h.call(CODE, args=args, max_instructions=20)
        assert result["returned"] and result["return_value"] == sum(args)
        assert result["registers"]["sp"] == SP
        assert result["instructions"] == 8
        assert result["images"] == [
            {"name": "code", "address": CODE, "size": len(code)}
        ]
        assert result["ram_fixture"] == [{"address": DATA, "size": 32}]
        assert result["allowed_code"] == [[CODE, CODE + len(code)]]


def test_scalar_conversion_sqrt_and_zero_compare_execute_without_stubs() -> None:
    code = words(
        0x9E220000,  # SCVTF S0,X0.
        0x1E204001,  # FMOV S1,S0.
        0x1E21C000,  # FSQRT S0,S0.
        0x9E380001,  # FCVTZS X1,S0.
        0x1E202038,  # FCMPE S1,#0.0.
        0x54000044,  # B.MI +8; the positive input does not take it.
        0x52800042,  # MOV W2,#2.
        0xD65F03C0,  # RET.
    )
    with harness(code) as h:
        result = h.call(CODE, args=(16,), max_instructions=10)
        assert result["failure"] is None and result["returned"]
        assert result["registers"]["x1"] == 4
        assert result["registers"]["x2"] == 2
        assert result["instructions"] == 8
        assert result["stubs"] == []


@pytest.mark.parametrize(
    "code, reason",
    [
        (words(0x91000673, 0xD65F03C0), "x19"),
        (words(0x910043FF, 0xD65F03C0), "sp"),
        (words(0x14000000), "Instruction limit"),
        (words(0xD5381000, 0xD65F03C0), "Unsupported instruction"),
        (words(0xD5181000, 0xD65F03C0), "Unsupported instruction"),
        (words(0xD503207F), "Unsupported instruction"),
        (words(0xD4000001), "Unsupported instruction"),
        (words(0xDAC10020), "Unsupported instruction"),
        (words(0xC8007C22), "exclusive store outside declared RAM"),
        # STXP pair store: pairs stay refused.
        (words(0xC8207C22), "register-pair exclusive"),
    ],
)
def test_strict_refusals(code: bytes, reason: str) -> None:
    with harness(code) as h:
        result = h.call(CODE, max_instructions=8)
        assert not result["returned"]
        assert reason in failure(result)


def test_exclusive_increment_on_declared_ram() -> None:
    # retry: ldxr w2,[x1]; add w2,w2,#1; stxr w3,w2,[x1]; cbnz w3,retry; ret
    code = words(0x885F7C22, 0x11000442, 0x88037C22, 0x35FFFFA3, 0xD65F03C0)
    with harness(code, fixture=[(DATA, struct.pack("<I", 41) + bytes(28))]) as h:
        result = h.call(CODE, args=(0, DATA), max_instructions=20)
        assert result["failure"] is None and result["returned"]
        assert h.read(DATA, 4) == struct.pack("<I", 42)
        assert [(s["address"], s["size"]) for s in result["stores"]] == [(DATA, 4)]


def test_exclusive_access_outside_declared_ram_refuses() -> None:
    code = words(0x885F7C22, 0xD65F03C0)  # ldxr w2,[x1]; ret
    with harness(code) as h:
        result = h.call(CODE, args=(0, BASE + 0xA000), max_instructions=4)
        assert not result["returned"]
        assert "exclusive read outside declared RAM" in failure(result)


def test_stack_alignment_rejected_before_execution() -> None:
    with harness(words(0xD65F03C0)) as h, pytest.raises(ValueError, match="16-byte"):
        h.call(CODE, sp=SP - 8)


def test_fetch_cannot_run_past_declared_code() -> None:
    with harness(words(0xD503201F)) as h:
        result = h.call(CODE, max_instructions=10)
        assert not result["returned"]
        assert "fetch" in failure(result)
        assert result["instructions"] == 1


def test_pair_store_checks_both_transfers_before_either_mutates_memory() -> None:
    with harness(words(0xA9000820, 0xD65F03C0)) as h:  # stp x0,x2,[x1]
        before = h.read(DATA, 32)
        result = h.call(
            CODE, args=(BASE + 3, DATA, BASE + 7), allowed_stores=[(DATA, DATA + 8)]
        )
        assert not result["returned"] and "store" in failure(result)
        assert h.read(DATA, 32) == before
        assert result["stores"] == [] and result["instructions"] == 0


def test_permitted_store_records_actual_value_and_limit_prevents_next_store() -> None:
    with harness(words(0xF9000020, 0xF9000420, 0xD65F03C0)) as h:
        result = h.call(
            CODE,
            args=(BASE + 7, DATA),
            allowed_stores=[(DATA, DATA + 16)],
            store_limit=1,
        )
        assert not result["returned"] and "Store limit" in failure(result)
        assert h.read(DATA, 16) == (BASE + 7).to_bytes(8, "little") + bytes(8)
        assert len(result["stores"]) == 1
        assert result["stores"][0]["value"] == BASE + 7


@pytest.mark.parametrize("opcode", [0xF9000020, 0xF9400020])
def test_mmio_refused_before_access(opcode: int) -> None:
    with harness(words(opcode, 0xD65F03C0)) as h:
        result = h.call(CODE, args=(7, 0xFA000000))
        assert not result["returned"] and "range" in failure(result)
        assert result["instructions"] == 0


def test_stub_and_patch_identities_and_full_width_stub_return() -> None:
    code = words(0xAA1E03F3, 0x94000003, 0xAA1303FE, 0xD65F03C0, 0xD4200000)
    patches = [(CODE, words(0xAA1E03F1)), (CODE + 8, words(0xAA1103FE))]
    with harness(code, patches=patches) as h:
        h.stub(CODE + 16, returns=BASE + 11, label="synthetic callee")
        result = h.call(CODE)
        assert result["returned"] and result["return_value"] == BASE + 11
        assert len(result["patches"]) == 2
        assert result["stubs"][0]["label"] == "synthetic callee"
        assert len(result["stub_hits"]) == 1
        assert result["code"] == [{"address": CODE, "size": len(code)}]
        assert h.read(CODE, len(code)) == words(
            0xAA1E03F1, 0x94000003, 0xAA1103FE, 0xD65F03C0, 0xD4200000
        )


def test_floating_point_stub_returns_in_d0_and_records_vector_arguments() -> None:
    code = words(
        0xAA1E03F1,  # MOV X17,X30.
        0x94000004,  # BL CODE+20.
        0x9E660000,  # FMOV X0,D0.
        0xAA1103FE,  # MOV X30,X17.
        0xD65F03C0,  # RET.
        0xD4200000,  # BRK: the substituted callee.
    )
    two_and_a_half = 0x4004_0000_0000_0000
    with harness(code) as h:
        h.stub(
            CODE + 20,
            returns=two_and_a_half,
            label="float callee",
            return_register="d0",
        )
        result = h.call(CODE, args=(0x55,), registers={"d1": 0x3FF0_0000_0000_0000})
        assert result["returned"], result["failure"]
        assert result["return_value"] == two_and_a_half
        hit = result["stub_hits"][0]
        assert hit["arguments"][0] == 0x55
        assert hit["vector_arguments"][1] == 0x3FF0_0000_0000_0000
        assert result["registers"]["d0"] == two_and_a_half
        assert result["stubs"][0]["return_register"] == "d0"


def test_stub_return_register_and_initial_d_registers_are_validated() -> None:
    with harness(words(0x9E660040, 0xD65F03C0)) as h:  # FMOV X0,D2; RET.
        with pytest.raises(ValueError, match="x0 or d0"):
            h.stub(CODE + 4, returns=0, label="callee", return_register="s0")
        with pytest.raises(ValueError, match="d0..d31"):
            h.call(CODE, registers={"q2": 1})
        result = h.call(CODE, registers={"d2": 0x4000_0000})
        assert result["returned"] and result["return_value"] == 0x4000_0000


def test_callee_saved_pair_roundtrip_and_stack_store_log() -> None:
    code = words(0xA9BF7BFD, 0x910003FD, 0xA8C17BFD, 0xD65F03C0)
    with harness(code) as h:
        result = h.call(CODE)
        assert result["returned"] and result["instructions"] == 4
        assert len(result["stores"]) == 2


def test_fixture_is_only_readable_within_its_exact_declared_span() -> None:
    with harness(words(0xF9400020, 0xD65F03C0), fixture=[(DATA, b"1234")]) as h:
        result = h.call(CODE, args=(0, DATA))
        assert not result["returned"] and "read" in failure(result)


def test_dynamic_stub_snapshots_and_declared_writes_are_recorded() -> None:
    code = words(0xAA1E03F1, 0x94000003, 0xAA1103FE, 0xD65F03C0, 0xD4200000)
    captured = []
    with harness(code, fixture=[(DATA, b"original" + bytes(24))]) as h:

        def copy(context: StubContext) -> int:
            captured.append(context.read(context.arg(0), 8))
            context.write(context.arg(1), captured[-1])
            return context.arg(2) + 1

        h.stub(CODE + 16, returns=copy, reads=[(0, 8)], label="explicit copy")
        result = h.call(CODE, args=(DATA, DATA + 8, BASE))
        assert result["returned"] and result["return_value"] == BASE + 1
        assert captured == [b"original"] and h.read(DATA + 8, 8) == b"original"
        assert result["stub_hits"][0]["writes"] == [{"address": DATA + 8, "size": 8}]
        assert result["stubs"][0]["dynamic"] is True
        second = h.call(CODE, args=(DATA + 8, DATA + 16, 7))
        assert second["returned"] and h.read(DATA + 16, 8) == b"original"


def test_dynamic_stub_forbidden_effects_are_validated_before_any_write() -> None:
    code = words(0xAA1E03F1, 0x94000003, 0xAA1103FE, 0xD65F03C0, 0xD4200000)
    with harness(code) as h:

        def writes(context: StubContext) -> int:
            context.write(DATA, b"allowed")
            context.write(CODE, b"forbidden")
            return 0

        h.stub(CODE + 16, returns=writes)
        result = h.call(CODE)
        assert not result["returned"] and "Stub write" in failure(result)
        assert h.read(DATA, 8) == bytes(8)


def test_partial_frame_requires_explicit_fragment_exit_expectations() -> None:
    code = words(
        0xF84107F3, 0x910043FF, 0xD65F03C0
    )  # ldr x19,[sp],#16; add sp,sp,#16; ret
    with harness(code, fixture=[(SP, (0xAAAA).to_bytes(8, "little"))]) as h:
        result = h.call(
            CODE, registers={"x19": 0x38}, fragment_exit={"sp": SP + 32, "x19": 0xAAAA}
        )
        assert result["returned"] and result["registers"]["x19"] == 0xAAAA
        assert result["caller"]["fragment_exit"] == {"sp": SP + 32, "x19": 0xAAAA}


def test_simd_pair_guard_checks_full_width_before_first_store() -> None:
    with harness(words(0xAD000420, 0xD65F03C0)) as h:  # stp q0,q1,[x1]
        result = h.call(CODE, args=(0, DATA), allowed_stores=[(DATA, DATA + 16)])
        assert not result["returned"] and "store" in failure(result)
        assert h.read(DATA, 32) == bytes(32) and result["stores"] == []


def test_declared_stop_before_instruction_with_explicit_fragment_exit() -> None:
    with harness(words(0x91000673, 0xD4200000)) as h:
        h.stop_at(CODE + 4, label="fragment end")
        result = h.call(CODE, fragment_exit={"x19": 1})
        assert not result["returned"] and result["failure"] is None
        assert result["stopped_at"] == CODE + 4 and result["instructions"] == 1
        assert result["stops"] == [{"address": CODE + 4, "label": "fragment end"}]


def test_argument_sized_stub_read_does_not_read_beyond_short_source() -> None:
    code = words(0xAA1E03F1, 0x94000003, 0xAA1103FE, 0xD65F03C0, 0xD4200000)
    with harness(code, fixture=[(DATA, b"short")]) as h:
        h.stub(
            CODE + 16,
            returns=lambda c: int.from_bytes(c.read(c.arg(0), c.arg(1)), "little"),
            reads=[(0, "x1")],
        )
        result = h.call(CODE, args=(DATA, 5))
        assert result["returned"] and result["return_value"] == int.from_bytes(
            b"short", "little"
        )


def test_indirect_stub_snapshots_capture_packet_before_stack_reuse() -> None:
    code = words(0xAA1E03F1, 0x94000003, 0xAA1103FE, 0xD65F03C0, 0xD4200000)
    captured = []
    fixture = [(DATA, bytes(8) + (DATA + 16).to_bytes(8, "little") + b"packet!!")]
    with harness(code, fixture=fixture) as h:

        def capture(c: StubContext) -> int:
            pointer = int.from_bytes(c.read(c.arg(1) + 8, 8), "little")
            captured.append(c.read(pointer, 8))
            return 0

        h.stub(
            CODE + 16, returns=capture, reads=[(1, 16), (1, {"indirect": 8, "size": 8})]
        )
        result = h.call(CODE, args=(0, DATA))
        assert result["returned"] and captured == [b"packet!!"]
        assert result["stub_hits"][0]["reads"][-1] == {"address": DATA + 16, "size": 8}


def test_fixture_inside_image_is_data_only_and_successful_calls_share_changes() -> None:
    code = words(0xF9400020, 0x91000400, 0xF9000020, 0xD65F03C0) + bytes(16)
    with harness(code, fixture=[(CODE + 16, (7).to_bytes(8, "little"))]) as h:
        for expected in (8, 9):
            result = h.call(CODE, args=(0, CODE + 16), allowed_code=[(CODE, CODE + 16)])
            assert result["returned"] and result["return_value"] == expected
        with pytest.raises(ValueError, match="fixture.*executable"):
            h.call(CODE)


def test_narrow_fetch_allowlist_does_not_make_remaining_image_writable() -> None:
    code = words(0xF9000020, 0xD65F03C0) + bytes(24)
    with harness(code, fixture=[(CODE + 16, bytes(8))]) as h:
        result = h.call(CODE, args=(7, CODE + 24), allowed_code=[(CODE, CODE + 8)])
        assert not result["returned"] and "store" in failure(result)
        assert h.read(CODE + 24, 8) == bytes(8)


def test_vector_caller_state_is_initialized_for_each_call() -> None:
    code = words(0x3DC00020, 0xD65F03C0, 0x3D800020, 0xD65F03C0)
    with harness(code, fixture=[(DATA, bytes(range(32)))]) as h:
        assert h.call(CODE, args=(0, DATA))["returned"]
        result = h.call(CODE + 8, args=(0, DATA + 16))
        assert result["returned"] and h.read(DATA + 16, 16) == bytes(16)


def test_passive_observers_capture_intermediate_return_value_without_changing_execution() -> (
    None
):
    code = words(0xD2800060, 0xD2800700, 0xD65F03C0)  # x0=3; x0=0x38; ret
    with harness(code) as plain, harness(code) as observed:
        observed.observe_at(CODE + 4, label="intermediate result")
        expected = plain.call(CODE)
        actual = observed.call(CODE)
        assert actual["returned"] and actual["return_value"] == 0x38
        assert actual["observations"][0]["registers"]["x0"] == 3
        assert actual["observations"][0]["pc"] == CODE + 4
        assert actual["observers"] == [
            {"address": CODE + 4, "label": "intermediate result"}
        ]
        for key in ("registers", "instructions", "virtual_ticks", "stores"):
            assert actual[key] == expected[key]


def test_observer_bound_refuses_before_the_next_observed_instruction() -> None:
    with harness(words(0x91000400, 0x17FFFFFF)) as h:
        h.observe_at(CODE)
        result = h.call(CODE, observer_limit=2)
        assert not result["returned"] and "Observer limit" in failure(result)
        assert [o["registers"]["x0"] for o in result["observations"]] == [0, 1]
        assert result["registers"]["x0"] == 2 and result["instructions"] == 4


@pytest.mark.parametrize("entry", [RETURN, CODE + 4])
def test_initial_entry_requires_an_admitted_instruction(entry: int) -> None:
    with harness(words(0xD65F03C0)) as h:
        with pytest.raises(ValueError, match="Initial entry.*executable"):
            h.call(entry)
        # An invalid attempted entry must not consume or poison the caller.
        result = h.call(CODE)
        assert result["returned"] and result["instructions"] == 1


def test_initial_admitted_stub_can_return_to_the_sentinel() -> None:
    with harness(words(0xD4200000)) as h:
        h.stub(CODE, returns=BASE + 9, label="entry substitution")
        result = h.call(CODE)
        assert result["returned"] and result["return_value"] == BASE + 9
        assert result["instructions"] == 0 and len(result["stub_hits"]) == 1


def test_declared_current_el_reads_the_model_and_records_the_observation() -> None:
    # MRS x0,CurrentEL; STR x0,[x1]; RET.
    with harness(words(0xD5384240, 0xF9000020, 0xD65F03C0)) as h:
        result = h.call(CODE, args=(0, DATA), system_reads=[("CurrentEL", 4)])
        assert result["returned"]
        assert result["registers"]["x0"] == 4
        assert h.read(DATA, 8) == (4).to_bytes(8, "little")
        assert result["system_read_model_values"] == [["CurrentEL", 4]]
        assert result["system_read_observations"] == [
            {
                "pc": CODE,
                "name": "CurrentEL",
                "encoding": 0xC212,
                "destination": 0,
                "value": 4,
                "source": "model",
            }
        ]


def test_system_value_declaration_retires_a_read_the_core_does_not_implement() -> None:
    # MRS x1,S3_1_C15_C2_1; STR x1,[x2]; RET. The A53 CPUACTLR_EL1 encoding has
    # no value in the CPU model, so the declaration is the model for that read.
    with harness(words(0xD539F221, 0xF9000041, 0xD65F03C0)) as h:
        result = h.call(
            CODE,
            args=(0, 0, DATA),
            system_values=[("S3_1_C15_C2_1", 0x12345678)],
        )
        assert result["failure"] is None and result["returned"]
        assert result["registers"]["x1"] == 0x12345678
        assert h.read(DATA, 8) == (0x12345678).to_bytes(8, "little")
        assert result["system_read_observations"] == [
            {
                "pc": CODE,
                "name": "S3_1_C15_C2_1",
                "encoding": 0xCF91,
                "destination": 1,
                "value": 0x12345678,
                "source": "declared",
            }
        ]


def test_declared_system_value_tracks_writes_to_the_same_register() -> None:
    # MRS x1,S3_1_C15_C2_1; MOVZ x1,#7; MSR S3_1_C15_C2_1,x1;
    # MRS x2,S3_1_C15_C2_1; RET. The declaration is the register state.
    code = words(0xD539F221, 0xD28000E1, 0xD519F221, 0xD539F222, 0xD65F03C0)
    with harness(code) as h:
        result = h.call(CODE, system_values=[("S3_1_C15_C2_1", 0x11)])
        assert result["failure"] is None and result["returned"]
        assert result["registers"]["x2"] == 7
        assert [
            (r["value"], r["source"]) for r in result["system_read_observations"]
        ] == [
            (0x11, "declared"),
            (7, "declared"),
        ]
        assert result["system_writes"] == [
            {"pc": CODE + 8, "name": "S3_1_C15_C2_1", "value": 7}
        ]


def test_unimplemented_register_read_without_a_declaration_is_refused() -> None:
    with harness(words(0xD539F221, 0xD65F03C0)) as h:
        result = h.call(CODE)
        assert "undeclared MRS" in failure(result)


def test_system_read_mismatch_is_rejected_before_execution() -> None:
    with (
        harness(words(0xD5384240, 0xD65F03C0)) as h,
        pytest.raises((ValueError, RuntimeError), match="model value"),
    ):
        h.call(CODE, system_reads=[("CurrentEL", 0)])


@pytest.mark.parametrize("name", ["a-b_c.d", "0", "x" * 128])
def test_image_names_of_ascii_letters_digits_and_separators_are_accepted(
    name: str,
) -> None:
    assert Aarch64Image(name, CODE, words(0xD65F03C0)).name == name


@pytest.mark.parametrize("name", ["cöde", "٣", "-code", ".", "code\n"])
def test_image_names_outside_bounded_ascii_identifiers_are_refused(name: str) -> None:
    with pytest.raises(ValueError):
        Aarch64Image(name, CODE, words(0xD65F03C0))


def reusable_inputs() -> Aarch64Inputs:
    # stp x29,x30,[sp,#-16]!; retry: ldxr w2,[x1]; add w2,w2,#1; stxr w3,w2,[x1];
    # cbnz w3,retry; bl CODE+36; ldp x29,x30,[sp],#16; ret; brk; CODE+36: the callee.
    code = words(
        0xA9BF7BFD,
        0x885F7C22,
        0x11000442,
        0x88037C22,
        0x35FFFFA3,
        0x94000004,
        0xA8C17BFD,
        0xD65F03C0,
        0xD4200000,
        0xD65F03C0,
    )
    return Aarch64Inputs(
        images=(Aarch64Image("code", CODE, code),),
        stack=(SP - 0x1000, SP + 64),
        stack_pointer=SP,
        return_address=RETURN,
        scratch=(BASE + 0xC000, BASE + 0x10000),
    )


def out_parameter(context: StubContext) -> int:
    context.write(context.arg(1) + 8, b"\x11" * 8)
    return 7


def test_reset_starts_a_reusable_caller_as_a_fresh_one_with_the_new_fixture() -> None:
    # The first call writes the stack (stp), the fixture through the exclusive
    # monitor (stxr) and through a stub; an allocation writes scratch memory.
    first = [(DATA, struct.pack("<I", 41) + bytes(28))]
    second = [(DATA + 4, struct.pack("<I", 9) + bytes(12)), (DATA, bytes(4))]
    with (
        Aarch64DriverHarness(reusable_inputs(), ram_fixture=first, reusable=True) as h,
        Aarch64DriverHarness(reusable_inputs(), ram_fixture=second) as fresh,
    ):
        for caller in (h, fresh):
            caller.stub(CODE + 36, returns=out_parameter, label="callee")
        result = h.call(CODE, args=(0, DATA), max_instructions=40)
        assert result["returned"] and result["return_value"] == 7, result["failure"]
        assert h.read(DATA, 16) == struct.pack("<I", 42) + bytes(4) + b"\x11" * 8
        h.alloc(b"scratch bytes")
        assert h.resettable and h.ram_pages == h.pages_for(second)
        h.reset(ram_fixture=second)
        for begin, end in [(SP - 0x1000, SP + 64), (DATA, DATA + 32)]:
            assert h.read(begin, end - begin) == fresh.read(begin, end - begin)
        assert h.read(BASE + 0xC000, 16) == bytes(16)
        again, expected = (
            caller.call(CODE, args=(0, DATA + 4), max_instructions=40)
            for caller in (h, fresh)
        )
        for key in ("returned", "return_value", "stores", "stub_hits", "registers"):
            assert again[key] == expected[key], key
        assert h.read(DATA, 32) == fresh.read(DATA, 32)
        assert h.alloc(b"x") == fresh.alloc(b"x")


def test_reset_starts_again_after_a_failed_call() -> None:
    with Aarch64DriverHarness(
        reusable_inputs(), ram_fixture=[(DATA, bytes(32))], reusable=True
    ) as h:
        h.stub(CODE + 36, returns=out_parameter, label="callee")
        refused = h.call(CODE, args=(0, BASE + 0xA000), max_instructions=40)
        assert not refused["returned"]
        with pytest.raises(RuntimeError, match="fresh caller"):
            h.call(CODE, args=(0, DATA))
        h.reset(ram_fixture=[(DATA, bytes(32))])
        result = h.call(CODE, args=(0, DATA), max_instructions=40)
        assert result["returned"] and h.read(DATA, 4) == struct.pack("<I", 1)


def test_reset_refuses_other_pages_and_callers_not_created_reusable(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    fixture = [(DATA, bytes(32))]
    elsewhere = [(BASE + 0x20000, bytes(16))]
    with Aarch64DriverHarness(reusable_inputs(), ram_fixture=fixture) as plain:
        assert not plain.resettable
        with pytest.raises(RuntimeError, match="reusable"):
            plain.reset(ram_fixture=fixture)
    with pytest.raises(ValueError, match="no devices or interrupts"):
        Aarch64DriverHarness(
            reusable_inputs(),
            ram_fixture=fixture,
            interrupts={"kind": "none"},
            reusable=True,
        )
    with Aarch64DriverHarness(
        reusable_inputs(), ram_fixture=fixture, reusable=True
    ) as h:
        assert h.pages_for(elsewhere) != h.ram_pages
        with pytest.raises(ValueError, match="other RAM pages"):
            h.reset(ram_fixture=elsewhere)
        # A call that writes more separate spans than a caller keeps for its
        # reset leaves it unresettable.
        monkeypatch.setattr(aarch64_harness, "_RESET_WRITES", 1)
        h.stub(CODE + 36, returns=out_parameter, label="callee")
        assert h.call(CODE, args=(0, DATA), max_instructions=40)["returned"]
        assert not h.resettable
        with pytest.raises(RuntimeError, match="reusable"):
            h.reset(ram_fixture=fixture)


def test_prefetch_and_xpaclri_hints_retire_without_faulting() -> None:
    # PRFM PLDL1KEEP,[x1]; PRFUM PLDL1KEEP,[x1,#-8]; XPACLRI; ADD x0,x0,#1; RET.
    code = words(0xF9800020, 0xF89F8020, 0xD50320FF, 0x91000400, 0xD65F03C0)
    with harness(code) as h:
        result = h.call(CODE, args=(9, 0xDEAD_BEEF_0000))
        assert result["returned"] and result["failure"] is None
        assert result["return_value"] == 10
        assert result["instructions"] == 5
        assert result["stores"] == []


@pytest.mark.parametrize("bad_size", [0, (1 << 20) - 1, 1 << 32, True])
def test_translation_cache_size_bytes_validates_bounds(bad_size: int) -> None:
    inputs = Aarch64Inputs(
        images=(Aarch64Image("code", CODE, words(0xD65F03C0)),),
        stack=(SP - 0x1000, SP + 64),
        stack_pointer=SP,
        return_address=RETURN,
        scratch=(BASE + 0xC000, BASE + 0x10000),
    )
    with pytest.raises(ValueError, match="translation_cache_size_bytes"):
        Aarch64DriverHarness(
            inputs,
            ram_fixture=[(DATA, bytes(32))],
            translation_cache_size_bytes=bad_size,
        )


def test_translation_cache_size_bytes_override_executes_routine() -> None:
    inputs = Aarch64Inputs(
        images=(Aarch64Image("code", CODE, words(0x91000400, 0xD65F03C0)),),
        stack=(SP - 0x1000, SP + 64),
        stack_pointer=SP,
        return_address=RETURN,
        scratch=(BASE + 0xC000, BASE + 0x10000),
    )
    with Aarch64DriverHarness(
        inputs,
        ram_fixture=[(DATA, bytes(32))],
        translation_cache_size_bytes=1 << 20,
    ) as h:
        result = h.call(CODE, args=(41,))
        assert result["returned"] and result["return_value"] == 42
