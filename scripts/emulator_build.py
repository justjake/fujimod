"""Build the native emulator with a fresh Rust PGO profile."""

import argparse
import hashlib
import json
import os
import shlex
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PROFILE = "release-emulator"
BINARY = "fujimod-emulator"
TRAINING_UPDATE_ENV = "FUJIMOD_PGO_TRAINING_UPDATE"


def native_toolchain() -> tuple[str, Path]:
    version = subprocess.check_output(["rustc", "-vV"], text=True, cwd=ROOT)
    host = next(
        line.removeprefix("host: ")
        for line in version.splitlines()
        if line.startswith("host: ")
    )
    libdir = subprocess.check_output(
        ["rustc", "--print", "target-libdir", "--target", host], text=True, cwd=ROOT
    ).strip()
    profdata = Path(libdir).parent / "bin" / "llvm-profdata"
    if not profdata.is_file():
        raise ValueError(
            f"Install the llvm-tools component for {host} with mise install"
        )
    return host, profdata


def compile_emulator(host: str, target: Path, profile_flag: str) -> Path:
    env = os.environ.copy()
    # Explicit --target keeps the PGO flag off build scripts and proc macros.
    flags = env.get("CARGO_ENCODED_RUSTFLAGS", "").split("\x1f")
    if "CARGO_ENCODED_RUSTFLAGS" not in env:
        flags = shlex.split(env.get("RUSTFLAGS", ""))
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join([*filter(None, flags), profile_flag])
    subprocess.run(
        [
            "cargo",
            "build",
            "--locked",
            "--target",
            host,
            "--target-dir",
            str(target),
            "--profile",
            PROFILE,
            "-p",
            "fujimod-emulator-cli",
            "--features",
            "dynarmic",
            "--bin",
            BINARY,
        ],
        cwd=ROOT,
        env=env,
        check=True,
    )
    return target / host / PROFILE / BINARY


def training_camera(update: Path) -> str:
    manifest_path = ROOT / "catalog/firmware/xt5/4.31/firmware.json"
    manifest = json.loads(manifest_path.read_text())
    expected = manifest["update"]
    with update.open("rb") as firmware:
        if (
            update.stat().st_size != expected["size"]
            or hashlib.file_digest(firmware, "sha256").hexdigest() != expected["sha256"]
        ):
            raise ValueError(
                f"{update} does not match the catalog's X-T5 4.31 firmware update"
            )
    return json.dumps({
        "body": manifest["body_id"],
        "firmware": manifest["version"],
        "engine": "unicorn",
        "execution_policy": "interactive",
        "settings": {"language": "en", "setup": "done"},
        "firmware_files": {"update": str(update)},
    })


def train(binary: Path, camera: str, run: Path) -> list[Path]:
    run.mkdir()
    # Isolate the training run from emulator debugging and tuning overrides.
    env = {
        key: value
        for key, value in os.environ.items()
        if not key.startswith("FUJIMOD_")
    }
    env["LLVM_PROFILE_FILE"] = str(run / "%m-%p.profraw")
    env["FUJIMOD_XP5_PARALLEL_WINDOWS"] = "1"
    env["FUJIMOD_UNICORN_WORKERS"] = "0"
    result = subprocess.run(
        [
            str(binary),
            "boot",
            "--camera",
            camera,
            "--cpu-backend",
            "dynarmic",
            "--seconds",
            "2",
            "--wall-seconds",
            "60",
            "--status-every",
            "0.1",
            "--output",
            str(run / "frames"),
        ],
        env=env,
        cwd=ROOT,
        check=True,
        timeout=90,
        stdout=subprocess.PIPE,
        text=True,
    )
    # The CLI writes device messages before its final pretty-printed report.
    report = json.loads(result.stdout[result.stdout.rfind("\n{") + 1 :])
    if report["stop_reason"] != "guest-time-limit" or report["now"] != 2_000_000_000:
        raise ValueError(
            f"Training stopped at tick {report['now']} ({report['stop_reason']})"
        )
    if len(list((run / "frames").glob("display-*/bank1-*.png"))) < 2:
        raise ValueError("Training did not progress past the first bank 1 frame")
    raw = sorted(run.glob("*.profraw"))
    if not raw:
        raise ValueError("Training produced no Rust profiles")
    return raw


def build(update: Path, target: Path) -> Path:
    camera = training_camera(update)
    host, profdata = native_toolchain()
    target.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".emulator-pgo-", dir=target) as scratch:
        work = Path(scratch)
        instrumented = work / "instrumented"
        print(f"Building the instrumented emulator for {host}", flush=True)
        binary = compile_emulator(host, instrumented, f"-Cprofile-generate={work}")
        profiles = []
        completed = 0
        for attempt in range(1, 4):
            print(f"Training the emulator on X-T5 4.31 (attempt {attempt})", flush=True)
            try:
                profiles.extend(train(binary, camera, work / f"run-{attempt}"))
            except (
                ValueError,
                subprocess.CalledProcessError,
                subprocess.TimeoutExpired,
            ) as error:
                print(f"Training attempt {attempt} failed: {error}", file=sys.stderr)
                continue
            completed += 1
            if completed == 2:
                break
        if completed < 2:
            raise ValueError(
                "The X-T5 workload must complete twice to produce a PGO build"
            )
        merged = work / "merged.profdata"
        subprocess.run([profdata, "merge", "-o", merged, *profiles], check=True)
        # Release the first build's artifacts before starting the second build.
        shutil.rmtree(instrumented)
        print(f"Building the PGO emulator for {host}", flush=True)
        optimized = compile_emulator(
            host, work / "optimized", f"-Cprofile-use={merged}"
        )
        destination = target / PROFILE / BINARY
        destination.parent.mkdir(parents=True, exist_ok=True)
        optimized.replace(destination)
    return destination


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "training_update",
        nargs="?",
        type=Path,
        default=os.environ.get(TRAINING_UPDATE_ENV),
        help=f"X-T5 4.31 firmware update DAT (defaults to ${TRAINING_UPDATE_ENV})",
    )
    args = parser.parse_args()
    if sys.platform not in {"linux", "darwin"}:
        parser.error("Native PGO builds are supported on Linux and macOS")
    if args.training_update is None:
        parser.error(f"Supply the X-T5 4.31 update path or set {TRAINING_UPDATE_ENV}")
    target = (ROOT / os.environ.get("CARGO_TARGET_DIR", "target")).resolve()
    try:
        binary = build(args.training_update.resolve(), target)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"Emulator build failed: {error}") from error
    print(f"Built {binary}")


if __name__ == "__main__":
    main()
