# /// script
# requires-python = ">=3.10"
# dependencies = ["unicorn"]
# ///
"""Verify the stock X-A3 IPL handoff with a simulated storage response."""

import argparse
import hashlib
from pathlib import Path
from struct import pack, unpack_from

from unicorn import UC_ARCH_ARM, UC_HOOK_CODE, UC_MODE_ARM, Uc
from unicorn.arm_const import (
    UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2,
)

from build_xa3_ipl_elf import FIRMWARE_SHA256
from inspect_xa3_firmware import inspect


IPL_RUNTIME = 0x23000000
IPL_ENTRY = 0x23000190
STORAGE_READ = 0x418
READ_ERROR_LOOP = 0x60
PAGE_BYTES = 2048


def verify(ipl, read_succeeds):
    emulator = Uc(UC_ARCH_ARM, UC_MODE_ARM)
    emulator.mem_map(0, 0x2000)
    emulator.mem_map(IPL_RUNTIME, 0x10000)
    emulator.mem_map(0x30000000, 0x100000)
    emulator.mem_write(0, ipl[:0x1000])
    # The status bit lets the original IPL leave its hardware wait loop.
    emulator.mem_write(0x30000920, pack("<I", 1 << 28))
    requests = []

    def read_storage(uc, _address, _size, _data):
        page = uc.reg_read(UC_ARM_REG_R0)
        count = uc.reg_read(UC_ARM_REG_R1)
        destination = uc.reg_read(UC_ARM_REG_R2)
        requests.append((page, count, destination))
        if (page, count, destination) != (8, 17, IPL_RUNTIME):
            raise RuntimeError(f"IPL storage read parameters abnormal: {requests[-1]}")
        if read_succeeds:
            offset = page * PAGE_BYTES
            uc.mem_write(destination, ipl[offset:offset + count * PAGE_BYTES])
        uc.reg_write(UC_ARM_REG_R0, 0 if read_succeeds else 1)
        uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))

    emulator.hook_add(UC_HOOK_CODE, read_storage, begin=STORAGE_READ, end=STORAGE_READ)
    expected_stop = IPL_ENTRY if read_succeeds else READ_ERROR_LOOP
    emulator.emu_start(0, expected_stop, count=20_000)
    if emulator.reg_read(UC_ARM_REG_PC) != expected_stop or len(requests) != 1:
        raise RuntimeError("IPL did not complete handoff or enter the read error branch as expected.")
    if read_succeeds:
        offset = 8 * PAGE_BYTES + IPL_ENTRY - IPL_RUNTIME
        if emulator.mem_read(IPL_ENTRY, 16) != ipl[offset:offset + 16]:
            raise RuntimeError("Bytes at the runtime phase entry do not match stock IPL.")
    result = "Read succeeded, entered the runtime phase" if read_succeeds else "Read failed, stopped at the error branch"
    print(f"{result} (0x{expected_stop:08X})")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("firmware", type=Path)
    image = parser.parse_args().firmware.read_bytes()
    if hashlib.sha256(image).hexdigest() != FIRMWARE_SHA256:
        parser.error("Requires the verified X-A3 2.22 firmware FWUP0011.DAT.")
    _, _, _, start, stop, *_ = next(row for row in inspect(image) if row[0] == "IPL")
    ipl = image[start:stop]
    if unpack_from("<I", ipl, 0x20)[0] != 0xF8:
        raise RuntimeError("Stock IPL reset entry mismatch.")
    verify(ipl, True)
    verify(ipl, False)
