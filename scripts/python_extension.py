"""Build the Python extension and install it only after it loads.

Writing the extension in place would let a failed, partial or reduced-feature
build break every process that shares the checkout. This builds it with Cargo's
release profile (the profile every optimized local build shares), loads it in a
fresh interpreter, requires every default-feature module, and then renames it
over the installed file. A build that fails any step leaves the installed
extension untouched. The running environment gets the same `fujimod.pth`
source-path file an editable install writes.

    uv run --locked python scripts/python_extension.py
"""

import argparse
import hashlib
import importlib.util
import json
import os
import shutil
import site
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import TYPE_CHECKING, Protocol, cast

import emulator_build as pgo

if TYPE_CHECKING:
    from fujimod._native import emulator as EmulatorApi

ROOT = Path(__file__).resolve().parents[1]
PACKAGE = ROOT / "bindings/python/python/fujimod"
NAME = "_native.abi3.so"
MODULES = ("catalog", "corpus", "emulator", "firmware", "recording", "remote", "usb")
CHECK = """
import importlib.util, sys
spec = importlib.util.spec_from_file_location('fujimod._native', sys.argv[1])
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)
missing = [name for name in sys.argv[2:] if not hasattr(module, name)]
if missing:
    raise SystemExit('extension lacks modules: ' + ', '.join(missing))
"""


def build(
    *,
    dynarmic: bool,
    host: str | None = None,
    target: Path | None = None,
    profile_flag: str | None = None,
    unicorn_profile_generate: Path | None = None,
    unicorn_profile_use: Path | None = None,
) -> Path:
    """Build the extension library and return its path."""
    native_options = ["--release"]
    if host is not None and target is not None:
        native_options = [
            "--profile",
            pgo.PROFILE,
            "--target",
            host,
            "--target-dir",
            str(target),
        ]
    built = subprocess.run(
        [
            "cargo",
            "build",
            "--locked",
            *native_options,
            "--manifest-path",
            "bindings/python/module/Cargo.toml",
            "--lib",
            "--message-format=json-render-diagnostics",
            *([] if dynarmic else ["--no-default-features", "--features", "emulator"]),
        ],
        cwd=ROOT,
        env=pgo.cargo_environment(
            profile_flag,
            unicorn_profile_generate=unicorn_profile_generate,
            unicorn_profile_use=unicorn_profile_use,
        )
        if host is not None
        else None,
        check=True,
        stdout=subprocess.PIPE,
        text=True,
    )
    for line in built.stdout.splitlines():
        message = json.loads(line)
        if (
            message.get("reason") == "compiler-artifact"
            and "cdylib" in message["target"]["crate_types"]
        ):
            return Path(
                next(f for f in message["filenames"] if f.endswith((".dylib", ".so")))
            )
    raise SystemExit("cargo built no extension library")


class _NativeModule(Protocol):
    @property
    def emulator(self) -> type[EmulatorApi]: ...


def _import_extension(library: Path) -> _NativeModule:
    name = "fujimod._native"
    spec = importlib.util.spec_from_file_location(name, library)
    if spec is None or spec.loader is None:
        raise ValueError(f"Could not load the instrumented extension {library}")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return cast(_NativeModule, module)


def train_camera(library: str, camera: str, seconds: str, instructions: str) -> None:
    board = _import_extension(Path(library)).emulator.Board.open_camera(camera)
    try:
        if not seconds and not instructions:
            status = pgo.receipt(board.status())
            print(
                json.dumps({
                    "stage": "REC"
                    if status.get("status") == "rec"
                    else status.get("status"),
                    "status": status,
                })
            )
            return

        observed: set[str] = set()
        sequences: dict[int, int] = {}

        def capture() -> None:
            for bank, sequence, _width, _height, rgba in board.display_frames():
                if sequences.get(bank) != sequence:
                    sequences[bank] = sequence
                    observed.add(hashlib.sha256(rgba).hexdigest())

        initial = sum(board.instructions)
        if seconds:
            ticks = int(seconds) * 1_000_000_000
            # Observe the latest frame at every display interval, including
            # transient shooting frames replaced by the end of the trace.
            for tick in range(25_000_000, ticks + 1, 25_000_000):
                board.run_until(tick, board.boot_quantum)
                capture()
        else:
            remaining = int(instructions)
            while remaining > 0:
                batch = min(10_000_000, remaining)
                board.run_for_instructions(batch, board.boot_quantum)
                capture()
                left = int(instructions) - (sum(board.instructions) - initial)
                if left >= remaining:
                    raise ValueError("the application made no instruction progress")
                remaining = left

        print(
            json.dumps({
                "now": board.now,
                "stop_reason": "guest-time-limit" if seconds else "instruction-limit",
                "instructions": board.instructions,
                "state": pgo.receipt(board.state()),
                "frames": sorted(observed),
            })
        )
    finally:
        board.close()


