"""Build a native emulator from profiles collected on each bootable processor family."""

import argparse
import hashlib
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import cast

ROOT = Path(__file__).resolve().parents[1]
PROFILE = "release-emulator"
BINARY = "fujimod-emulator"
FLEET_ENV = "FUJIMOD_PGO_TRAINING_FLEET"
FAMILIES = frozenset({"exr2", "xpp", "xp4", "xp5"})


@dataclass(frozen=True)
class Workload:
    body: str
    family: str
    path: Path
    camera: dict[str, object]
    seconds: int | None
    instructions: int | None
    shooting_frames: frozenset[str]

    def camera_json(self, *, native_boot: bool) -> str:
        camera = self.camera.copy()
        if native_boot and self.family != "exr2":
            for name in ("boot", "boot_cache", "run_to_rec"):
                camera.pop(name, None)
        else:
            camera["boot_cache"] = False
            camera["run_to_rec"] = self.family == "exr2"
        return json.dumps(camera)


def _object(value: object, where: Path | str) -> dict[str, object]:
    if not isinstance(value, dict) or any(not isinstance(key, str) for key in value):
        raise ValueError(f"{where} must be a JSON object")
    return cast("dict[str, object]", value)


def _positive_integer(value: object, field: str, where: Path) -> int | None:
    if value is None:
        return None
    if not isinstance(value, int) or isinstance(value, bool) or value <= 0:
        raise ValueError(f"{where}: {field} must be a positive integer")
    return value


def load_fleet(
    manifest: Path, host: str, *, xp5_engine: str | None = None
) -> list[Workload]:
    apple_silicon = host == "aarch64-apple-darwin"
    engine = xp5_engine or ("hypervisor" if apple_silicon else "unicorn")
    if engine == "hypervisor" and not apple_silicon:
        raise ValueError("Hypervisor training requires Apple Silicon")
    document: object = json.loads(manifest.read_text())
    if not isinstance(document, list):
        raise ValueError(f"{manifest} must list training workloads")

    workloads = []
    for entry in document:
        recipe = _object(entry, manifest)
        if extra := recipe.keys() - {
            "camera",
            "seconds",
            "instructions",
            "shooting_frames",
        }:
            raise ValueError(f"{manifest}: unknown workload fields {sorted(extra)}")
        name = recipe.get("camera")
        if not isinstance(name, str) or not name:
            raise ValueError(f"{manifest}: each workload names a camera JSON file")
        path = (manifest.parent / name).resolve()
        camera = _object(json.loads(path.read_text()), path)
        body = camera.get("body")
        if not isinstance(body, str) or not re.fullmatch(r"[a-z0-9-]+", body):
            raise ValueError(f"{path}: expected a catalog body ID")
        reference = ROOT / "catalog" / "bodies" / body / "body.json"
        if not reference.is_file():
            raise ValueError(f"{path}: unknown body {body!r}")
        family = _object(json.loads(reference.read_text()), reference).get("soc_id")
        if not isinstance(family, str) or family not in FAMILIES:
            raise ValueError(f"{path}: no native boot workload for {body} ({family})")
        if camera.get("snapshot") is not None or camera.get("run_to_rec") is False:
            raise ValueError(f"{path}: training requires a fresh shooting-screen boot")

        seconds = _positive_integer(recipe.get("seconds"), "seconds", path)
        instructions = _positive_integer(
            recipe.get("instructions"), "instructions", path
        )
        frames = recipe.get("shooting_frames", [])
        if not isinstance(frames, list) or not all(
            isinstance(digest, str) and re.fullmatch(r"[0-9a-f]{64}", digest)
            for digest in frames
        ):
            raise ValueError(
                f"{path}: shooting_frames must list SHA-256 hashes of RGBA pixels"
            )
        if family != "xp5":
            # Explicit engines bypass the exact native backend preference.
            camera.pop("engine", None)
            camera.pop("execution_policy", None)
        if family == "exr2":
            if seconds is not None or instructions is not None or frames:
                raise ValueError(f"{path}: EXR II trains through its catalog REC check")
        elif family == "xp5":
            if seconds is None or instructions is not None or not frames:
                raise ValueError(f"{path}: XP5 needs seconds and shooting_frames")
            camera["engine"] = engine
            camera["execution_policy"] = (
                "interactive" if engine == "hypervisor" else "exact"
            )
        else:
            if instructions is None or seconds is not None or not frames:
                raise ValueError(
                    f"{path}: application startup needs instructions and shooting_frames"
                )

        workloads.append(
            Workload(
                body, family, path, camera, seconds, instructions, frozenset(frames)
            )
        )
    if missing := FAMILIES - {workload.family for workload in workloads}:
        raise ValueError(
            f"{manifest}: missing training workloads for {', '.join(sorted(missing))}"
        )
    return workloads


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


