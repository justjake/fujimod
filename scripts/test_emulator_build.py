import subprocess
from collections.abc import Sequence
from pathlib import Path

import emulator_build
import pytest


def test_training_reads_the_report_after_device_messages(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    run = tmp_path / "run"
    raw = run / "test.profraw"

    def boot(
        command: list[str], **_options: object
    ) -> subprocess.CompletedProcess[str]:
        display = run / "frames/display-ff9a0000"
        display.mkdir(parents=True)
        (display / "bank1-000001.png").touch()
        (display / "bank1-000002.png").touch()
        raw.touch()
        return subprocess.CompletedProcess(
            command,
            0,
            "display bank1 frame1 960x640\n{\n"
            '  "now": 2000000000,\n  "stop_reason": "guest-time-limit"\n}\n',
        )

    monkeypatch.setattr(subprocess, "run", boot)
    assert emulator_build.train(tmp_path / "emulator", "camera", run) == [raw]


@pytest.mark.parametrize("host", ["aarch64-unknown-linux-gnu", "aarch64-apple-darwin"])
def test_build_uses_matching_llvm_tools_and_publishes_only_the_final_binary(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, host: str
) -> None:
    target = tmp_path / "target directory"
    destination = target / "release-emulator/fujimod-emulator"
    destination.parent.mkdir(parents=True)
    destination.write_text("previous build")
    libdir = tmp_path / "toolchain" / host / "lib"
    tool = libdir.parent / "bin/llvm-profdata"
    tool.parent.mkdir(parents=True)
    tool.touch()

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
        if command[0] == tool:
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
        assert destination.read_text() == "previous build"
        assert flags[:-1] == ["-Ctarget-cpu=native"]
        if stage.name == "instrumented":
            assert flags[-1] == f"-Cprofile-generate={stage.parent}"
        else:
            merged = stage.parent / "merged.profdata"
            assert flags[-1] == f"-Cprofile-use={merged}"
            assert merged.read_text() == "merged profiles"
            assert not (stage.parent / "instrumented").exists()
        binary.parent.mkdir(parents=True)
        binary.write_text(stage.name)

    def train(binary: Path, camera: str, run: Path) -> list[Path]:
        assert binary.read_text() == "instrumented" and camera == "training camera"
        run.mkdir()
        raw = run / "rust.profraw"
        raw.touch()
        if run.name == "run-1":
            raise ValueError("incomplete boot")
        return [raw]

    def training_camera(update: Path) -> str:
        assert update == tmp_path / "FWUP0030.DAT"
        return "training camera"

    monkeypatch.setattr(subprocess, "check_output", rustc)
    monkeypatch.setattr(subprocess, "run", run)
    monkeypatch.setattr(emulator_build, "train", train)
    monkeypatch.setattr(emulator_build, "training_camera", training_camera)
    monkeypatch.setenv("CARGO_ENCODED_RUSTFLAGS", "-Ctarget-cpu=native")

    assert emulator_build.build(tmp_path / "FWUP0030.DAT", target) == destination
    assert destination.read_text() == "optimized"
    assert sorted(target.iterdir()) == [destination.parent]
