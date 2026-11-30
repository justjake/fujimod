"""Build the native emulator with fresh profiles from two X-T5 boots."""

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


def compile_emulator(
    host: str,
    target: Path,
    profile_flag: str | None,
    *,
    unicorn_profile_generate: Path | None = None,
    unicorn_profile_use: Path | None = None,
) -> Path:
    env = os.environ.copy()
    for key, profile in (
        ("FUJIMOD_UNICORN_GCC_PROFILE_GENERATE", unicorn_profile_generate),
        ("FUJIMOD_UNICORN_GCC_PROFILE_USE", unicorn_profile_use),
    ):
        env.pop(key, None)
        if profile is not None:
            env[key] = str(profile)
    if profile_flag is not None:
        # Explicit --target keeps the PGO flag off build scripts and proc macros.
        flags = env.get("CARGO_ENCODED_RUSTFLAGS", "").split("\x1f")
        if "CARGO_ENCODED_RUSTFLAGS" not in env:
            flags = shlex.split(env.get("RUSTFLAGS", ""))
        env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join([
            *filter(None, flags),
            profile_flag,
        ])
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


def training_camera(update: Path, *, engine: str) -> str:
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
        "engine": engine,
        "execution_policy": "interactive",
        "settings": {"language": "en", "setup": "done"},
        "firmware_files": {"update": str(update)},
    })


def sign_for_hypervisor(binary: Path) -> None:
    entitlements = ROOT / "crates/emulator-cli/entitlements.plist"
    subprocess.run(
        [
            "codesign",
            "--sign",
            "-",
            "--force",
            "--entitlements",
            str(entitlements),
            str(binary),
        ],
        check=True,
    )


def train(
    binary: Path,
    camera: str,
    run: Path,
    *,
    minimum_frames: int = 2,
    unicorn_profile: Path | None = None,
) -> list[Path]:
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
    native = run / "unicorn-profile"
    if unicorn_profile is not None:
        # GCC training has to execute Unicorn when the A53 defaults to Dynarmic.
        env["FUJIMOD_XP5_DYNARMIC_A64"] = "0"
        # GCC merges the new counters into this copy at exit. Each attempt
        # starts with only the counts from previously accepted boots.
        shutil.copytree(unicorn_profile, native)
        env.pop("GCOV_PREFIX", None)
        env.pop("GCOV_PREFIX_STRIP", None)
        env["FUJIMOD_UNICORN_GCOV_DIR"] = str(native)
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
    frames = len(list((run / "frames").glob("display-*/bank1-*.png")))
    if frames < minimum_frames:
        raise ValueError(
            f"Training produced {frames} bank 1 frames, expected at least {minimum_frames}"
        )
    raw = sorted(run.glob("*.profraw"))
    if not raw:
        raise ValueError("Training produced no Rust profiles")
    if unicorn_profile is not None and not any(native.glob("*.gcda")):
        raise ValueError("Training produced no Unicorn GCC profiles")
    return raw


def build(update: Path, target: Path, *, training_engine: str | None = None) -> Path:
    host, profdata = native_toolchain()
    apple_silicon = host == "aarch64-apple-darwin"
    engine = training_engine or ("hypervisor" if apple_silicon else "unicorn")
    use_hypervisor = engine == "hypervisor"
    if use_hypervisor and not apple_silicon:
        raise ValueError("Hypervisor training requires Apple Silicon")
    camera = training_camera(update, engine=engine)
    target.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".emulator-pgo-", dir=target) as scratch:
        work = Path(scratch)
        instrumented = work / "instrumented"
        native = work / "unicorn-profile"
        print(f"Building the instrumented emulator for {host}", flush=True)
        binary = compile_emulator(
            host,
            instrumented,
            f"-Cprofile-generate={work}",
            unicorn_profile_generate=native if "-linux-" in host else None,
        )
        unicorn_profile = native if native.is_dir() else None
        if use_hypervisor:
            sign_for_hypervisor(binary)
        # A windowed HVF boot can reach the guest limit at the third display
        # frame while initialization is still in progress. Train on boots
        # that reach a later frame and allow retries for host scheduling.
        minimum_frames = 4 if use_hypervisor else 2
        attempts = 5 if use_hypervisor else 3
        profiles = []
        completed = 0
        for attempt in range(1, attempts + 1):
            run = work / f"run-{attempt}"
            print(
                f"Training the emulator on X-T5 4.31 with {engine} (attempt {attempt})",
                flush=True,
            )
            try:
                profiles.extend(
                    train(
                        binary,
                        camera,
                        run,
                        minimum_frames=minimum_frames,
                        unicorn_profile=unicorn_profile,
                    )
                )
            except (
                ValueError,
                subprocess.CalledProcessError,
                subprocess.TimeoutExpired,
            ) as error:
                print(f"Training attempt {attempt} failed: {error}", file=sys.stderr)
                continue
            completed += 1
            if unicorn_profile is not None:
                unicorn_profile = run / "unicorn-profile"
            if completed == 2:
                break
        profile_flag = None
        if completed == 2:
            merged = work / "merged.profdata"
            subprocess.run([profdata, "merge", "-o", merged, *profiles], check=True)
            profile_flag = f"-Cprofile-use={merged}"
        elif use_hypervisor and training_engine is None:
            print(
                f"Only {completed} HVF training boots completed. Building the ThinLTO emulator without PGO.",
                file=sys.stderr,
                flush=True,
            )
        else:
            raise ValueError(
                "The X-T5 workload must complete twice to produce a PGO build"
            )
        # Release the first build's artifacts before starting the second build.
        shutil.rmtree(instrumented)
        optimization = "Rust PGO" if profile_flag is not None else "ThinLTO"
        if unicorn_profile is not None:
            optimization += " and Unicorn GCC PGO"
        print(f"Building the {optimization} emulator for {host}", flush=True)
        optimized = compile_emulator(
            host,
            work / "optimized",
            profile_flag,
            unicorn_profile_use=unicorn_profile,
        )
        if use_hypervisor:
            sign_for_hypervisor(optimized)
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
    parser.add_argument(
        "--training-engine",
        choices=("unicorn", "hypervisor"),
        help="engine for training boots (defaults to Hypervisor on Apple Silicon and Unicorn elsewhere)",
    )
    args = parser.parse_args()
    if sys.platform not in {"linux", "darwin"}:
        parser.error("Native PGO builds are supported on Linux and macOS")
    if args.training_update is None:
        parser.error(f"Supply the X-T5 4.31 update path or set {TRAINING_UPDATE_ENV}")
    target = (ROOT / os.environ.get("CARGO_TARGET_DIR", "target")).resolve()
    try:
        binary = build(
            args.training_update.resolve(), target, training_engine=args.training_engine
        )
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"Emulator build failed: {error}") from error
    print(f"Built {binary}")


if __name__ == "__main__":
    main()
