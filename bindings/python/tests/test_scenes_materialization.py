"""Missing and stale derived files are repaired by the TypeScript asset builder."""

import os
import shutil
import subprocess
from pathlib import Path

import pytest
from fujimod import scenes


def test_default_scene_repairs_missing_and_stale_output(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    root = Path(scenes.__file__).resolve().parents[4]
    script = tmp_path / "scripts/assets/default-scene.ts"
    script.parent.mkdir(parents=True)
    shutil.copyfile(root / "scripts/assets/default-scene.ts", script)
    original = tmp_path / "apps/web/src/engine/assets/default-scene.raf.zst"
    original.parent.mkdir(parents=True)
    original.symlink_to(root / "apps/web/src/engine/assets/default-scene.raf.zst")
    monkeypatch.setattr(
        scenes, "__file__", str(tmp_path / "bindings/python/python/fujimod/scenes.py")
    )
    asset = scenes.default_scene_raf()
    assert asset == tmp_path / "build/assets/default-scene.raf"
    expected = asset.read_bytes()
    asset.write_bytes(b"stale")
    assert scenes.default_scene_raf().read_bytes() == expected
    # A changed file state also sends same-size rewrites through the builder.
    modified = asset.stat().st_mtime_ns
    with asset.open("r+b") as output:
        output.write(b"stale")
    os.utime(asset, ns=(modified + 1, modified + 1))
    assert scenes.default_scene_raf().read_bytes() == expected


def scene_path(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    monkeypatch.setattr(
        scenes, "__file__", str(tmp_path / "bindings/python/python/fujimod/scenes.py")
    )
    monkeypatch.setattr(scenes, "_materialized", {})
    builder = tmp_path / "scripts/assets/default-scene.ts"
    builder.parent.mkdir(parents=True)
    builder.touch()
    asset = tmp_path / "build/assets/default-scene.raf"
    asset.parent.mkdir(parents=True)
    return asset


def test_existing_scene_is_reused_without_reading_its_bytes(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    asset = scene_path(tmp_path, monkeypatch)
    # Sparse output exercises the real byte-count check without decoding a RAF.
    with asset.open("wb") as output:
        output.truncate(scenes._DEFAULT_RAF_SIZE)

    def unexpected(*args: object, **kwargs: object) -> None:
        pytest.fail("Loading an unchanged scene must not read or regenerate it")

    monkeypatch.setattr(Path, "read_bytes", unexpected)
    monkeypatch.setattr(scenes.subprocess, "run", unexpected)
    assert scenes.default_scene_raf() == asset
    assert scenes.default_scene_raf() == asset


@pytest.mark.parametrize("output", [None, b"short"])
def test_materialization_requires_an_existing_output_of_the_expected_size(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, output: bytes | None
) -> None:
    asset = scene_path(tmp_path, monkeypatch)

    def materialize(
        *args: object, **kwargs: object
    ) -> subprocess.CompletedProcess[str]:
        if output is not None:
            asset.write_bytes(output)
        return subprocess.CompletedProcess([str(arg) for arg in args], 0)

    monkeypatch.setattr(scenes.subprocess, "run", materialize)
    with pytest.raises(ValueError, match="missing or.*byte count"):
        scenes.default_scene_raf()


def test_replacing_the_scene_inode_requires_materialization(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    asset = scene_path(tmp_path, monkeypatch)
    monkeypatch.setattr(scenes, "_DEFAULT_RAF_SIZE", 4)
    asset.write_bytes(b"good")
    assert scenes.default_scene_raf() == asset
    modified = asset.stat().st_mtime_ns
    replacement = asset.with_suffix(".new")
    replacement.write_bytes(b"bad!")
    os.utime(replacement, ns=(modified, modified))
    replacement.replace(asset)
    calls = []

    def materialize(
        *args: object, **kwargs: object
    ) -> subprocess.CompletedProcess[str]:
        calls.append(args)
        asset.write_bytes(b"good")
        return subprocess.CompletedProcess([str(arg) for arg in args], 0)

    monkeypatch.setattr(scenes.subprocess, "run", materialize)
    assert scenes.default_scene_raf().read_bytes() == b"good"
    assert len(calls) == 1
    assert scenes.default_scene_raf() == asset
    assert len(calls) == 1


def test_installed_scene_is_used_without_node_or_reading_its_bytes(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    package = tmp_path / "site-packages/fujimod"
    monkeypatch.setattr(scenes, "__file__", str(package / "scenes.py"))
    asset = package / "assets/default-scene.raf"
    asset.parent.mkdir(parents=True)
    with asset.open("wb") as output:
        output.truncate(scenes._DEFAULT_RAF_SIZE)

    def unexpected(*args: object, **kwargs: object) -> None:
        pytest.fail("Installed scene data must be reused without reading or rebuilding")

    monkeypatch.setattr(Path, "read_bytes", unexpected)
    monkeypatch.setattr(scenes.subprocess, "run", unexpected)
    assert scenes.default_scene_raf() == asset
    assert scenes.default_scene_raf() == asset


@pytest.mark.parametrize("data", [None, b"short"])
def test_missing_or_corrupt_installed_scene_does_not_try_node(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, data: bytes | None
) -> None:
    package = tmp_path / "site-packages/fujimod"
    monkeypatch.setattr(scenes, "__file__", str(package / "scenes.py"))
    if data is not None:
        asset = package / "assets/default-scene.raf"
        asset.parent.mkdir(parents=True)
        asset.write_bytes(data)

    def unexpected(*args: object, **kwargs: object) -> None:
        pytest.fail("An installed package must not invoke a source asset builder")

    monkeypatch.setattr(scenes.subprocess, "run", unexpected)
    with pytest.raises(ValueError, match="missing from|unexpected byte count"):
        scenes.default_scene_raf()
