"""Native emulator package and board execution contracts."""

import gc
import importlib
import json
import struct
import weakref
from types import SimpleNamespace
from typing import Literal, cast

import pytest
from fujimod import catalog, emulator, usb
from fujimod._native import emulator as native
from fujimod.emulator import (
    Asset,
    Board,
    Definition,
    ExecutionPolicy,
    Image,
    make_board,
)
from fujimod.emulator import board as board_module
from fujimod.emulator.board import Session, _boot_report

NATIVE_EXPORTS = frozenset({
    "prepare_configuration",
    "compile_controls",
    "arm64_register",
    "load_input_assets",
    "NativeError",
    "Board",
    "Checkpoint",
    "Xp4",
    "xpp_definition",
    "CardMedium",
    "NandMedium",
    "DeviceContext",
    "persistent_packet",
    "normalize_card_files",
    "zero_row_edges",
    "mono12_phase_gain",
    "jpeg_encode_yycbcr",
    "jpeg_decode_yycbcr",
    "gpu_ui_render",
    "prepare_host_gpu",
    "UiBatch",
    "ui_batch",
    "ui_initialize",
    "clear_path_descriptor",
    "clear_parse",
    "clear_render",
    "math_check",
    "ui_stream_draws",
    "copy_untile",
    "ui_stream_parse",
    "DeviceRefusal",
    "HostImage",
    "virtual_scene_yycbcr",
    "virtual_scene_histogram",
    "virtual_scene_statistics",
    "raf_radiance_rgb",
    "FilmStage",
    "decode_display_rgb",
    "render_scanout_snapshot",
    "scanout_snapshot_state",
    "method4_decode",
    "ui_fill_counts",
    "ui_composite",
    "ui_composite_tiled",
    "UNICORN_ABI",
    "VERSION",
    "RUSTC_VERSION",
    "TARGET",
    "PYO3_VERSION",
    "VIRTUAL_SCENE_PROFILE",
    "STATISTICS_PROFILE",
    "settings_header",
    "settings_profile",
    "xp5_device_windows",
})


def test_emulator_is_a_nested_native_module_with_complete_exports() -> None:
    assert len(NATIVE_EXPORTS) == 54
    importlib.import_module("fujimod")
    assert importlib.import_module("fujimod.catalog") is catalog
    assert importlib.import_module("fujimod.usb") is usb
    assert importlib.import_module("fujimod.emulator") is emulator
    assert importlib.import_module("fujimod._native.emulator") is native
    assert (
        frozenset(name for name in vars(native) if not name.startswith("_"))
        == NATIVE_EXPORTS
    )


def _execution_graph() -> dict[str, object]:
    return {
        "processors": [
            {
                "model": "cortex-r5f",
                "registers": [["Pc", 0x10000]],
                "released": True,
                "mprofile": None,
                "rprofile": {
                    "cp14_identity": 21930,
                    "tcm": {
                        "btcm": {"bytes": 4096, "reset": 1879048193},
                        "atcm": {"bytes": 8192, "reset": 4294934529},
                    },
                },
            }
        ],
        "ram": [{"base": 0x10000, "size": 0x4000}],
        "dma_mappings": [],
        "decoders": [],
        "mappings": [
            {
                "core": 0,
                "address": 0x10000,
                "physical": 0x10000,
                "size": 0x4000,
                "permissions": 7,
            }
        ],
        "peripherals": [],
        "instructions_per_tick": [1, 1],
    }


def _device_plan() -> dict[str, object]:
    return {
        "schema": 1,
        "boot_entry": "loader",
        "wires": {},
        "nodes": [
            {
                "name": "idle",
                "boot_entries": ["rom", "loader"],
                "windows": [{"base": 0xFFF86000, "size": 12}],
                "dependencies": [],
                "model": {"kind": "block86000", "options": {}},
            }
        ],
    }


