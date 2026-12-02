"""Describe the complete set of per-commit release assets."""

import argparse
import hashlib
import json
import re
from pathlib import Path
from typing import TypedDict


class Asset(TypedDict):
    kind: str
    platform: str
    name: str
    sha256: str


def package_assets(directory: Path) -> list[Asset]:
    assets: list[Asset] = []
    for platform in ("linux-arm64", "linux-x64", "macos-arm64", "any"):
        files = sorted((directory / f"packages-{platform}").iterdir())
        expected = {"javascript"} if platform == "any" else {"cli", "python"}
        for path in files:
            name = path.name
            if name == "fujimod-js.tgz":
                kind = "javascript"
            elif name == f"fujimod-cli-{platform}.tar.gz":
                kind = "cli"
            elif re.fullmatch(r"fujimod-[a-zA-Z0-9_.+-]+\.whl", name):
                kind = "python"
            else:
                raise ValueError(f"Unexpected asset {path}")
            if kind not in expected or not path.is_file() or not path.stat().st_size:
                raise ValueError(f"Unexpected or empty {kind} asset {path}")
            expected.remove(kind)
            with path.open("rb") as stream:
                digest = hashlib.file_digest(stream, "sha256").hexdigest()
            assets.append(Asset(kind=kind, platform=platform, name=name, sha256=digest))
        if expected:
            raise ValueError(f"Missing {sorted(expected)} for {platform}")
    if len({asset["name"] for asset in assets}) != len(assets):
        raise ValueError("Release filenames must be unique across platforms")
    return assets


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("commit")
    args = parser.parse_args()
    if not re.fullmatch(r"[a-f0-9]{40}", args.commit):
        parser.error("expected a full Git commit SHA")
    manifest = {
        "schema": 1,
        "commit": args.commit,
        "assets": package_assets(args.directory),
    }
    print(json.dumps(manifest, indent=2))


if __name__ == "__main__":
    main()