def cargo_environment(
    profile_flag: str | None,
    *,
    unicorn_profile_generate: Path | None = None,
    unicorn_profile_use: Path | None = None,
) -> dict[str, str]:
    env = os.environ.copy()
    for key, profile in (
        ("FUJIMOD_UNICORN_GCC_PROFILE_GENERATE", unicorn_profile_generate),
        ("FUJIMOD_UNICORN_GCC_PROFILE_USE", unicorn_profile_use),
    ):
        env.pop(key, None)
        if profile is not None:
            env[key] = str(profile)
    if profile_flag is not None:
        # An explicit Cargo target keeps these flags off build scripts and proc macros.
        flags = env.get("CARGO_ENCODED_RUSTFLAGS", "").split("\x1f")
        if "CARGO_ENCODED_RUSTFLAGS" not in env:
            flags = shlex.split(env.get("RUSTFLAGS", ""))
        env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join([
            *filter(None, flags),
            profile_flag,
        ])
    return env


def compile_emulator(
    host: str,
    target: Path,
    profile_flag: str | None,
    unicorn_profile_generate: Path | None = None,
    unicorn_profile_use: Path | None = None,
) -> Path:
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
            "--bin",
            BINARY,
        ],
        cwd=ROOT,
        env=cargo_environment(
            profile_flag,
            unicorn_profile_generate=unicorn_profile_generate,
            unicorn_profile_use=unicorn_profile_use,
        ),
        check=True,
    )
    return target / host / PROFILE / BINARY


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


def receipt(output: str) -> dict[str, object]:
    decoder = json.JSONDecoder()
    candidates = reversed([match.start() for match in re.finditer(r"(?m)^\{", output)])
    for offset in candidates:
        try:
            value, _ = decoder.raw_decode(output[offset:])
            return _object(value, "boot receipt")
        except ValueError:
            continue
    raise ValueError("the emulator returned no boot receipt")


def png_digest(path: Path) -> str:
    from PIL import Image

    with Image.open(path) as png:
        return hashlib.sha256(png.convert("RGBA").tobytes()).hexdigest()


def check_boot(
    workload: Workload, report: dict[str, object], frame_digests: Sequence[str]
) -> None:
    if workload.family == "exr2":
        if report.get("stage") != "REC" or report.get("cached"):
            raise ValueError("an uncached EXR II boot to REC is required")
        return

    state = _object(report.get("state"), "boot state")
    if not state.get("counts_as_boot") or state.get("failure"):
        raise ValueError("the board did not complete a strict boot")
    if workload.seconds is not None and (
        report.get("stop_reason") != "guest-time-limit"
        or report.get("now") != workload.seconds * 1_000_000_000
    ):
        raise ValueError("the XP5 boot did not reach its guest-time limit")
    if workload.instructions is not None:
        counts = report.get("instructions")
        if (
            not isinstance(counts, list)
            or not all(isinstance(count, int) for count in counts)
            or sum(counts) < workload.instructions
        ):
            raise ValueError("the application boot did not reach its instruction limit")
    if workload.shooting_frames.isdisjoint(frame_digests):
        raise ValueError("the boot did not show a verified shooting frame")


def training_boot(
    command: Sequence[str], workload: Workload, run: Path, env: dict[str, str]
) -> dict[str, object]:
    with (run / "boot.log").open("w+") as log:
        subprocess.run(
            command,
            cwd=workload.path.parent,
            env=env,
            stdout=log,
            stderr=subprocess.STDOUT,
            timeout=180,
            check=True,
        )
        log.seek(0)
        return receipt(log.read())


def cli_launcher(host: str, binary: Path, _work: Path) -> Launcher:
    if host == "aarch64-apple-darwin":
        sign_for_hypervisor(binary)

    def launch(workload: Workload, run: Path, env: dict[str, str]) -> None:
        camera = workload.camera_json(native_boot=True)
        if workload.family == "exr2":
            report = training_boot(
                [str(binary), "open", "--camera", camera], workload, run, env
            )
            check_boot(workload, report, [])
            return
        frames = run / "frames"
        command = [str(binary), "boot", "--camera", camera, "--output", str(frames)]
        if workload.seconds is not None:
            command.extend(["--seconds", str(workload.seconds)])
        if workload.instructions is not None:
            command.extend(["--instruction-limit", str(workload.instructions)])
        report = training_boot(command, workload, run, env)
        check_boot(
            workload, report, [png_digest(path) for path in frames.rglob("bank*-*.png")]
        )

    return launch


type Launcher = Callable[[Workload, Path, dict[str, str]], None]
type Compile = Callable[[str, Path, str | None, Path | None, Path | None], Path]
type PrepareLauncher = Callable[[str, Path, Path], Launcher]