def test_board_runs_authored_program_and_releases_native_state() -> None:
    program = struct.pack("<II", 0xE3A0002A, 0xEAFFFFFE)
    asset = Asset("program", len(program))
    definition = Definition(
        execution=_execution_graph(),
        devices=_device_plan(),
        assets=(asset,),
        images=(Image(asset.id, 0x10000, core=0),),
        engine="unicorn",
        quantum=1,
    )
    board = make_board(definition, {asset.id: program})
    reference = weakref.ref(board)
    try:
        board.run(1)
        assert board.instructions == 1
        assert board.cpus[0].reg_read({"Arm32": {"R": 0}}) == 42
        report = board.run_report()
        assert report["instructions_by_core"] == [1]
        assert report["first_frame"] is None
        assert report["devices"] == []
    finally:
        board.close()
    assert board.closed
    board.close()
    with pytest.raises(RuntimeError, match="runtime is closed"):
        board.state()
    del board
    gc.collect()
    assert reference() is None


def test_asset_and_image_validate_inputs_before_board_construction() -> None:
    assert Asset("program", 0).manifest() == {
        "id": "program",
        "content": {"size": 0},
    }
    with pytest.raises(ValueError, match="Asset id"):
        Asset("../program", 1)
    with pytest.raises(ValueError, match="Asset size"):
        Asset("program", True)
    with pytest.raises(ValueError, match="Image address"):
        Image("program", -1)
    with pytest.raises(ValueError, match="Image core"):
        Image("program", 0, core=-1)


def test_content_manifest_detects_equal_length_ram_change_and_is_passive() -> None:
    definition = Definition(
        execution=_execution_graph(),
        devices=_device_plan(),
        assets=(),
        engine="unicorn",
    )
    with make_board(definition, {}) as board:
        captured = board._native.complete_state()
        before = json.loads(captured.content_manifest())
        assert before["kind"] == "session-state"
        assert before == json.loads(captured.content_manifest())
        assert captured.diff(board._native.complete_state()) is None
        assert board.instructions == 0
        board.write_memory(0x11000, b"\x91")
        changed = json.loads(board._native.complete_state().content_manifest())
        memory_before = before["children"][1]["children"][0]
        memory_changed = changed["children"][1]["children"][0]
        assert memory_before["kind"] == memory_changed["kind"]
        assert memory_before["state"] == memory_changed["state"]
        assert memory_before != memory_changed
        assert before == json.loads(captured.content_manifest())
        assert board.read_memory(0x11000, 1) == b"\x91"
        assert board.instructions == 0


def test_native_register_bytes_preserves_all_simd_lanes_without_execution() -> None:
    execution = _execution_graph()
    execution["processors"] = [
        {
            "model": "armv8a",
            "registers": [
                ["Pc", 0x10000],
                ["Pstate", 0x3C5],
                [
                    {"Arm64System": {"op0": 3, "op1": 0, "crn": 1, "crm": 0, "op2": 2}},
                    3 << 20,
                ],
            ],
            "released": True,
            "mprofile": None,
            "rprofile": None,
        }
    ]
    # LDR Q0, PC+16; nonuniform low/high halves catch scalar truncation.
    vector = bytes(range(16))
    program = struct.pack("<I", 0x9C000080) + bytes(12) + vector
    asset = Asset("vector-program", len(program))
    definition = Definition(
        execution=execution,
        devices=_device_plan(),
        assets=(asset,),
        images=(Image(asset.id, 0x10000, core=0),),
        engine="unicorn",
        quantum=1,
    )
    with make_board(definition, {asset.id: program}) as board:
        board.run(1)
        captured = board._native.complete_state()
        assert board._native.reg_read_bytes(0, '{"V":0}') == vector
        assert board._native.reg_read_bytes(0, '{"V":0}') == vector
        assert board._native.reg_read_bytes(0, '"Pc"') == (0x10004).to_bytes(
            8, "little"
        )
        assert captured.diff(board._native.complete_state()) is None
        assert board.instructions == 1
        with pytest.raises(RuntimeError):
            board._native.reg_read_bytes(0, '{"V":32}')


