import subprocess
from collections.abc import Sequence
from pathlib import Path

import emulator_build
import pytest


@pytest.mark.parametrize(("frame_count", "minimum_frames"), [(2, 2), (3, 4), (4, 4)])
def test_training_reads_the_report_and_requires_enough_frames(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    frame_count: int,
    minimum_frames: int,
) -> None:
    run = tmp_path / "run"
    raw = run / "test.profraw"

    def boot(
        command: list[str], **_options: object
    ) -> subprocess.CompletedProcess[str]:
        display = run / "frames/display-ff9a0000"
        display.mkdir(parents=True)
        for number in range(1, frame_count + 1):
            (display / f"bank1-{number:06d}.png").touch()
        raw.touch()
        return subprocess.CompletedProcess(
            command,
            0,
            "display bank1 frame1 960x640\n{\n"
            '  "now": 2000000000,\n  "stop_reason": "guest-time-limit"\n}\n',
        )

    monkeypatch.setattr(subprocess, "run", boot)
    if frame_count < minimum_frames:
        with pytest.raises(ValueError, match="expected at least"):
            emulator_build.train(
                tmp_path / "emulator", "camera", run, minimum_frames=minimum_frames
            )
    else:
        assert emulator_build.train(
            tmp_path / "emulator", "camera", run, minimum_frames=minimum_frames
        ) == [raw]


@pytest.mark.parametrize(
    ("host", "training_engine", "expected_engine", "incomplete"),
    [
        ("aarch64-unknown-linux-gnu", None, "unicorn", False),
        ("aarch64-unknown-linux-gnu", None, "unicorn", True),
        ("x86_64-apple-darwin", None, "unicorn", False),
        ("aarch64-apple-darwin", None, "hypervisor", False),
        ("aarch64-apple-darwin", None, "hypervisor", True),
        ("aarch64-apple-darwin", "hypervisor", "hypervisor", True),
        ("aarch64-apple-darwin", "unicorn", "unicorn", False),
    ],
)
def test_build_signs_hvf_binaries_and_publishes_only_the_final_binary(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    host: str,
    training_engine: str | None,
    expected_engine: str,
    incomplete: bool,
) -> None:
    target = tmp_path / "target directory"
    destination = target / "release-emulator/fujimod-emulator"
    destination.parent.mkdir(parents=True)
    destination.write_text("previous build")
    libdir = tmp_path / "toolchain" / host / "lib"
    tool = libdir.parent / "bin/llvm-profdata"
    tool.parent.mkdir(parents=True)
    tool.touch()
    signed: list[str] = []
    compiled: list[str] = []

    def rustc(command: list[str], *, text: bool, cwd: Path) -> str:
        assert text and cwd == emulator_build.ROOT
        if command == ["rustc", "-vV"]:
            return f"rustc test\nhost: {host}\n"
        assert command == ["rustc", "--print", "target-libdir", "--target", host]
        return f"{libdir}\n"

    def run(
        command: Sequence[str | Path],
        *,
        check: bool,
        cwd: Path | None = None,
        env: dict[str, str] | None = None,
    ) -> None:
        assert check
        if command[0] == "codesign":
            assert command[:5] == [
                "codesign",
                "--sign",
                "-",
                "--force",
                "--entitlements",
            ]
            assert (
                Path(command[5])
                == emulator_build.ROOT / "crates/emulator-cli/entitlements.plist"
            )
            binary = Path(command[6])
            assert destination.read_text() == "previous build"
            signed.append(binary.read_text())
            return
        if command[0] == tool:
            assert not incomplete
            _, merge, option, output, *profiles = command
            assert (merge, option) == ("merge", "-o")
            assert [Path(path).parent.name for path in profiles] == ["run-2", "run-3"]
            Path(output).write_text("merged profiles")
            return
        assert cwd == emulator_build.ROOT and env is not None
        assert command[:5] == ["cargo", "build", "--locked", "--target", host]
        stage = Path(command[command.index("--target-dir") + 1])
        binary = stage / host / "release-emulator/fujimod-emulator"
        flags = env["CARGO_ENCODED_RUSTFLAGS"].split("\x1f")
        compiled.append(stage.name)
        assert destination.read_text() == "previous build"
        assert flags[0] == "-Ctarget-cpu=native"
        if stage.name == "instrumented":
            assert flags[1:] == [f"-Cprofile-generate={stage.parent}"]
        else:
            merged = stage.parent / "merged.profdata"
            if incomplete:
                assert flags[1:] == []
                assert not merged.exists()
            else:
                assert flags[1:] == [f"-Cprofile-use={merged}"]
                assert merged.read_text() == "merged profiles"
            assert not (stage.parent / "instrumented").exists()
        binary.parent.mkdir(parents=True)
        binary.write_text(stage.name)

    def train(
        binary: Path, camera: str, run: Path, *, minimum_frames: int
    ) -> list[Path]:
        assert binary.read_text() == "instrumented" and camera == "training camera"
        if expected_engine == "hypervisor":
            assert signed == ["instrumented"]
            assert minimum_frames == 4
        else:
            assert signed == []
            assert minimum_frames == 2
        run.mkdir()
        raw = run / "rust.profraw"
        raw.touch()
        if incomplete or run.name == "run-1":
            raise ValueError("incomplete boot")
        return [raw]

    def training_camera(update: Path, *, engine: str) -> str:
        assert update == tmp_path / "FWUP0030.DAT" and engine == expected_engine
        return "training camera"

    monkeypatch.setattr(subprocess, "check_output", rustc)
    monkeypatch.setattr(subprocess, "run", run)
    monkeypatch.setattr(emulator_build, "train", train)
    monkeypatch.setattr(emulator_build, "training_camera", training_camera)
    monkeypatch.setenv("CARGO_ENCODED_RUSTFLAGS", "-Ctarget-cpu=native")

    automatic_hvf = expected_engine == "hypervisor" and training_engine is None
    if incomplete and not automatic_hvf:
        with pytest.raises(ValueError, match="must complete twice"):
            emulator_build.build(
                tmp_path / "FWUP0030.DAT", target, training_engine=training_engine
            )
        assert compiled == ["instrumented"]
        assert signed == (["instrumented"] if expected_engine == "hypervisor" else [])
        assert destination.read_text() == "previous build"
        return

    assert (
        emulator_build.build(
            tmp_path / "FWUP0030.DAT", target, training_engine=training_engine
        )
        == destination
    )
    assert signed == (
        ["instrumented", "optimized"] if expected_engine == "hypervisor" else []
    )
    assert compiled == ["instrumented", "optimized"]
    assert destination.read_text() == "optimized"
    assert sorted(target.iterdir()) == [destination.parent]