def collect_profiles(
    workloads: Sequence[Workload], launch: Launcher, work: Path, profdata: Path
) -> tuple[Path, Path | None]:
    native = work / "unicorn-profile"
    unicorn_profile = native if native.is_dir() else None
    profiles: list[Path] = []
    for index, workload in enumerate(workloads, 1):
        accepted = 0
        attempts = 5 if workload.camera.get("engine") == "hypervisor" else 3
        for attempt in range(1, attempts + 1):
            run = work / f"{index}-{workload.body}-{attempt}"
            run.mkdir()
            print(
                f"Training on {workload.body} ({workload.family}), attempt {attempt}",
                flush=True,
            )
            env = {
                name: value
                for name, value in os.environ.items()
                if not name.startswith("FUJIMOD_")
                and name not in {"GCOV_PREFIX", "GCOV_PREFIX_STRIP"}
            }
            env["LLVM_PROFILE_FILE"] = str(run / "%m-%p.profraw")
            env["FUJIMOD_STATE_DIR"] = str(run / "state")
            next_unicorn = run / "unicorn-profile"
            if unicorn_profile is not None:
                # GCC training has to execute Unicorn when the A53 defaults to Dynarmic.
                env["FUJIMOD_XP5_DYNARMIC_A64"] = "0"
                # GCC merges at process exit. Rejected attempts must contribute no counts.
                shutil.copytree(unicorn_profile, next_unicorn)
                env["FUJIMOD_UNICORN_GCOV_DIR"] = str(next_unicorn)
            try:
                launch(workload, run, env)
                raw = sorted(run.glob("*.profraw"))
                if not raw:
                    raise ValueError("the boot produced no Rust profiles")
            except (
                ValueError,
                OSError,
                subprocess.CalledProcessError,
                subprocess.TimeoutExpired,
            ) as error:
                print(
                    f"{workload.body}: {error}. Boot log: {run / 'boot.log'}",
                    file=sys.stderr,
                )
                if (log := run / "boot.log").is_file():
                    with log.open("rb") as handle:
                        handle.seek(max(0, log.stat().st_size - 4096))
                        print(handle.read().decode(errors="replace"), file=sys.stderr)
                continue
            profiles.extend(raw)
            if unicorn_profile is not None:
                unicorn_profile = next_unicorn
            accepted += 1
            if accepted == 2:
                break
        if accepted < 2:
            raise ValueError(
                f"{workload.body} passed {accepted} of 2 required training boots"
            )

    if unicorn_profile is not None and not any(unicorn_profile.glob("*.gcda")):
        raise ValueError("the training fleet produced no Unicorn profiles")
    merged = work / "merged.profdata"
    subprocess.run([profdata, "merge", "-o", merged, *profiles], check=True)
    return merged, unicorn_profile


def build_profiled(
    host: str,
    profdata: Path,
    workloads: Sequence[Workload],
    work: Path,
    compile_artifact: Compile,
    prepare_launcher: PrepareLauncher,
) -> Path:
    instrumented = work / "instrumented"
    print(f"Building the instrumented artifact for {host}", flush=True)
    binary = compile_artifact(
        host,
        instrumented,
        f"-Cprofile-generate={work}",
        work / "unicorn-profile" if "-linux-" in host else None,
        None,
    )
    launch = prepare_launcher(host, binary, work)
    merged, native = collect_profiles(workloads, launch, work, profdata)
    # Free the instrumented build's artifacts before linking the final build.
    shutil.rmtree(instrumented)
    print(f"Building the fleet-trained artifact for {host}", flush=True)
    return compile_artifact(
        host, work / "optimized", f"-Cprofile-use={merged}", None, native
    )


def build(manifest: Path, target: Path, *, training_engine: str | None = None) -> Path:
    host, profdata = native_toolchain()
    workloads = load_fleet(manifest, host, xp5_engine=training_engine)
    target.mkdir(parents=True, exist_ok=True)
    destination = target / PROFILE / BINARY
    with tempfile.TemporaryDirectory(prefix=".emulator-pgo-", dir=target) as scratch:
        optimized = build_profiled(
            host, profdata, workloads, Path(scratch), compile_emulator, cli_launcher
        )
        if host == "aarch64-apple-darwin":
            sign_for_hypervisor(optimized)
        destination.parent.mkdir(parents=True, exist_ok=True)
        optimized.replace(destination)
    return destination


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "training_fleet",
        nargs="?",
        type=Path,
        default=os.environ.get(FLEET_ENV),
        help=f"training fleet JSON (defaults to ${FLEET_ENV})",
    )
    parser.add_argument(
        "--training-engine",
        choices=("unicorn", "hypervisor"),
        help="XP5 host engine (defaults to Hypervisor on Apple Silicon and Unicorn elsewhere)",
    )
    args = parser.parse_args()
    if sys.platform not in {"linux", "darwin"}:
        parser.error("Native PGO builds are supported on Linux and macOS")
    if args.training_fleet is None:
        parser.error(f"Supply a training fleet JSON file or set {FLEET_ENV}")
    target = (ROOT / os.environ.get("CARGO_TARGET_DIR", "target")).resolve()
    try:
        binary = build(
            args.training_fleet.resolve(), target, training_engine=args.training_engine
        )
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"Emulator build failed: {error}") from error
    print(f"Built {binary}")


if __name__ == "__main__":
    main()