def test_board_rejects_invalid_execution_limits_before_native_calls() -> None:
    definition = Definition(
        execution=_execution_graph(),
        devices=_device_plan(),
        assets=(),
        quantum=0,
    )
    with pytest.raises(ValueError, match="quantum"):
        make_board(definition, {})


def test_board_from_inputs_validates_configuration_and_paths_first() -> None:
    with pytest.raises(ValueError, match="configuration_id"):
        Board.from_inputs(
            configuration_id="../configuration",
            update="update.bin",
            boot_rom="boot.rom",
        )
    with pytest.raises(TypeError, match="boot_rom"):
        Board.from_inputs(
            configuration_id="x70-110-rec",
            update="update.bin",
            boot_rom=cast(str, object()),
        )


@pytest.mark.parametrize("cpu_backend", [None, "unicorn", "dynarmic"])
@pytest.mark.parametrize("execution_policy", [None, "interactive"])
@pytest.mark.parametrize(
    "execution_options", [(None, None), (False, False), (True, True)]
)
def test_board_from_inputs_forwards_catalog_boot_options(
    monkeypatch: pytest.MonkeyPatch,
    cpu_backend: Literal["unicorn", "dynarmic"] | None,
    execution_policy: ExecutionPolicy | None,
    execution_options: tuple[bool | None, bool | None],
) -> None:
    calls: list[dict[str, object]] = []

    class NativeBoard:
        instructions = [0]
        boot_quantum = 1000

        @classmethod
        def from_inputs(cls, **options: object) -> NativeBoard:
            calls.append(options)
            return cls()

        def close(self) -> None:
            pass

    monkeypatch.setattr(board_module, "_native", SimpleNamespace(Board=NativeBoard))
    board = Board.from_inputs(
        configuration_id="xt5-431-rec",
        overlays=("xt5-431-rec-usb",),
        update="update.dat",
        boot_rom="boot.rom",
        flash_seeds=((0x4000, "seed.dat"),),
        execution_policy="interactive",
        cpu_backend=cpu_backend,
        execution_policy=execution_policy,
        unicorn_workers=execution_options[0],
        poll_loops=execution_options[1],
    )
    assert calls == [
        {
            "configuration_id": "xt5-431-rec",
            "overlays": ("xt5-431-rec-usb",),
            "update": "update.dat",
            "boot_rom": "boot.rom",
            "card_image": None,
            "card_files": [],
            "second_card_image": None,
            "second_card_files": [],
            "scene": None,
            "nand": None,
            "settings": None,
            "clock_seconds_2000": None,
            "preferred_languages": [],
            "camera": None,
            "access_point": None,
            "phone": None,
            "capability_reply": None,
            "camera_settings": {},
            "flash_seeds": [(0x4000, "seed.dat")],
            "execution_policy": "interactive",
            "engine": None,
            "cpu_backend": cpu_backend,
            "execution_policy": execution_policy,
            "unicorn_workers": execution_options[0],
            "poll_loops": execution_options[1],
            "manifest": None,
            "application_plan": None,
            "discovery": False,
            "quantum": None,
            "instruction_rate": None,
            "handover": False,
            "handover_cache": None,
            "handover_cache_max": None,
            "handover_process_settings": None,
        }
    ]
    board.close()


def test_native_from_inputs_rejects_unknown_policy_before_opening() -> None:
    with pytest.raises(native.NativeError, match="unknown CPU execution policy"):
        native.Board.from_inputs(
            configuration_id="xt5-431",
            update="missing-update.dat",
            execution_policy="fast",
        )


@pytest.mark.parametrize("value", [0, 1, "false"])
def test_board_execution_options_require_actual_booleans(value: object) -> None:
    with pytest.raises(TypeError, match="unicorn_workers must be bool or None"):
        Board.from_inputs(
            configuration_id="xt5-431-rec",
            update="missing.dat",
            unicorn_workers=cast(bool, value),
        )
    with pytest.raises(TypeError, match="poll_loops must be bool or None"):
        Board.from_inputs(
            configuration_id="xt5-431-rec",
            update="missing.dat",
            poll_loops=cast(bool, value),
        )


