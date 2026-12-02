"""Read and write the native emulator's per-host PGO bundles."""

import hashlib
import shutil
import subprocess
import sys
import tarfile
import tempfile
from dataclasses import dataclass
from io import BytesIO
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PROFILE_DIR = ROOT / "crates/emulator/profiles"
PROFILE_HOSTS = frozenset({
    "aarch64-apple-darwin",
    "aarch64-unknown-linux-gnu",
    "x86_64-unknown-linux-gnu",
})
RUST_PROFILE = "rust.profdata"
LLVM_VERSION = "llvm-version"
UNICORN_DIR = "unicorn"
GCC_VERSION = "gcc-version"
LFS_POINTER_HEADER = b"version https://git-lfs.github.com/spec/v1"
ZSTD_MAGIC = b"\x28\xb5\x2f\xfd"


@dataclass(frozen=True)
class Toolchain:
    host: str
    llvm: str

    @classmethod
    def detect(cls) -> Toolchain:
        version = subprocess.check_output(["rustc", "-vV"], text=True, cwd=ROOT)
        fields = dict(
            line.split(": ", 1) for line in version.splitlines() if ": " in line
        )
        return cls(fields["host"], fields["LLVM version"])

    def profdata(self) -> Path:
        libdir = subprocess.check_output(
            ["rustc", "--print", "target-libdir", "--target", self.host],
            text=True,
            cwd=ROOT,
        ).strip()
        tool = Path(libdir).parent / "bin" / "llvm-profdata"
        if not tool.is_file():
            raise ValueError("Install the Rust llvm-tools component with mise install")
        return tool

    def bundle(self, directory: Path) -> Path:
        return directory / f"{self.host}.tar.zst"


@dataclass(frozen=True)
class Profile:
    directory: Path

    @property
    def rust_flag(self) -> str:
        return f"-Cprofile-use={self.directory / RUST_PROFILE}"

    @property
    def unicorn(self) -> Path | None:
        directory = self.directory / UNICORN_DIR
        return directory if directory.is_dir() else None


def write_bundle(
    toolchain: Toolchain, output: Path, rust: Path, unicorn: Path | None
) -> Path:
    from compression import zstd

    output.mkdir(parents=True, exist_ok=True)
    destination = toolchain.bundle(output)
    with tempfile.TemporaryDirectory(dir=output) as scratch:
        work = Path(scratch)
        metadata = work / LLVM_VERSION
        metadata.write_text(toolchain.llvm + "\n")
        files = {LLVM_VERSION: metadata, RUST_PROFILE: rust}
        if unicorn is not None:
            counters = [unicorn / GCC_VERSION, *sorted(unicorn.glob("*.gcda"))]
            files.update({f"{UNICORN_DIR}/{path.name}": path for path in counters})
        archive = work / destination.name
        with (
            zstd.open(archive, "wb", level=19) as compressed,
            tarfile.open(fileobj=compressed, mode="w|") as bundle,
        ):
            for name, path in files.items():
                member = bundle.gettarinfo(str(path), arcname=name)
                member.mtime = member.uid = member.gid = 0
                member.uname = member.gname = ""
                member.mode = 0o644
                with path.open("rb") as data:
                    bundle.addfile(member, data)
        archive.replace(destination)
    return destination


def _unpack(bundle: tarfile.TarFile, directory: Path) -> None:
    for member in bundle:
        path = Path(member.name)
        if member.name not in {RUST_PROFILE, LLVM_VERSION} and not (
            path.parent == Path(UNICORN_DIR)
            and (path.name == GCC_VERSION or path.suffix == ".gcda")
        ):
            raise ValueError(f"unexpected profile entry {member.name!r}")
        if not member.isfile():
            raise ValueError(f"profile entry {member.name!r} is not a file")
        file = bundle.extractfile(member)
        if file is None:
            raise ValueError(f"profile entry {member.name!r} has no data")
        destination = directory / path
        destination.parent.mkdir(exist_ok=True)
        with file, destination.open("xb") as output:
            shutil.copyfileobj(file, output)


def _read_bundle(bundle: Path) -> bytes:
    data = bundle.read_bytes()
    if not data.startswith((LFS_POINTER_HEADER + b"\n", LFS_POINTER_HEADER + b"\r\n")):
        return data

    path = bundle.relative_to(ROOT).as_posix()
    try:
        subprocess.run(
            ["git", "lfs", "pull", f"--include={path}", "--exclude="],
            cwd=ROOT,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            check=True,
        )
        data = bundle.read_bytes()
        if data.startswith(ZSTD_MAGIC):
            return data
    except OSError, subprocess.CalledProcessError:
        pass
    print(
        f"warning: could not fetch the Git LFS profile {path}. Building unprofiled.",
        file=sys.stderr,
    )
    return b""


def load_profile(toolchain: Toolchain, target: Path) -> Profile | None:
    if toolchain.host not in PROFILE_HOSTS:
        return None
    try:
        data = _read_bundle(toolchain.bundle(PROFILE_DIR))
        if not data.startswith(ZSTD_MAGIC):
            return None
        cache = target / "emulator-profiles"
        # The path is part of Cargo's fingerprint, so refreshing the profile
        # invalidates code compiled with the previous counters.
        destination = cache / hashlib.sha256(data).hexdigest()
        if not destination.is_dir():
            cache.mkdir(parents=True, exist_ok=True)
            with tempfile.TemporaryDirectory(dir=cache) as scratch:
                extracted = Path(scratch) / "unpacked"
                extracted.mkdir()
                with tarfile.open(fileobj=BytesIO(data), mode="r|zst") as bundle:
                    _unpack(bundle, extracted)
                if not (extracted / RUST_PROFILE).is_file():
                    return None
                try:
                    extracted.rename(destination)
                except OSError:
                    if not destination.is_dir():
                        raise
        version = (destination / LLVM_VERSION).read_text().strip()
        return Profile(destination) if version == toolchain.llvm else None
    except OSError, ValueError, tarfile.TarError:
        return None
