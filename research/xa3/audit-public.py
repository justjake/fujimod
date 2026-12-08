#!/usr/bin/env python3
"""Check the allowlisted publication tree; never scan or upload private inputs."""

import argparse
import hashlib
import json
import re
import ast
from pathlib import Path

HERE = Path(__file__).resolve().parent
ALLOWED = {".py", ".md", ".json", ".patch", ".S", ".c", ".txt", ".toml", ".html", ".ts"}
PATTERNS = {
    "absolute personal directory": r"""(?:^|[\s"'=])/(?:home|Users)/[^\s"']+""",
    "Windows personal directory": r"[A-Za-z]:\\(?:Users|Documents and Settings)\\",
    "private lab path": "/vol" + "1/|/tmp/xa3-" + "verify|/app" + "share/|Fuji" + "Bloom",
    "private key": r"-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----",
    "GitHub token": r"\b(?:gh[pousr]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{40,})",
    "Slack token": r"\bxox[baprs]-[A-Za-z0-9-]{20,}",
}


def source_files() -> list[Path]:
    return sorted(
        p for p in HERE.rglob("*") if p.is_file() and "__pycache__" not in p.parts
    )


def inspect() -> dict[str, dict[str, int | str]]:
    files: dict[str, dict[str, int | str]] = {}
    failures: list[tuple[str, str]] = []
    for path in source_files():
        name = path.relative_to(HERE).as_posix()
        raw = path.read_bytes()
        if (
            (path.suffix not in ALLOWED and path.name != "LICENSE")
            or b"\0" in raw
            or len(raw) > 1048576
        ):
            failures.append(
                (name, "unexpected file type, binary data or oversized file")
            )
            continue
        try:
            text = raw.decode("utf-8")
        except UnicodeDecodeError:
            failures.append((name, "not UTF-8 source text"))
            continue
        if path.suffix == ".py":
            try:
                ast.parse(text, filename=name)
            except SyntaxError as exc:
                failures.append((name, f"Python syntax error: {exc}"))
        if path.suffix == ".html":
            for script in re.finditer(
                r"<script\b([^>]*)>([\s\S]*?)</script\s*>", text, re.I
            ):
                attributes, body = script.group(1), script.group(2).strip()
                attribute = re.search(
                    r'\btype\s*=\s*(?:"([^"]*)"|\'([^\']*)\'|([^\s"\'=<>`]+))',
                    attributes,
                    re.I,
                )
                script_type = (attribute.group(1) or attribute.group(2) or attribute.group(3)) if attribute else ""
                if body and script_type.lower() not in {
                    "importmap",
                    "application/json",
                    "application/ld+json",
                }:
                    failures.append((name, "inline executable script is forbidden"))
        for description, pattern in PATTERNS.items():
            if re.search(pattern, text, re.M):
                failures.append((name, description))
        if path.suffix == ".json":
            value = json.loads(text)

            def visit(v: object, key: str = "", filename: str = name) -> None:
                if isinstance(v, dict):
                    for k, x in v.items():
                        visit(x, k)
                elif isinstance(v, list):
                    if (
                        key in {"bytes", "data", "payload"}
                        and len(v) > 128
                        and all(isinstance(x, int) and 0 <= x <= 255 for x in v)
                    ):
                        failures.append((filename, "large binary array in JSON"))
                    for x in v:
                        visit(x, key)
                elif (
                    isinstance(v, str)
                    and key.lower() in {"datahex", "payloadhex", "base64"}
                    and len(v) > 256
                ):
                    failures.append((filename, "large binary string in JSON"))

            visit(value)
        files[name] = {"sha256": hashlib.sha256(raw).hexdigest(), "bytes": len(raw)}
    if failures:
        raise ValueError("\n".join(f"{name}: {reason}" for name, reason in failures))
    return files


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--manifest",
        type=Path,
        help="Optional external manifest; must be outside this tree",
    )
    args = parser.parse_args()
    files = inspect()
    if args.manifest:
        if args.manifest.resolve().is_relative_to(HERE):
            parser.error("write the audit manifest outside its own source tree")
        with args.manifest.open("x") as handle:
            json.dump({"status": "pass", "files": files}, handle, indent=2)
            handle.write("\n")
    print(
        f"PASS publication audit: {len(files)} UTF-8 source files; no personal paths, recognized credentials, binary inputs or syntax errors"
    )


if __name__ == "__main__":
    main()