def test_board_handover_cache_is_explicit(monkeypatch: pytest.MonkeyPatch) -> None:
    calls: list[dict[str, object]] = []

    class NativeBoard:
        instructions = [0]
        boot_quantum = 64

        @classmethod
        def from_inputs(cls, **options: object) -> NativeBoard:
            calls.append(options)
            return cls()

        def close(self) -> None:
            pass

    monkeypatch.setattr(board_module, "_native", SimpleNamespace(Board=NativeBoard))
    Board.from_inputs(
        configuration_id="x100vi-131",
        update="update.dat",
        handover=True,
        handover_cache="saves",
        handover_cache_max=1 << 20,
        handover_process_settings={"XT5_LENS": None},
    ).close()
    assert calls[0]["handover_cache"] == "saves"
    assert calls[0]["handover_cache_max"] == 1 << 20
    assert calls[0]["handover"] is True
    assert calls[0]["handover_process_settings"] == {"XT5_LENS": None}
    Board.from_inputs(
        configuration_id="x100vi-131", update="update.dat", handover=True
    ).close()
    assert calls[1]["handover_cache"] is None
    with pytest.raises(ValueError, match="handover_cache requires handover"):
        Board.from_inputs(
            configuration_id="x100vi-131", update="update.dat", handover_cache="saves"
        )
    with pytest.raises(ValueError, match="handover_cache_max requires handover_cache"):
        Board.from_inputs(
            configuration_id="x100vi-131", update="update.dat", handover_cache_max=1
        )
    for value in (0, True, 1.5, 1 << 64):
        with pytest.raises(
            (TypeError, ValueError), match="handover_cache_max must be a positive"
        ):
            Board.from_inputs(
                configuration_id="x100vi-131",
                update="update.dat",
                handover=True,
                handover_cache="saves",
                handover_cache_max=cast(int, value),
            )


def test_native_handover_cache_requires_an_xp5_run() -> None:
    with pytest.raises(native.NativeError, match="handover requires an XP5"):
        native.Board.from_inputs(
            configuration_id="x70-110-rec", update="missing.dat", handover=True
        )


@pytest.mark.parametrize("value", [None, 0, 1, "false"])
def test_board_handover_requires_an_actual_boolean(value: object) -> None:
    with pytest.raises(TypeError, match="handover must be bool"):
        Board.from_inputs(
            configuration_id="xt50-132",
            update="missing.dat",
            handover=cast(bool, value),
        )


def test_native_handover_requires_a_hypervisor_el3_start() -> None:
    with pytest.raises(native.NativeError, match="handover requires a Hypervisor"):
        native.Board.from_inputs(
            configuration_id="xt50-132",
            update="missing.dat",
            engine="unicorn",
            handover=True,
        )


def test_native_execution_options_refuse_an_unsupported_architecture() -> None:
    with pytest.raises(native.NativeError, match="execution options require an XP5"):
        native.Board.from_inputs(
            configuration_id="x70-110-rec", update="missing.dat", poll_loops=False
        )


def test_board_from_inputs_rejects_execution_policy_on_non_xp5() -> None:
    with pytest.raises(native.NativeError, match="execution_policy requires an XP5"):
        Board.from_inputs(
            configuration_id="x70-110-rec",
            update="missing-update.dat",
            execution_policy="interactive",
        )


def test_board_from_inputs_rejects_duplicate_overlays_before_native() -> None:
    with pytest.raises(ValueError, match="unique catalog identities"):
        Board.from_inputs(
            configuration_id="x70-110-rec",
            overlays=("x70-110-rec-usb", "x70-110-rec-usb"),
            update="update.dat",
            boot_rom="boot.rom",
        )


