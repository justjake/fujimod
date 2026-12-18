#!/usr/bin/env python3
"""Build the X100 (fw 2.11) SD-boot card from FujiMod's x100-211 startup card.

Input: the directory written by
    fujimod-sd-card sd-boot-v1-startup x100-211 FPUPDATE.DAT BASE_DIR
from your own X100 2.11 FPUPDATE.DAT. Output: ffsys.bin, ffboot.bin and
ffuser.bin for the card root. The update DAT is not copied; leave it off the
card. Standard library only. Nothing here talks to a camera.

Changes to the base card:
  ffboot.bin  replaced by ffboot.bin from this directory (source: ffboot.S)
  ffuser.bin  0x2c800    prestart: build the flash mirror, enter 0x20000
              0x7aef10   flash_read: serve pages from the mirror
              (source of both: flashmirror.S)
  --marker    0x1ed4890  "SHOOTING MENU" -> "FUJIMOD  MENU" (English UI), a
              visible sign that the camera runs the card's firmware
"""

import argparse
import hashlib
import shutil
import struct
from pathlib import Path

HERE = Path(__file__).resolve().parent

BASE_SHA256 = {
    "ffsys.bin": "0a38109bc0e7439049c8c565daf472f413d569d00b108ddc1a0edc9bbbe4f0d9",
    "ffboot.bin": "7ec628a52c9ac09dd6cfbf5c4db7eb6ba8a27a7ed93c27f09d5944457f24c632",
    "ffuser.bin": "f8c6bede8ba27e50e24393545579934bc1e6b466eb798c2c4f1186c037083751",
}
FFBOOT_SHA256 = "9ddef5424a9fd8619ebba079e9cced6b7ccc91ed8372a2b04d54430eec2406ae"
OUT_SHA256 = {
    False: "e58133d6c32bb22a56386181ea6ffd7c50a0893ff5fad83b2c06d301eb72c57d",
    True: "119272e1544282e34c239633cf4e438ed84845bf3780d0bbf06a9649a4ebbbf2",
}

USER_SIZE = 0x2F1DB68
FLASH_OFFSET, FLASH_SIZE = 0xED5900, 0x2048268  # appended flash image

PRESTART_AT = 0x2C800
PRESTART = bytes.fromhex(
    "000905e3ed0044e34b14a0e3682208e3042240e3043090e4043081e4042052e2"
    "fbffff1a0030e0e300200ce3042d44e3043081e4020051e1fcffff3a4b64a0e3"
    "017946e20000a0e3003786e00040a0e3015aa0e304c093e40c4084e0015055e2"
    "fbffff1a004187e7010080e213c800e30c0050e1f3ffff3a0208a0e310ff2fe1"
)
FLASH_READ_AT, FLASH_READ_END = 0x7AEF10, 0x7AEFD8
FLASH_READ = bytes.fromhex(
    "f0412de9013080e013c800e30c0053e10140a0831900008a4b64a0e3017946e2"
    "000051e31300000a003786e00040a0e3015aa0e304c093e40c4084e0015055e2"
    "fbffff1a00c197e70c0054e10240a0130a00001a013943e20159a0e301c0d3e4"
    "01c0c2e4015055e2fbffff1a010080e2011041e2e9ffffea0000a0e3f081bde8"
    "c0010cf1006800e3f06f4fe3b80296e5100f01ee6ff07ff50150a0e3e45386e5"
    "446086e216ff2fe1"
)
MARKER_AT = 0x1ED4890
MARKER_OLD = "SHOOTING MENU".encode("utf-16-le")
MARKER_NEW = "FUJIMOD  MENU".encode("utf-16-le")


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def build(base: Path, out: Path, marker: bool) -> None:
    for name, digest in BASE_SHA256.items():
        if sha256((base / name).read_bytes()) != digest:
            raise SystemExit(
                f"{base / name}: not FujiMod's x100-211 sd-boot-v1-startup output"
            )
    loader = (HERE / "ffboot.bin").read_bytes()
    if sha256(loader) != FFBOOT_SHA256:
        raise SystemExit("ffboot.bin does not match ffboot.S's tested build")

    user = bytearray((base / "ffuser.bin").read_bytes())
    assert len(user) == USER_SIZE and FLASH_OFFSET + FLASH_SIZE <= USER_SIZE
    # prestart goes into padding; flash_read replaces FujiMod's branch at
    # 0x7aef10 and the stock body behind it.
    assert user[PRESTART_AT : PRESTART_AT + 0x200] == b"\xff" * 0x200
    assert struct.unpack_from("<I", user, FLASH_READ_AT)[0] >> 24 == 0xEA
    assert len(FLASH_READ) <= FLASH_READ_END - FLASH_READ_AT
    user[PRESTART_AT : PRESTART_AT + len(PRESTART)] = PRESTART
    user[FLASH_READ_AT : FLASH_READ_AT + len(FLASH_READ)] = FLASH_READ
    if marker:
        assert user[MARKER_AT : MARKER_AT + len(MARKER_OLD)] == MARKER_OLD
        user[MARKER_AT : MARKER_AT + len(MARKER_NEW)] = MARKER_NEW
    if sha256(user) != OUT_SHA256[marker]:
        raise SystemExit("output ffuser.bin differs from the expected build")

    out.mkdir(parents=True, exist_ok=False)
    shutil.copyfile(base / "ffsys.bin", out / "ffsys.bin")
    (out / "ffboot.bin").write_bytes(loader)
    (out / "ffuser.bin").write_bytes(user)
    for name in ("ffsys.bin", "ffboot.bin", "ffuser.bin"):
        print(name, sha256((out / name).read_bytes()))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument(
        "base", type=Path, help="fujimod-sd-card sd-boot-v1-startup x100-211 output"
    )
    parser.add_argument("out", type=Path, help="new directory for the card files")
    parser.add_argument(
        "--marker", action="store_true", help='show "FUJIMOD  MENU" in the menu title'
    )
    args = parser.parse_args()
    build(args.base, args.out, args.marker)


if __name__ == "__main__":
    main()
