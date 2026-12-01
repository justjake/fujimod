import json
import subprocess
import sys
from pathlib import Path

import emulator_build
import emulator_profiles
import pytest
import python_extension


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
def test_collect_keeps_only_accepted_boots_from_the_complete_fleet(
    manifest: Path,
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    last_family_fails: bool,
) -> None:
    cases = emulator_build.load_fleet(manifest, "aarch64-unknown-linux-gnu")
    native = tmp_path / "unicorn-profile"
    native.mkdir()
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

    if last_family_fails:
        with pytest.raises(ValueError, match="xt5 passed 0 of 2"):
            emulator_build.collect_profiles(cases, launch, tmp_path, native)
        return
    raw, native_profile = emulator_build.collect_profiles(
        cases, launch, tmp_path, native
    )
    assert native_profile is not None
    accepted = [path.parent.name for path in raw]
    assert accepted == [
        "1-x70-1",
        "1-x70-2",
        "2-xt20-2",
        "2-xt20-3",
        "3-xt3-1",
        "3-xt3-2",
        "4-xt5-1",
        "4-xt5-2",
    ]
    assert (native_profile / "counters.gcda").read_text().splitlines() == accepted


@pytest.mark.parametrize(
    ("use_pgo", "has_profile", "build_passes"),
    [
        (False, False, True),
        (True, False, True),
        (True, True, True),
        (True, True, False),
    ],
)
def test_only_a_completed_build_replaces_the_installed_emulator(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    use_pgo: bool,
    has_profile: bool,
    build_passes: bool,
) -> None:
    target = tmp_path / "build"
    destination = target / emulator_build.PROFILE / emulator_build.BINARY
    destination.parent.mkdir(parents=True)
    destination.write_text("previous build")
    toolchain = emulator_profiles.Toolchain("aarch64-apple-darwin", "23.1.3")
    profile = emulator_profiles.Profile(tmp_path / "profile") if has_profile else None
    builds = 0

    def load_profile(
        host: emulator_profiles.Toolchain, work: Path
    ) -> emulator_profiles.Profile | None:
        assert use_pgo
        assert host == toolchain and work == target
        return profile

    def compile_emulator(
        host: str | None,
        work: Path,
        flag: str | None,
        *,
        unicorn_profile_use: Path | None,
    ) -> Path:
        nonlocal builds
        builds += 1
        assert host == (toolchain.host if profile else None) and work == target
        assert flag == (profile.rust_flag if profile else None)
        assert unicorn_profile_use is None
        if not build_passes:
            raise ValueError("compile failed")
        artifact = work / "emulator"
        artifact.write_text("new build")
        return artifact

    def sign(binary: Path) -> None:
        assert destination.read_text() == "previous build"
        binary.write_text(binary.read_text() + ", signed")

    monkeypatch.setattr(emulator_profiles.Toolchain, "detect", lambda: toolchain)
    monkeypatch.setattr(emulator_build, "load_profile", load_profile)
    monkeypatch.setattr(emulator_build, "compile_emulator", compile_emulator)
    monkeypatch.setattr(emulator_build, "sign_for_hypervisor", sign)
    if build_passes:
        result = (
            emulator_build.build(target, use_pgo=True)
            if use_pgo
            else emulator_build.build(target)
        )
        assert result == destination
        assert destination.read_text() == "new build, signed"
    else:
        with pytest.raises(ValueError, match="compile failed"):
            emulator_build.build(target, use_pgo=True)
        assert destination.read_text() == "previous build"
    assert builds == 1