def test_board_execution_policy_is_typed_and_requires_an_open_board() -> None:
    class Native:
        policy = "exact"

        def execution_policy(self) -> str:
            return self.policy

        def set_execution_policy(self, policy: str) -> None:
            self.policy = policy

        def close(self) -> None:
            pass

    board = Board.__new__(Board)
    board._native = cast(native.Board, Native())
    board._closed = False

    assert board.execution_policy == "exact"
    board.set_execution_policy("interactive")
    assert board.execution_policy == "interactive"
    board.set_execution_policy("exact")
    assert board.execution_policy == "exact"
    with pytest.raises(ValueError, match="'exact' or 'interactive'"):
        board.set_execution_policy(cast(ExecutionPolicy, "approximate"))
    with pytest.raises(TypeError, match="must be text"):
        board.set_execution_policy(cast(ExecutionPolicy, 1))

    board.close()
    with pytest.raises(RuntimeError, match="runtime is closed"):
        _ = board.execution_policy
    with pytest.raises(RuntimeError, match="runtime is closed"):
        board.set_execution_policy("interactive")


def test_boot_report_decodes_the_stopped_guest_observation() -> None:
    report = _boot_report({
        "status": "rec",
        "instructions": 120,
        "virtual_ticks": 8,
        "ui_mode": 1,
        "system_mode": 3,
        "menu_active": 0,
        "pending_mode": 0,
        "menu_node": 7,
        "pending": False,
        "setup_presses": 2,
        "translation_cache_size_bytes": 128 << 20,
        "failure": None,
    })
    assert report["status"] == "rec"
    assert report["instructions"] == 120
    assert report["menu_node"] == 7
    assert report["pending"] is False
    with pytest.raises(RuntimeError, match="unknown status"):
        _boot_report({"status": "ready"})


def test_failure_poll_preserves_native_values_without_full_observation() -> None:
    class Native:
        failure_value: object = None

        def failure(self) -> str:
            import json

            return json.dumps(self.failure_value)

        def observation(self) -> str:
            raise AssertionError("Failure polling must not read the full observation")

    native_board = Native()
    board = Board.__new__(Board)
    board._native = cast(native.Board, native_board)
    board._closed = False
    assert board.failure is None
    native_board.failure_value = "unmapped access"
    assert board.failure == {"message": "unmapped access"}
    native_board.failure_value = {"error": "unmapped access", "address": 0x1000}
    assert board.failure == native_board.failure_value
    board._closed = True
    with pytest.raises(RuntimeError, match="runtime is closed"):
        _ = board.failure


