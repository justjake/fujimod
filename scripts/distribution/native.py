"""Build repaired native wheels and standalone command archives on their host.

Requires uv, Rust, recursive submodules, CMake, Ninja and Boost headers. Linux
builds target Ubuntu 24.04's glibc 2.39 baseline; macOS builds target macOS 15.
Run on the matching architecture. No emulated programs or devices are opened.
"""

import argparse
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BINARIES = ("fujimod-mcp", "fujimod-emulator")
PLATFORMS = {
    "linux-arm64": ("Linux", "aarch64", "linux_aarch64", "manylinux_2_39_aarch64"),
    "linux-x64": ("Linux", "x86_64", "linux_x86_64", "manylinux_2_39_x86_64"),
    "macos-arm64": ("Darwin", "arm64", "macosx_15_0_arm64", "macosx_15_0_arm64"),
}


def run(
    command: list[str], *, cwd: Path = ROOT, env: dict[str, str] | None = None
) -> None:
    subprocess.run(command, cwd=cwd, env=env, check=True)


def tool(requirement: str, executable: str, *args: str) -> list[str]:
    return ["uv", "tool", "run", "--from", requirement, executable, *args]


def only_wheel(directory: Path) -> Path:
    wheels = list(directory.glob("*.whl"))
    if len(wheels) != 1:
        raise ValueError(f"expected one wheel in {directory}, found {len(wheels)}")
    return wheels[0]


def unpack(wheel: Path, directory: Path) -> None:
    with zipfile.ZipFile(wheel) as archive:
        archive.extractall(directory)
        for entry in archive.infolist():
            mode = entry.external_attr >> 16
            if mode:
                (directory / entry.filename).chmod(mode & 0o777)


def notices(destination: Path) -> None:
    """Keep the source layout so identically named upstream licenses coexist."""
    paths = {ROOT / "LICENSE", ROOT / "bindings/python/NOTICE"}
    for vendor in (
        ROOT / "crates/emulator-cpu-unicorn/vendor/unicorn",
        ROOT / "crates/emulator-cpu-dynarmic/vendor/dynarmic",
    ):
        for pattern in ("LICENSE*", "COPYING*", "NOTICE*"):
            paths.update(vendor.rglob(pattern))
    for path in sorted(paths):
        if path.is_file():
            target = destination / path.relative_to(ROOT)
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, target)


def pack(directory: Path, output: Path) -> Path:
    output.mkdir(parents=True)
    run(
        tool(
            "wheel>=0.46,<1", "wheel", "pack", str(directory), "--dest-dir", str(output)
        )
    )
    return only_wheel(output)


def repair(wheel: Path, output: Path, target: str, env: dict[str, str]) -> Path:
    output.mkdir(parents=True)
    if target.startswith("linux-"):
        run(
            [
                "uv",
                "tool",
                "run",
                "--with",
                "patchelf>=0.17,<1",
                "--from",
                "auditwheel>=6.5,<7",
                "auditwheel",
                "repair",
                "--plat",
                PLATFORMS[target][3],
                "--wheel-dir",
                str(output),
                str(wheel),
            ],
            env=env,
        )
    else:
        run(
            tool(
                "delocate>=0.13,<1",
                "delocate-wheel",
                "--require-archs",
                "arm64",
                "--sanitize-rpaths",
                "--wheel-dir",
                str(output),
                str(wheel),
            ),
            env=env,
        )
    return only_wheel(output)


def add_notices(wheel: Path, work: Path) -> Path:
    directory = work / "python-notices"
    unpack(wheel, directory)
    metadata = next(directory.glob("*.dist-info"))
    licenses = metadata / "licenses" / "native"
    notices(licenses)
    metadata_path = metadata / "METADATA"
    content = metadata_path.read_text()
    headers, separator, body = content.partition("\n\n")
    entries = "".join(
        f"\nLicense-File: {path.relative_to(metadata / 'licenses').as_posix()}"
        for path in sorted(licenses.rglob("*"))
        if path.is_file()
    )
    metadata_path.write_text(headers + entries + separator + body)
    return pack(directory, work / "python-noticed")


def cli_wheel(build: Path, work: Path, target: str, version: str, sha: str) -> Path:
    """A wheel carrier lets standard repair tools discover transitive libraries.

    Keep executables at bin/ rather than the wheel's scripts install scheme:
    the repaired relative library paths then survive extraction into a tarball.
    This carrier is internal and never published as a Python package.
    """
    directory = work / "cli"
    scripts = directory / "bin"
    scripts.mkdir(parents=True)
    for name in BINARIES:
        shutil.copy2(build / name, scripts / name)
        (scripts / name).chmod(0o755)
    metadata = directory / f"fujimod_cli-{version}.dist-info"
    metadata.mkdir()
    (metadata / "METADATA").write_text(
        f"Metadata-Version: 2.4\nName: fujimod-cli\nVersion: {version}\n\n"
    )
    (metadata / "WHEEL").write_text(
        "Wheel-Version: 1.0\nGenerator: fujimod-distribution\nRoot-Is-Purelib: false\n"
        f"Tag: py3-none-{PLATFORMS[target][2]}\n"
    )
    notices(directory / "licenses")
    (directory / "build.json").write_text(
        json.dumps({"sha": sha, "platform": target}) + "\n"
    )
    return pack(directory, work / "cli-wheel")


