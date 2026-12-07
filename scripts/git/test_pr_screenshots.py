import subprocess
from pathlib import Path

from pr_screenshots import BRANCH, github_repo, markdown, publish


def run(*args: str, cwd: Path) -> str:
    return subprocess.run(
        args, cwd=cwd, check=True, text=True, capture_output=True
    ).stdout


def checkout(tmp_path: Path) -> Path:
    remote = tmp_path / "remote.git"
    run("git", "init", "-q", "--bare", str(remote), cwd=tmp_path)
    work = tmp_path / "work"
    run("git", "init", "-q", "-b", "main", str(work), cwd=tmp_path)
    run("git", "remote", "add", "origin", str(remote), cwd=work)
    for key, value in (("user.name", "Test"), ("user.email", "test@example.com")):
        run("git", "config", key, value, cwd=work)
    (work / "README").write_text("x\n")
    run("git", "add", "README", cwd=work)
    run("git", "commit", "-q", "-m", "start", cwd=work)
    return work


def test_screenshots_land_on_their_branch_and_keep_earlier_ones(tmp_path: Path) -> None:
    work = checkout(tmp_path)
    a = tmp_path / "phone.png"
    a.write_bytes(b"\x89PNG one")
    b = tmp_path / "desktop.png"
    b.write_bytes(b"\x89PNG two")

    first, paths = publish(work, 7, [a])
    assert paths == ["7/phone.png"]
    second, _ = publish(work, 8, [b])

    remote = tmp_path / "remote.git"
    assert run("git", "rev-parse", BRANCH, cwd=remote).strip() == second
    files = run("git", "ls-tree", "-r", "--name-only", second, cwd=remote).split()
    assert files == ["7/phone.png", "8/desktop.png"]
    shown = subprocess.run(
        ["git", "show", f"{first}:7/phone.png"],
        cwd=remote,
        check=True,
        capture_output=True,
    )
    assert shown.stdout == b"\x89PNG one"
    # The checkout's own branch, index and files are untouched.
    assert run("git", "status", "--porcelain", cwd=work) == ""
    assert run("git", "branch", "--show-current", cwd=work).strip() == "main"


def test_markdown_links_images_by_commit() -> None:
    assert github_repo("git@github.com:someone/thing.git") == "someone/thing"
    assert github_repo("https://github.com/someone/thing") == "someone/thing"
    assert markdown("someone/thing", "abc", ["7/phone.png"]) == (
        "![phone](https://github.com/someone/thing/blob/abc/7/phone.png?raw=true)"
    )