def test_session_facade_validates_inputs_and_returns_typed_observations(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    contacts: list[tuple[str, str | None, bool]] = []

    class Native:
        def contact_input(
            self, control_id: str, stage: str | None, release: bool
        ) -> None:
            contacts.append((control_id, stage, release))

        def adc_samples(self, node: str) -> list[int]:
            assert node == "adc0"
            return [0, 1023]

        def set_adc_samples(self, node: str, samples: list[int]) -> None:
            assert node == "adc0"
            assert samples == [17, 31]

        def gpio_input(self, name: str, port: int, pin: int, high: bool) -> None:
            assert (name, port, pin, high) == ("gpio0", 2, 7, True)

        def input_level(self, name: str, high: bool) -> None:
            assert (name, high) == ("key", False)

        def rotate_control(self, control_id: str, steps: int) -> None:
            assert (control_id, steps) == ("dial", -2)

        def scanout(
            self, node: str, instance: int, pixels: bool, diagnostic_hashes: bool
        ) -> tuple[bytes, bytes | None, str, int, int]:
            assert (node, instance, pixels, diagnostic_hashes) == (
                "display0",
                1,
                True,
                False,
            )
            return b"raw", b"rgb", '{"active":true}', 2, 1

        def scanout_main(
            self, node: str, instance: int, pixels: bool, diagnostic_hashes: bool
        ) -> tuple[bytes, bytes | None, str, int, int]:
            raise AssertionError("main scanout path was not requested")

        def screenshot(self) -> bytes:
            return b"png"

        def physical_read_many(self, ranges: list[tuple[int, int]]) -> list[bytes]:
            assert ranges == [(0x1000, 2), (0x2000, 1)]
            return [b"ab", b"c"]

        def image_rgb(self, name: str, width: int, height: int, rgb: bytes) -> None:
            assert (name, width, height, rgb) == ("live_image", 1, 1, b"\x01\x02\x03")

        def close(self) -> None:
            pass

    board = Board.__new__(Board)
    board._native = cast(native.Board, Native())
    board._closed = False
    board._boot_capable = False
    board.quantum = 1
    board.cpus = ()
    monkeypatch.setattr(board_module, "_native", SimpleNamespace(Board=Native))
    session = Session(board)

    assert session.adc_samples("adc0") == (0, 1023)
    session.set_adc_samples("adc0", [17, 31])
    session.gpio_input("gpio0", 2, 7, True)
    session.input_level("key", False)
    session.rotate("dial", -2)
    session.press("shutter", stage="half")
    session.press("shutter", stage="full")
    session.release("shutter")
    session.press("menu")
    assert contacts == [
        ("shutter", "half", False),
        ("shutter", "full", False),
        ("shutter", None, True),
        ("menu", None, False),
    ]
    with pytest.raises(ValueError):
        session.press("", stage="half")
    with pytest.raises(ValueError):
        session.press("shutter", stage="")
    with pytest.raises(ValueError):
        session.release("")
    assert len(contacts) == 4
    frame = session.scanout("display0", 1)
    assert frame is not None
    assert (frame.raw, frame.rgb, frame.width, frame.height) == (
        b"raw",
        b"rgb",
        2,
        1,
    )
    assert frame.state == {"active": True}
    assert session.screenshot() == b"png"
    assert board.read_physical_many([(0x1000, 2), (0x2000, 1)]) == (b"ab", b"c")
    session.set_image_rgb("live_image", 1, 1, b"\x01\x02\x03")

    with pytest.raises(ValueError, match=r"exactly width \* height \* 3"):
        session.set_image_rgb("live_image", 1, 1, b"\x01")
    with pytest.raises(ValueError, match="address must be"):
        board.read_physical_many([(-1, 1)])

    with pytest.raises(ValueError, match="unsigned 16-bit"):
        session.set_adc_samples("adc0", [65536])
    with pytest.raises(ValueError, match="unsigned 8-bit"):
        session.gpio_input("gpio0", 256, 0, True)
    with pytest.raises(TypeError, match="bool"):
        session.input_level("key", cast(bool, 1))
    with pytest.raises(ValueError, match="signed 32-bit"):
        session.rotate("dial", 1 << 31)

    board.close()
    with pytest.raises(RuntimeError, match="runtime is closed"):
        session.adc_samples("adc0")
    with pytest.raises(RuntimeError, match="runtime is closed"):
        session.press("menu")
    with pytest.raises(RuntimeError, match="runtime is closed"):
        session.release("menu")


@pytest.mark.parametrize("value", [[], {"XT5_LENS": 1}, {1: None}])
def test_handover_process_settings_are_typed(value: object) -> None:
    with pytest.raises(TypeError, match="handover_process_settings must map"):
        Board.from_inputs(
            configuration_id="xt50-132",
            update="missing.dat",
            handover=True,
            handover_cache="saves",
            handover_process_settings=cast(dict[str, str | None], value),
        )


def test_handover_process_settings_require_a_cache() -> None:
    with pytest.raises(
        ValueError, match="handover_process_settings requires handover_cache"
    ):
        Board.from_inputs(
            configuration_id="xt50-132",
            update="missing.dat",
            handover=True,
            handover_process_settings={},
        )


def test_native_handover_cache_rejects_incomplete_process_settings() -> None:
    with pytest.raises(native.NativeError, match="process setting .* is not stated"):
        native.Board.from_inputs(
            configuration_id="xt50-132",
            overlays=["xt50-132-sd-card-start"],
            update="missing.dat",
            engine="hypervisor",
            handover=True,
            handover_cache="saves",
            handover_process_settings={},
        )
