"""Exercise the publish and retry protocol with a filesystem-backed gh stand-in."""

import os
import shutil
import subprocess
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
COMMIT = "a" * 40


def test_publish_resume_and_validate(tmp_path: Path) -> None:
    gh = tmp_path / "gh"
    gh.write_text("""#!/usr/bin/env bash
set -euo pipefail
op=$2
shift 3
case "$op" in
  view)
    [[ -e "$REMOTE/draft" ]] || exit 1
    for file in "$REMOTE"/assets/*; do
      [[ -f "$file" ]] || continue
      jq -n --arg name "${file##*/}" --arg sha "$(sha256sum "$file" | cut -d' ' -f1)" \
        '{name:$name,digest:("sha256:"+$sha)}'
    done | jq -s --arg commit "$GITHUB_SHA" --argjson draft "$(cat "$REMOTE/draft")" \
      '{targetCommitish:$commit,isDraft:$draft,assets:.}'
    ;;
  create) mkdir -p "$REMOTE/assets"; echo true > "$REMOTE/draft" ;;
  upload)
    shift 3
    cp "$@" "$REMOTE/assets"
    [[ "${FAIL_UPLOAD:-}" != 1 ]]
    ;;
  edit) echo false > "$REMOTE/draft" ;;
  download) cp "$REMOTE/assets/fujimod-packages.json" "${!#}/" ;;
  *) exit 1 ;;
esac
""")
    gh.chmod(0o755)
    remote = tmp_path / "release"
    downloads = tmp_path / "downloads"
    for platform in ("linux-arm64", "linux-x64", "macos-arm64", "any"):
        folder = downloads / f"packages-{platform}"
        folder.mkdir(parents=True)
        if platform == "any":
            (folder / "fujimod-js.tgz").write_bytes(b"js")
        else:
            (folder / f"fujimod-cli-{platform}.tar.gz").write_bytes(b"CLI")
            (folder / f"fujimod-0.1-{platform}.whl").write_bytes(b"wheel")
    env = {
        **os.environ,
        "PATH": f"{tmp_path}:{os.environ['PATH']}",
        "GITHUB_SHA": COMMIT,
        "GITHUB_REPOSITORY": "example/fujimod",
        "REMOTE": str(remote),
    }
    command = ["bash", "scripts/distribution/publish.sh", str(downloads)]
    if not shutil.which("jq") or not shutil.which("sha256sum"):
        pytest.skip("release jobs use jq and sha256sum on Ubuntu")
    interrupted = subprocess.run(command, cwd=ROOT, env={**env, "FAIL_UPLOAD": "1"})
    assert interrupted.returncode != 0
    assert (remote / "draft").read_text().strip() == "true"
    subprocess.run(command, cwd=ROOT, env=env, check=True)
    assert (remote / "draft").read_text().strip() == "false"
    (downloads / "packages-any/fujimod-js.tgz").write_bytes(b"second build")
    subprocess.run(command, cwd=ROOT, env=env, check=True)
    assert (remote / "assets/fujimod-js.tgz").read_bytes() == b"js"
    (remote / "assets/fujimod-js.tgz").write_bytes(b"incorrect digest")
    assert subprocess.run(command, cwd=ROOT, env=env).returncode != 0
