import json
import subprocess
from collections.abc import Sequence
from pathlib import Path

import emulator_build
import pytest


@pytest.fixture
def manifest(tmp_path: Path) -> Path:
    bodies = {
        "x70": {},
        "xt20": {"instructions": 40, "shooting_frames": ["a" * 64]},
        "xt3": {"instructions": 150, "shooting_frames": ["b" * 64]},
        "xt5": {"seconds": 2, "shooting_frames": ["c" * 64]},
    }
    recipes: list[dict[str, object]] = []
    for body, fields in bodies.items():
        camera = tmp_path / f"{body}.json"
        camera.write_text(json.dumps({"body": body, "engine": "unicorn"}))
        recipes.append({"camera": camera.name, **fields})
    fleet = tmp_path / "fleet.json"
    fleet.write_text(json.dumps(recipes))
    return fleet


@pytest.mark.parametrize(
    ("host", "engine"),
    [("aarch64-apple-darwin", "hypervisor"), ("aarch64-unknown-linux-gnu", "unicorn")],
)
def test_fleet_trains_on_the_native_defaults(
    manifest: Path, host: str, engine: str
) -> None:
    x70, xt20, xt3, xt5 = emulator_build.load_fleet(manifest, host)
    assert [x70.family, xt20.family, xt3.family, xt5.family] == [
        "exr2",
        "xpp",
        "xp4",
        "xp5",
    ]
    assert "engine" not in xt20.camera and "engine" not in xt3.camera
    assert xt5.camera["engine"] == engine
    exr2 = json.loads(x70.camera_json(native_boot=True))
    assert exr2["run_to_rec"] and not exr2["boot_cache"]
    python_camera = json.loads(xt5.camera_json(native_boot=False))
    assert not python_camera["run_to_rec"] and not python_camera["boot_cache"]


def test_fleet_must_cover_every_bootable_family(manifest: Path) -> None:
    recipes = json.loads(manifest.read_text())
    manifest.write_text(json.dumps(recipes[:-1]))
    with pytest.raises(ValueError, match="missing training workloads for xp5"):
        emulator_build.load_fleet(manifest, "aarch64-apple-darwin")


def test_receipt_ignores_emulator_messages_and_checks_the_shooting_frame(
    manifest: Path,
) -> None:
    *_, xp5 = emulator_build.load_fleet(manifest, "aarch64-apple-darwin")
    report = emulator_build.receipt(
        'scanout message\n{\n"now":2000000000, "stop_reason":"guest-time-limit",'
        '"state":{"counts_as_boot":true, "failure":null}}\nend message'
    )
    emulator_build.check_boot(xp5, report, ["c" * 64])
    with pytest.raises(ValueError, match="verified shooting frame"):
        emulator_build.check_boot(xp5, report, ["d" * 64])
    report["now"] = 1
    with pytest.raises(ValueError, match="guest-time limit"):
        emulator_build.check_boot(xp5, report, ["c" * 64])


@pytest.mark.parametrize("last_family_fails", [False, True])
def test_merge_contains_only_accepted_boots_from_the_complete_fleet(
    manifest: Path,
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    last_family_fails: bool,
) -> None:
    cases = emulator_build.load_fleet(manifest, "aarch64-unknown-linux-gnu")
    compiler = tmp_path / "llvm-profdata"
    native = tmp_path / "unicorn-profile"
    native.mkdir()
    merged: list[str] = []
    monkeypatch.setenv("FUJIMOD_XP5_PARALLEL_WINDOWS", "1")
    monkeypatch.setenv("GCOV_PREFIX", "/ignored")

    def launch(case: emulator_build.Workload, run: Path, env: dict[str, str]) -> None:
        assert "FUJIMOD_XP5_PARALLEL_WINDOWS" not in env
        assert "GCOV_PREFIX" not in env
        assert env["FUJIMOD_XP5_DYNARMIC_A64"] == "0"
        assert env["FUJIMOD_STATE_DIR"] == str(run / "state")
        raw = run / "fujimod.profraw"
        raw.touch()
        gcda = Path(env["FUJIMOD_UNICORN_GCOV_DIR"]) / "counters.gcda"
        old = gcda.read_text() if gcda.exists() else ""
        gcda.write_text(old + run.name + "\n")
        if case.family == "xpp" and run.name.endswith("-1"):
            raise ValueError("transient failure")
        if case.family == "xp5" and last_family_fails:
            raise ValueError("bad screen")

    def merge(command: Sequence[str | Path], *, check: bool) -> None:
        assert check and command[:3] == [compiler, "merge", "-o"]
        merged.extend(Path(raw).parent.name for raw in command[4:])
        Path(command[3]).write_text("profile")

    monkeypatch.setattr(subprocess, "run", merge)
    if last_family_fails:
        with pytest.raises(ValueError, match="xt5 passed 0 of 2"):
            emulator_build.collect_profiles(cases, launch, tmp_path, compiler)
        assert not merged
        return
    profile, native_profile = emulator_build.collect_profiles(
        cases, launch, tmp_path, compiler
    )
    assert native_profile is not None
    assert profile.read_text() == "profile"
    assert merged == [
        "1-x70-1",
        "1-x70-2",
        "2-xt20-2",
        "2-xt20-3",
        "3-xt3-1",
        "3-xt3-2",
        "4-xt5-1",
        "4-xt5-2",
    ]
    assert (native_profile / "counters.gcda").read_text().splitlines() == merged


@pytest.mark.parametrize("training_passes", [False, True])
def test_only_a_completed_build_replaces_the_installed_emulator(
    manifest: Path,
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    training_passes: bool,
) -> None:
    target = tmp_path / "build"
    destination = target / emulator_build.PROFILE / emulator_build.BINARY
    destination.parent.mkdir(parents=True)
    destination.write_text("previous build")
    tool = tmp_path / "profdata"

    def native_toolchain() -> tuple[str, Path]:
        return "aarch64-apple-darwin", tool

    def build_profiled(
        host: str,
        profdata: Path,
        workloads: Sequence[emulator_build.Workload],
        work: Path,
        _compile_artifact: emulator_build.Compile,
        _prepare_launcher: emulator_build.PrepareLauncher,
    ) -> Path:
        assert host == "aarch64-apple-darwin" and profdata == tool
        assert {case.family for case in workloads} == emulator_build.FAMILIES
        if not training_passes:
            raise ValueError("missing profiles")
        artifact = work / "emulator"
        artifact.write_text("optimized build")
        return artifact

    def sign(binary: Path) -> None:
        assert destination.read_text() == "previous build"
        binary.write_text(binary.read_text() + ", signed")

    monkeypatch.setattr(emulator_build, "native_toolchain", native_toolchain)
    monkeypatch.setattr(emulator_build, "build_profiled", build_profiled)
    monkeypatch.setattr(emulator_build, "sign_for_hypervisor", sign)
    if training_passes:
        assert emulator_build.build(manifest, target) == destination
        assert destination.read_text() == "optimized build, signed"
    else:
        with pytest.raises(ValueError, match="missing profiles"):
            emulator_build.build(manifest, target)
        assert destination.read_text() == "previous build"
