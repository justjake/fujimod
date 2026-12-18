# /// script
# requires-python = ">=3.10"
# dependencies = ["pyelftools", "unicorn"]
# ///
"""Exercise the firmware's direct read branch with a simulated file service."""

import argparse
import hashlib
from pathlib import Path
from struct import pack, unpack

from elftools.elf.elffile import ELFFile
from unicorn import UC_ARCH_ARM, UC_HOOK_CODE, UC_MODE_ARM, Uc
from unicorn.arm_const import (UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0,
                               UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3, UC_ARM_REG_R5,
                               UC_ARM_REG_SP)
from build_xa3_ipl_elf import FIRMWARE_SHA256


def main(firmware, elf):
    if hashlib.sha256(firmware.read_bytes()).hexdigest() != FIRMWARE_SHA256:
        raise ValueError('Requires stock X-A3 2.22 firmware')
    if hashlib.sha256(elf.read_bytes()).hexdigest() != 'ca75a2e7cfdf5d21957deb9590aa6591434b8c93a8c962189daea2a89abd6fc9':
        raise ValueError('Requires the project-generated X-A3 2.22 main firmware ELF')
    for requested, returned in [(16, 16), (16, 5), (16, 0), (16, -3), (5, 5)]:
        uc = Uc(UC_ARCH_ARM, UC_MODE_ARM)
        for address, size in ((0, 0xDA0000), (0xC0D00000, 0x1100000), (0x70000000, 0x100000)):
            uc.mem_map(address, size)
        with elf.open('rb') as source:
            for section in ELFFile(source).iter_sections():
                if section['sh_flags'] & 2:
                    uc.mem_write(section['sh_addr'], section.data())
        read32 = lambda a: unpack('<I', bytes(uc.mem_read(a, 4)))[0]
        context, dest, status, end = 0x70010000, 0x70011000, 0x70012000, 0x70000000
        uc.mem_write(context, pack('<IIII', 0x2C, 0, 0, 0xFFFFFFFF))
        uc.mem_write(dest, b'\xaa' * 32)
        uc.mem_write(read32(0x1E7308), pack('<I', 0))
        uc.mem_write(read32(0x1E7304), pack('<I', 0xFFFFFFFF))
        calls, reports = [], []

        def hook(emu, address, _size, _data):
            r0, r1, r2 = (emu.reg_read(reg) for reg in (UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2))
            if address == 0x1E696C:
                emu.reg_write(UC_ARM_REG_R5, r0)
            elif address == 0x2E8EF0:
                calls.append((r0, r1, r2))
                if returned > 0:
                    emu.mem_write(r1, bytes(range(returned)))
                emu.reg_write(UC_ARM_REG_R0, returned & 0xFFFFFFFF)
            elif address == 0x1E6D64:
                reports.append((r0, r1))
            emu.reg_write(UC_ARM_REG_PC, emu.reg_read(UC_ARM_REG_LR))

        for address in (0x1E696C, 0x3DABCC, 0x2E8EF0, 0x18B95C,
                        0x1E8F24, 0x1E6D64, 0x1E69F0, 0x15F2FC):
            uc.hook_add(UC_HOOK_CODE, hook, begin=address, end=address)
        for reg, value in ((UC_ARM_REG_R0, context), (UC_ARM_REG_R1, dest),
                           (UC_ARM_REG_R2, requested), (UC_ARM_REG_SP, 0x700FFF00),
                           (UC_ARM_REG_LR, end)):
            uc.reg_write(reg, value)
        # The fourth argument is passed in r3 by the caller.
        uc.reg_write(UC_ARM_REG_R3, status)
        uc.emu_start(0x1E78D4, end, count=10000)
        actual = max(returned, 0)
        if (calls != [(0x2C, dest, requested)] or read32(context + 0xC) != actual
                or reports != [(status, 1 if returned >= 0 else returned & 0xFFFFFFFF)]
                or bytes(uc.mem_read(dest, 32)) != bytes(range(actual)) + b'\xaa' * (32 - actual)):
            raise AssertionError(f'Request {requested}, returned {returned}: calls={calls}, reports={reports}, actual={read32(context + 0xC)}')
        print(f'Request {requested}, lower layer returned {returned}: actual record {actual}')

    # Run the entire update-facing wrapper through the direct path; only the
    # device read, locking and seek helpers are substituted. The status mapping
    # and both wrapper layers are original firmware instructions.
    for returned in (16, 5, 0):
        uc = Uc(UC_ARCH_ARM, UC_MODE_ARM)
        for address, size in ((0, 0xDA0000), (0xC0D00000, 0x1100000), (0x70000000, 0x100000)):
            uc.mem_map(address, size)
        with elf.open('rb') as source:
            for section in ELFFile(source).iter_sections():
                if section['sh_flags'] & 2:
                    uc.mem_write(section['sh_addr'], section.data())
        read32 = lambda a: unpack('<I', bytes(uc.mem_read(a, 4)))[0]
        for literal, value in ((0x1759AC, 0x2C), (0x1E7308, 0), (0x1E7304, 0xFFFFFFFF)):
            uc.mem_write(read32(literal), pack('<I', value))
        uc.mem_write(read32(0x11ADC) + 0x5C, pack('<I', 1))
        dest, end = 0x70011000, 0x70000000
        uc.mem_write(dest, b'\xaa' * 32)
        contexts, calls = [], []

        def integrated_hook(emu, address, _size, _data):
            r0, r1, r2 = (emu.reg_read(reg) for reg in (UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2))
            if address == 0x1E696C:
                contexts.append(r0)
                emu.reg_write(UC_ARM_REG_R5, r0)
            elif address == 0x2E8EF0:
                calls.append((r0, r1, r2))
                if returned:
                    emu.mem_write(r1, bytes(range(returned)))
                emu.reg_write(UC_ARM_REG_R0, returned)
            emu.reg_write(UC_ARM_REG_PC, emu.reg_read(UC_ARM_REG_LR))

        for address in (0x1E696C, 0x3DABCC, 0x2E8EF0, 0x18B95C,
                        0x1E8F24, 0x1E69F0, 0x15F2FC):
            uc.hook_add(UC_HOOK_CODE, integrated_hook, begin=address, end=address)
        for reg, value in ((UC_ARM_REG_R0, dest), (UC_ARM_REG_R1, 16),
                           (UC_ARM_REG_SP, 0x700FFF00), (UC_ARM_REG_LR, end)):
            uc.reg_write(reg, value)
        uc.emu_start(0x176278, end, count=10000)
        if (calls != [(0x2C, dest, 16)] or len(contexts) != 1
                or read32(contexts[0] + 0xC) != returned or uc.reg_read(UC_ARM_REG_R0) != 1
                or bytes(uc.mem_read(dest, 32)) != bytes(range(returned)) + b'\xaa' * (32 - returned)):
            raise AssertionError(f'Wrapped request 16, lower layer returned {returned}: calls={calls}, contexts={contexts}')
        print(f'Full wrapped request 16, lower layer returned {returned}: wrapped call returned 1')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('firmware', type=Path)
    parser.add_argument('elf', type=Path)
    args = parser.parse_args()
    main(args.firmware, args.elf)
