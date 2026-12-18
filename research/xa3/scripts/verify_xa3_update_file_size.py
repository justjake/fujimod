# /// script
# requires-python = ">=3.10"
# dependencies = ["pyelftools", "unicorn"]
# ///
"""Verify the update size-query chain with synthetic file descriptors."""

import argparse
import hashlib
from pathlib import Path
from struct import pack, unpack
from elftools.elf.elffile import ELFFile
from unicorn import UC_ARCH_ARM, UC_HOOK_CODE, UC_MODE_ARM, Uc
from unicorn.arm_const import (UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0, UC_ARM_REG_SP)
from build_xa3_ipl_elf import FIRMWARE_SHA256


def main(firmware, elf):
    if hashlib.sha256(firmware.read_bytes()).hexdigest() != FIRMWARE_SHA256:
        raise ValueError('Requires stock X-A3 2.22 firmware')
    if hashlib.sha256(elf.read_bytes()).hexdigest() != 'ca75a2e7cfdf5d21957deb9590aa6591434b8c93a8c962189daea2a89abd6fc9':
        raise ValueError('Requires the project-generated X-A3 2.22 main firmware ELF')
    for size, valid in ((0, True), (0x12345678, True), (0x100001234, True), (0x1234, False)):
        uc = Uc(UC_ARCH_ARM, UC_MODE_ARM)
        for address, length in ((0, 0xDA0000), (0xC0D00000, 0x1100000), (0x70000000, 0x100000)):
            uc.mem_map(address, length)
        with elf.open('rb') as source:
            for section in ELFFile(source).iter_sections():
                if section['sh_flags'] & 2:
                    uc.mem_write(section['sh_addr'], section.data())
        read32 = lambda a: unpack('<I', bytes(uc.mem_read(a, 4)))[0]
        descriptor, device, end = 0x70010000, 0x70011000, 0x70000000
        uc.mem_write(read32(0x173F10), pack('<I', 0x2C))
        uc.mem_write(descriptor + 8, pack('<I', 0x55))
        uc.mem_write(descriptor + 0x88, pack('<Q', size))
        uc.mem_write(device + 0x5C4, pack('<I', 0))
        seen = []

        def hook(emu, address, _size, _data):
            if address == 0x2EF4A0:
                seen.append(emu.reg_read(UC_ARM_REG_R0))
                emu.reg_write(UC_ARM_REG_R0, descriptor if valid else 0)
            elif address == 0x2F2638:
                emu.reg_write(UC_ARM_REG_R0, device)
            emu.reg_write(UC_ARM_REG_PC, emu.reg_read(UC_ARM_REG_LR))

        for address in (0x27F98C, 0x3DABCC, 0x3DAA44, 0x2EF4A0, 0x2F2638):
            uc.hook_add(UC_HOOK_CODE, hook, begin=address, end=address)
        uc.reg_write(UC_ARM_REG_SP, 0x700FFF00)
        uc.reg_write(UC_ARM_REG_LR, end)
        uc.emu_start(0x174460, end, count=10000)
        result = uc.reg_read(UC_ARM_REG_R0)
        expected = (size & 0xFFFFFFFF) if valid else 0
        if seen != [0x2C] or result != expected:
            raise AssertionError(f'Length {size:#x}, valid={valid}: params={seen}, returned={result:#x}')
        print(f'Length {size:#x}, handle valid={valid}: returned {result:#x}')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('firmware', type=Path)
    parser.add_argument('elf', type=Path)
    args = parser.parse_args()
    main(args.firmware, args.elf)
