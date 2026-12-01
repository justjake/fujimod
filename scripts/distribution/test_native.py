import os
import stat
import zipfile
from pathlib import Path

import native
import pytest


def test_unpack_preserves_executable_permissions(tmp_path: Path) -> None:
    wheel = tmp_path / "commands.whl"
    with zipfile.ZipFile(wheel, "w") as archive:
        info = zipfile.ZipInfo("bin/fujimod-mcp")
        info.external_attr = (stat.S_IFREG | 0o755) << 16
        archive.writestr(info, b"#!/bin/sh\nexit 0\n")
        archive.writestr("build.json", b"{}\n")
    output = tmp_path / "output"
    native.unpack(wheel, output)
    assert os.access(output / "bin/fujimod-mcp", os.X_OK)
    assert (output / "build.json").read_text() == "{}\n"


def test_notices_keep_nested_upstream_attribution(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    root = tmp_path / "source"
    expected = {
        "LICENSE": "FujiMod license",
        "bindings/python/NOTICE": "Python notices",
        "crates/emulator-cpu-unicorn/vendor/unicorn/COPYING.LGPL2": "Unicorn license",
        "crates/emulator-cpu-dynarmic/vendor/dynarmic/LICENSE.txt": "Dynarmic license",
        "crates/emulator-cpu-dynarmic/vendor/dynarmic/externals/fmt/LICENSE": "fmt license",
    }
    for name, content in expected.items():
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content)
    monkeypatch.setattr(native, "ROOT", root)
    destination = tmp_path / "licenses"
    native.notices(destination)
    assert {
        path.relative_to(destination).as_posix(): path.read_text()
        for path in destination.rglob("*")
        if path.is_file()
    } == expected


def test_build_refuses_a_different_host_before_running_tools(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(native.platform, "system", lambda: "Linux")
    monkeypatch.setattr(native.platform, "machine", lambda: "aarch64")
    with pytest.raises(ValueError, match="requires host Linux x86_64"):
        native.build(tmp_path / "dist", "linux-x64", "a" * 40)
    assert not (tmp_path / "dist").exists()


@pytest.mark.parametrize("sha", ["main", "abc123", "A" * 40, "a" * 41])
def test_build_refuses_an_ambiguous_revision(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, sha: str
) -> None:
    monkeypatch.setattr(native.platform, "system", lambda: "Linux")
    monkeypatch.setattr(native.platform, "machine", lambda: "aarch64")
    with pytest.raises(ValueError, match="full lowercase Git commit SHA"):
        native.build(tmp_path / "dist", "linux-arm64", sha)
    assert not (tmp_path / "dist").exists()


def test_build_refuses_misattributed_checkout(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(native.platform, "system", lambda: "Linux")
    monkeypatch.setattr(native.platform, "machine", lambda: "aarch64")

    def revision(*args: object, **kwargs: object) -> str:
        return "b" * 40 + "\n"

    monkeypatch.setattr(native.subprocess, "check_output", revision)
    with pytest.raises(ValueError, match="does not match"):
        native.build(tmp_path / "dist", "linux-arm64", "a" * 40)
    assert not (tmp_path / "dist").exists()
