#!/usr/bin/env python3
"""Check that the shipped bytes are the assembled sources (needs clang, ld.lld,
llvm-objcopy). Run: python3 test_x100_card.py"""

import subprocess
import tempfile
from pathlib import Path

import x100_card

HERE = Path(__file__).resolve().parent


def run(*args: str) -> None:
    subprocess.run(args, check=True)


def test_sources_match_shipped_bytes() -> None:
    with tempfile.TemporaryDirectory() as tmp:
        t = Path(tmp)
        run(
            "clang",
            "--target=armv7a-none-eabi",
            "-c",
            str(HERE / "ffboot.S"),
            "-o",
            str(t / "ffboot.o"),
        )
        run(
            "ld.lld",
            "-Ttext=0",
            "--oformat=binary",
            str(t / "ffboot.o"),
            "-o",
            str(t / "ffboot.bin"),
        )
        assert (t / "ffboot.bin").read_bytes() == (HERE / "ffboot.bin").read_bytes()
        run(
            "clang",
            "--target=armv7a-none-eabi",
            "-c",
            str(HERE / "flashmirror.S"),
            "-o",
            str(t / "fm.o"),
        )
        for section, expected in (
            (".prestart", x100_card.PRESTART),
            (".flash_read", x100_card.FLASH_READ),
        ):
            out = t / (section[1:] + ".bin")
            run(
                "llvm-objcopy",
                "-O",
                "binary",
                f"--only-section={section}",
                str(t / "fm.o"),
                str(out),
            )
            assert out.read_bytes() == expected, section


if __name__ == "__main__":
    test_sources_match_shipped_bytes()
    print("ok")
