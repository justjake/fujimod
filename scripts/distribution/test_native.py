import os
import stat
import sys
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


@pytest.mark.parametrize("has_camera_tool", [True, False])
def test_mcp_smoke_completes_protocol_and_requires_camera_tools(
    tmp_path: Path, has_camera_tool: bool
) -> None:
    server = tmp_path / "mcp"
    server.write_text(
        f"#!{sys.executable}\n"
        "import json, sys\n"
        "request = json.loads(sys.stdin.readline())\n"
        "assert request['method'] == 'initialize'\n"
        "assert request['params']['clientInfo']['name'] == 'fujimod-distribution-smoke'\n"
        "print(json.dumps({'jsonrpc':'2.0','id':request['id'],'result':{'capabilities':{'tools':{}}}}),flush=True)\n"
        "notification = json.loads(sys.stdin.readline())\n"
        "assert notification['method'] == 'notifications/initialized'\n"
        "request = json.loads(sys.stdin.readline())\n"
        "assert request['method'] == 'tools/list'\n"
        f"tools = [{{'name':'camera_open'}}] if {has_camera_tool} else []\n"
        "print(json.dumps({'jsonrpc':'2.0','id':request['id'],'result':{'tools':tools}}),flush=True)\n"
        "assert sys.stdin.read() == ''\n"
    )
    server.chmod(0o755)
    if has_camera_tool:
        native.smoke_mcp(server, tmp_path, os.environ.copy())
    else:
        with pytest.raises(ValueError, match="camera tools missing"):
            native.smoke_mcp(server, tmp_path, os.environ.copy())


def test_python_wheel_revision_is_consistent_and_keeps_payload(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    wheel = tmp_path / "fujimod.whl"
    with zipfile.ZipFile(wheel, "w") as archive:
        archive.writestr("fujimod/_native.abi3.so", b"native payload")
        archive.writestr(
            "fujimod-0.1.0.dist-info/METADATA",
            "Metadata-Version: 2.4\nName: fujimod\nVersion: 0.1.0\n\nDescription\n",
        )
    version = "0.1.0.dev0+g" + "a" * 40

    def pack(directory: Path, output: Path) -> Path:
        metadata = directory / f"fujimod-{version}.dist-info"
        assert f"\nVersion: {version}\n" in (metadata / "METADATA").read_text()
        assert (metadata / "METADATA").read_text().endswith("\n\nDescription\n")
        assert (metadata / "licenses/native/LICENSE").is_file()
        assert not (directory / "fujimod-0.1.0.dist-info").exists()
        assert (directory / "fujimod/_native.abi3.so").read_bytes() == b"native payload"
        assert (directory / "fujimod/assets/default-scene.raf").read_bytes() == b"scene"
        return output / f"fujimod-{version}-cp310-abi3-linux_aarch64.whl"

    def stage_scene(directory: Path) -> None:
        asset = directory / "fujimod/assets/default-scene.raf"
        asset.parent.mkdir(parents=True)
        asset.write_bytes(b"scene")

    monkeypatch.setattr(native, "pack", pack)
    monkeypatch.setattr(native, "stage_default_scene", stage_scene)
    result = native.prepare_python_wheel(wheel, tmp_path, version)
    assert version in result.name