def test_python_development_build_reuses_the_release_target(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    artifact = Path("/target/release/lib_native.dylib")

    def run(
        command: list[str],
        *,
        cwd: Path,
        env: dict[str, str] | None,
        check: bool,
        stdout: int,
        text: bool,
    ) -> subprocess.CompletedProcess[str]:
        assert command == [
            "cargo",
            "build",
            "--locked",
            "--release",
            "--manifest-path",
            "bindings/python/module/Cargo.toml",
            "--lib",
            "--message-format=json-render-diagnostics",
        ]
        assert cwd == python_extension.ROOT
        assert env is None and check and stdout == subprocess.PIPE and text
        message = {
            "reason": "compiler-artifact",
            "target": {"crate_types": ["cdylib"]},
            "filenames": [str(artifact)],
        }
        return subprocess.CompletedProcess(command, 0, json.dumps(message))

    installed: list[Path] = []
    monkeypatch.setattr(sys, "argv", ["python_extension.py"])
    monkeypatch.setattr(python_extension.subprocess, "run", run)
    monkeypatch.setattr(python_extension, "install", installed.append)
    python_extension.main()
    assert installed == [artifact]


def test_profile_loads_only_compatible_materialized_bundles(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    toolchain = emulator_profiles.Toolchain("aarch64-unknown-linux-gnu", "23.1.3")
    bundles = tmp_path / "bundles"
    target = tmp_path / "target"
    monkeypatch.setattr(emulator_profiles, "PROFILE_DIR", bundles)
    assert emulator_profiles.load_profile(toolchain, target) is None

    rust = tmp_path / "merged.profdata"
    rust.write_bytes(b"llvm profile")
    native = tmp_path / "gcc"
    native.mkdir()
    (native / "gcc-version").write_text("15")
    (native / "unicorn.gcda").write_bytes(b"native profile")
    bundle = emulator_profiles.write_bundle(toolchain, bundles, rust, native)
    first = emulator_profiles.load_profile(toolchain, target)
    assert first is not None and first.unicorn is not None
    assert (first.unicorn / "unicorn.gcda").read_bytes() == b"native profile"
    assert (first.directory / "rust.profdata").read_bytes() == b"llvm profile"
    incompatible = emulator_profiles.Toolchain(toolchain.host, "24.0.0")
    assert emulator_profiles.load_profile(incompatible, target) is None

    rust.write_bytes(b"refreshed profile")
    assert emulator_profiles.write_bundle(toolchain, bundles, rust, native) == bundle
    second = emulator_profiles.load_profile(toolchain, target)
    assert second is not None and second.rust_flag != first.rust_flag


@pytest.mark.parametrize(
    "pull_result", ["loaded", "command-error", "missing", "pointer"]
)
def test_profile_pointer_fetches_only_the_host_bundle(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
    pull_result: str,
) -> None:
    toolchain = emulator_profiles.Toolchain("aarch64-apple-darwin", "23.1.3")
    bundles = tmp_path / "crates/emulator/profiles"
    rust = tmp_path / "merged.profdata"
    rust.write_bytes(b"llvm profile")
    bundle = emulator_profiles.write_bundle(toolchain, bundles, rust, None)
    data = bundle.read_bytes()
    bundle.write_bytes(emulator_profiles.LFS_POINTER_HEADER + b"\n")
    relative = bundle.relative_to(tmp_path).as_posix()
    pulls = 0

    def pull(
        args: list[str], *, cwd: Path, stdout: int, stderr: int, check: bool
    ) -> None:
        nonlocal pulls
        pulls += 1
        assert args == ["git", "lfs", "pull", f"--include={relative}", "--exclude="]
        assert cwd == tmp_path
        assert stdout == stderr == subprocess.DEVNULL and check
        if pull_result == "command-error":
            raise subprocess.CalledProcessError(1, args)
        if pull_result == "missing":
            raise FileNotFoundError("git")
        if pull_result == "loaded":
            bundle.write_bytes(data)

    monkeypatch.setattr(emulator_profiles, "ROOT", tmp_path)
    monkeypatch.setattr(emulator_profiles, "PROFILE_DIR", bundles)
    monkeypatch.setattr(emulator_profiles.subprocess, "run", pull)
    profile = emulator_profiles.load_profile(toolchain, tmp_path / "target")
    assert pulls == 1
    if pull_result == "loaded":
        assert profile is not None
        assert (profile.directory / "rust.profdata").read_bytes() == b"llvm profile"
        assert not capsys.readouterr().err
    else:
        assert profile is None
        assert capsys.readouterr().err.splitlines() == [
            f"warning: could not fetch the Git LFS profile {relative}. Building unprofiled."
        ]
