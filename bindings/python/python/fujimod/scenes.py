"""Shared scene assets for native runs and the browser build."""

import subprocess
from pathlib import Path

_DEFAULT_RAF_SIZE = 33_786_368
# Last accepted state per materialized file: (size, mtime, inode).
_materialized: dict[Path, tuple[int, int, int]] = {}


def _state(asset: Path) -> tuple[int, int, int] | None:
    if not asset.is_file():
        return None
    stat = asset.stat()
    return (stat.st_size, stat.st_mtime_ns, stat.st_ino)


def default_scene_raf() -> Path:
    """Return installed scene data, or materialize the source checkout's RAF."""
    packaged = Path(__file__).resolve().parent / "assets/default-scene.raf"
    if packaged.exists():
        if not packaged.is_file() or packaged.stat().st_size != _DEFAULT_RAF_SIZE:
            raise ValueError("Packaged default RAF has an unexpected byte count")
        return packaged
    root = next(
        (
            parent
            for parent in Path(__file__).resolve().parents
            if (parent / "scripts/assets/default-scene.ts").is_file()
        ),
        None,
    )
    if root is None:
        raise ValueError("Default RAF is missing from the installed FujiMod package")
    builder = root / "scripts/assets/default-scene.ts"
    asset = root / "build/assets/default-scene.raf"
    state = _state(asset)
    if (
        state is None
        or state[0] != _DEFAULT_RAF_SIZE
        or state != _materialized.get(asset, state)
    ):
        made = subprocess.run(
            ["node", str(builder)],
            cwd=root,
            capture_output=True,
            text=True,
        )
        if made.returncode:
            raise RuntimeError(
                "Default RAF preparation failed:\n" + made.stderr + made.stdout
            )
        state = _state(asset)
        if state is None or state[0] != _DEFAULT_RAF_SIZE:
            raise ValueError("Default RAF is missing or has an unexpected byte count")
    _materialized[asset] = state
    return asset
