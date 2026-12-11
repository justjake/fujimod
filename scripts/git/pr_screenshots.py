"""Publish screenshots for a pull request and print their Markdown.

    mise run pr-screenshots -- --pr 123 before.png after.png

The images are committed under ``<pr>/`` on the repository's
``pr-screenshots`` branch, which holds only screenshots and is never merged,
and pushed to ``origin``. No checkout or index is touched. The printed
Markdown links each image by its commit, so a later upload never changes an
earlier description; paste it into the pull request's description.
"""

import argparse
import os
import re
import subprocess
import sys
from pathlib import Path

BRANCH = "pr-screenshots"
REF = f"refs/heads/{BRANCH}"
ATTEMPTS = 5
NAME = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]*\.(png|jpe?g|webp|gif)$")


def git(
    *args: str, cwd: Path, env: dict[str, str] | None = None, input: str | None = None
) -> str:
    return subprocess.run(
        ["git", *args],
        cwd=cwd,
        env=env,
        input=input,
        check=True,
        text=True,
        capture_output=True,
    ).stdout.strip()


def github_repo(url: str) -> str:
    """``owner/name`` of a GitHub remote URL."""
    m = re.search(r"github\.com[:/]([^/]+/[^/]+?)(?:\.git)?/?$", url)
    if not m:
        raise SystemExit(f"origin is not a GitHub repository: {url}")
    return str(m.group(1))


def publish(root: Path, pr: int, files: list[Path]) -> tuple[str, list[str]]:
    """Commit `files` under `pr`/ on the screenshots branch and push it.
    Returns the commit and the images' paths on the branch."""
    for f in files:
        if not NAME.match(f.name):
            raise SystemExit(f"not an image name this tool accepts: {f.name}")
    paths = [f"{pr}/{f.name}" for f in files]
    blobs = [git("hash-object", "-w", str(f.resolve()), cwd=root) for f in files]
    for _ in range(ATTEMPTS):
        fetched = subprocess.run(
            ["git", "fetch", "-q", "origin", f"+{REF}:refs/remotes/origin/{BRANCH}"],
            cwd=root,
            capture_output=True,
            text=True,
        )
        parent = (
            git("rev-parse", f"refs/remotes/origin/{BRANCH}", cwd=root)
            if fetched.returncode == 0
            else None
        )
        index = Path(git("rev-parse", "--git-path", "pr-screenshots.index", cwd=root))
        if not index.is_absolute():
            index = root / index
        env = {**os.environ, "GIT_INDEX_FILE": str(index)}
        try:
            if parent:
                git("read-tree", parent, cwd=root, env=env)
            else:
                git("read-tree", "--empty", cwd=root, env=env)
            listing = "".join(
                f"100644 {b}\t{p}\n" for b, p in zip(blobs, paths, strict=True)
            )
            git("update-index", "--index-info", cwd=root, env=env, input=listing)
            tree = git("write-tree", cwd=root, env=env)
        finally:
            index.unlink(missing_ok=True)
        message = f"Screenshots for pull request {pr}"
        commit = git(
            "commit-tree",
            tree,
            *(["-p", parent] if parent else []),
            "-m",
            message,
            cwd=root,
        )
        pushed = subprocess.run(
            ["git", "push", "-q", "origin", f"{commit}:{REF}"],
            cwd=root,
            capture_output=True,
            text=True,
        )
        if pushed.returncode == 0:
            return commit, paths
    raise SystemExit(f"could not push {BRANCH}: {pushed.stderr.strip()}")


def markdown(repo: str, commit: str, paths: list[str]) -> str:
    return "\n\n".join(
        f"![{Path(p).stem}](https://github.com/{repo}/blob/{commit}/{p}?raw=true)"
        for p in paths
    )


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--pr", type=int, required=True, help="pull request number")
    parser.add_argument("files", nargs="+", type=Path, help="image files")
    args = parser.parse_args()
    root = Path(git("rev-parse", "--show-toplevel", cwd=Path.cwd()))
    repo = github_repo(git("remote", "get-url", "origin", cwd=root))
    commit, paths = publish(root, args.pr, args.files)
    print(markdown(repo, commit, paths))


if __name__ == "__main__":
    sys.exit(main())