def sign_commands(directory: Path) -> None:
    for name in BINARIES:
        run([
            "codesign",
            "--force",
            "--sign",
            "-",
            "--entitlements",
            str(ROOT / "crates/emulator-cli/entitlements.plist"),
            str(directory / "bin" / name),
        ])


def smoke(wheel: Path, archive: Path, work: Path) -> None:
    # A sanitized environment and an external working directory
    # prevent editable installs, loader paths and the checkout hiding omissions.
    directory = work / "smoke"
    directory.mkdir()
    env = {
        key: value
        for key, value in os.environ.items()
        if not key.startswith(("PYTHON", "LD_", "DYLD_", "FUJIMOD_", "CARGO_"))
        and key not in {"VIRTUAL_ENV", "CONDA_PREFIX"}
    }
    env["XDG_CONFIG_HOME"] = str(directory / "config")
    env["XDG_CACHE_HOME"] = str(directory / "cache")
    environment = directory / "venv"
    run(
        ["uv", "venv", "--python", sys.executable, str(environment)],
        cwd=directory,
        env=env,
    )
    interpreter = environment / "bin/python"
    run(
        [
            "uv",
            "pip",
            "install",
            "--python",
            str(interpreter),
            "--no-deps",
            "--no-index",
            str(wheel),
        ],
        cwd=directory,
        env=env,
    )
    run(
        [
            str(interpreter),
            "-I",
            "-c",
            "import pathlib,sys,fujimod; from fujimod import _native; "
            "from fujimod.emulator import Board; "
            "assert pathlib.Path(fujimod.__file__).is_relative_to(sys.prefix); "
            "assert all(hasattr(_native,n) for n in "
            "('catalog','corpus','emulator','firmware','recording','remote','usb'))",
        ],
        cwd=directory,
        env=env,
    )
    commands = directory / "commands"
    with tarfile.open(archive) as tar:
        tar.extractall(commands, filter="data")
    for name in BINARIES:
        run([str(commands / "bin" / name), "--help"], cwd=directory, env=env)


def build(output: Path, target: str, sha: str) -> None:
    expected = PLATFORMS[target]
    if (platform.system(), platform.machine()) != expected[:2]:
        raise ValueError(f"{target} requires host {expected[0]} {expected[1]}")
    if not re.fullmatch(r"[0-9a-f]{40}", sha):
        raise ValueError("--sha must be a full lowercase Git commit SHA")
    revision = subprocess.check_output(
        ["git", "rev-parse", "HEAD"], cwd=ROOT, text=True
    ).strip()
    if revision != sha:
        raise ValueError("--sha does not match the checked-out revision")
    env = os.environ.copy()
    env.update(
        PYO3_NO_PYTHON="1", CARGO_INCREMENTAL="0", CARGO_PROFILE_RELEASE_STRIP="symbols"
    )
    if target == "macos-arm64":
        env["MACOSX_DEPLOYMENT_TARGET"] = "15.0"
    output.mkdir(parents=True, exist_ok=True)
    version = tomllib.loads((ROOT / "bindings/python/pyproject.toml").read_text())[
        "project"
    ]["version"]
    # Place scratch output outside the checkout. Only completed, smoke-tested
    # artifacts are copied into the publication directory.
    with tempfile.TemporaryDirectory(prefix="fujimod-native-") as temporary:
        work = Path(temporary)
        raw = work / "python-raw"
        run(
            tool(
                "maturin>=1.16,<2",
                "maturin",
                "build",
                "--release",
                "--locked",
                "--manifest-path",
                str(ROOT / "bindings/python/module/Cargo.toml"),
                "--interpreter",
                sys.executable,
                "--out",
                str(raw),
                "--auditwheel",
                "skip",
                "--compatibility",
                "linux" if target.startswith("linux-") else "pypi",
            ),
            cwd=ROOT / "bindings/python",
            env=env,
        )
        wheel = repair(
            add_notices(only_wheel(raw), work), work / "python-repaired", target, env
        )
        run(
            [
                "cargo",
                "build",
                "--release",
                "--locked",
                "-p",
                "fujimod-mcp",
                "-p",
                "fujimod-emulator-cli",
                "--bin",
                "fujimod-mcp",
                "--bin",
                "fujimod-emulator",
            ],
            env=env,
        )
        cargo_target = Path(env.get("CARGO_TARGET_DIR", ROOT / "target"))
        if not cargo_target.is_absolute():
            cargo_target = ROOT / cargo_target
        carrier = cli_wheel(cargo_target / "release", work, target, version, sha)
        repaired_cli = repair(carrier, work / "cli-repaired", target, env)
        payload = work / "payload"
        unpack(repaired_cli, payload)
        # Keep repair metadata and SBOMs alongside the notices.
        if target == "macos-arm64":
            sign_commands(payload)
        archive = work / f"fujimod-cli-{target}.tar.gz"
        with tarfile.open(archive, "w:gz") as tar:
            for path in sorted(payload.iterdir()):
                tar.add(path, arcname=path.name)
        smoke(wheel, archive, work)
        for artifact in (wheel, archive):
            shutil.copy2(artifact, output / artifact.name)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--platform", required=True, choices=PLATFORMS)
    parser.add_argument("--sha", required=True)
    args = parser.parse_args()
    build(args.out.resolve(), args.platform, args.sha)


if __name__ == "__main__":
    main()