def python_launcher(host: str, library: Path, work: Path) -> pgo.Launcher:
    # Importing as an extension needs the Python suffix even on macOS.
    extension = work / NAME
    shutil.copyfile(library, extension)
    interpreter = Path(sys.executable)
    if host == "aarch64-apple-darwin":
        # HVF checks the executable's entitlement. Leave the installed Python
        # executable alone and use its original standard library.
        interpreter = work / "python"
        shutil.copy2(sys.executable, interpreter)
        pgo.sign_for_hypervisor(interpreter)

    call = (
        "import sys; sys.path.insert(0, sys.argv.pop(1)); "
        "from python_extension import train_camera; train_camera(*sys.argv[1:])"
    )

    def launch(workload: pgo.Workload, run: Path, env: dict[str, str]) -> None:
        if host == "aarch64-apple-darwin":
            env["PYTHONHOME"] = sys.base_prefix
        command = [
            str(interpreter),
            "-c",
            call,
            str(ROOT / "scripts"),
            str(extension),
            workload.camera_json(native_boot=False),
            str(workload.seconds or ""),
            str(workload.instructions or ""),
        ]
        report = pgo.training_boot(command, workload, run, env)
        frames = report.get("frames", [])
        if not isinstance(frames, list) or not all(
            isinstance(frame, str) for frame in frames
        ):
            raise ValueError("the Python boot returned invalid frame digests")
        pgo.check_boot(workload, report, frames)

    return launch


def install(library: Path) -> None:
    candidate = PACKAGE / f"._native.new-{os.getpid()}.abi3.so"
    try:
        shutil.copyfile(library, candidate)
        candidate.chmod(0o755)
        subprocess.run(
            [sys.executable, "-c", CHECK, str(candidate), *MODULES], check=True
        )
        os.replace(candidate, PACKAGE / NAME)
    finally:
        candidate.unlink(missing_ok=True)
    (Path(site.getsitepackages()[0]) / "fujimod.pth").write_text(
        str(PACKAGE.parent) + "\n"
    )
    print(f"Installed {PACKAGE / NAME}")


def main() -> None:
    parser = argparse.ArgumentParser(
        description="Build and install the native Python extension."
    )
    parser.add_argument(
        "--no-dynarmic", action="store_true", help="build with Unicorn only"
    )
    parser.add_argument(
        "--training-fleet",
        type=Path,
        help="build with PGO using the native camera training fleet",
    )
    args = parser.parse_args()
    if args.training_fleet is None:
        install(build(dynarmic=not args.no_dynarmic))
        return

    host, profdata = pgo.native_toolchain()
    workloads = pgo.load_fleet(args.training_fleet.resolve(), host)
    target = (ROOT / os.environ.get("CARGO_TARGET_DIR", "target")).resolve()
    target.mkdir(parents=True, exist_ok=True)

    def compile_artifact(
        host: str,
        target: Path,
        flag: str | None,
        native_generate: Path | None,
        native_use: Path | None,
    ) -> Path:
        return build(
            dynarmic=not args.no_dynarmic,
            host=host,
            target=target,
            profile_flag=flag,
            unicorn_profile_generate=native_generate,
            unicorn_profile_use=native_use,
        )

    with tempfile.TemporaryDirectory(prefix=".python-pgo-", dir=target) as scratch:
        extension = pgo.build_profiled(
            host, profdata, workloads, Path(scratch), compile_artifact, python_launcher
        )
        install(extension)


if __name__ == "__main__":
    main()
