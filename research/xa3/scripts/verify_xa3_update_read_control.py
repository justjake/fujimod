# /// script
# requires-python = ">=3.10"
# dependencies = ["pyelftools", "unicorn"]
# ///
"""Exercise the update caller's open/read/close decisions with mocked services."""

import argparse
import hashlib
from pathlib import Path
from struct import pack, unpack
from elftools.elf.elffile import ELFFile
from unicorn import UC_ARCH_ARM, UC_HOOK_CODE, UC_MODE_ARM, Uc
from unicorn.arm_const import (UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0,
                               UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R5,
                               UC_ARM_REG_R6, UC_ARM_REG_SP)
from build_xa3_ipl_elf import FIRMWARE_SHA256


def main(firmware, elf):
    if hashlib.sha256(firmware.read_bytes()).hexdigest() != FIRMWARE_SHA256:
        raise ValueError('Requires stock X-A3 2.22 firmware')
    if hashlib.sha256(elf.read_bytes()).hexdigest() != 'ca75a2e7cfdf5d21957deb9590aa6591434b8c93a8c962189daea2a89abd6fc9':
        raise ValueError('Requires the project-generated X-A3 2.22 main firmware ELF')
    for opened, length, read_result in ((0, 0x1234, 1), (1, 0x1234, 1),
                                        (1, 0x1234, 0), (1, 0, 0)):
        uc = Uc(UC_ARCH_ARM, UC_MODE_ARM)
        for address, size in ((0, 0xDA0000), (0xC0D00000, 0x1100000), (0x70000000, 0x100000)):
            uc.mem_map(address, size)
        with elf.open('rb') as source:
            for section in ELFFile(source).iter_sections():
                if section['sh_flags'] & 2:
                    uc.mem_write(section['sh_addr'], section.data())
        sp, workspace = 0x700FF000, 0x70010000
        uc.mem_write(sp + 0x7C, b'FWUP0011DAT\x20')
        uc.mem_write(workspace, b'\xa5' * 0x40)
        calls, stopped = [], []

        def hook(emu, address, _size, _data):
            r0, r1, r2 = (emu.reg_read(reg) for reg in (UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2))
            if address in (0x192A68, 0x1929FC):
                stopped.append(address)
                emu.emu_stop()
                return
            if address == 0x175DF4:
                calls.append(('open', r0, r1, r2))
                emu.reg_write(UC_ARM_REG_R0, opened)
            elif address == 0x174460:
                calls.append(('size',))
                emu.reg_write(UC_ARM_REG_R0, length)
            elif address == 0x176278:
                calls.append(('read', r0, r1))
                emu.reg_write(UC_ARM_REG_R0, read_result)
            elif address == 0x192F0C:
                calls.append(('close',))
            elif address == 0x1AFDE0:
                emu.reg_write(UC_ARM_REG_R0, 0)
            emu.reg_write(UC_ARM_REG_PC, emu.reg_read(UC_ARM_REG_LR))

        for address in (0x175DF4, 0x174460, 0x176278, 0x192F0C, 0x1AFDE0, 0x192A68, 0x1929FC):
            uc.hook_add(UC_HOOK_CODE, hook, begin=address, end=address)
        for reg, value in ((UC_ARM_REG_SP, sp), (UC_ARM_REG_R5, workspace), (UC_ARM_REG_R6, 0)):
            uc.reg_write(reg, value)
        uc.emu_start(0x192994, 0x70000000, count=10000)
        expected = [('open', 0x2C, sp + 0x7C, 0)]
        if opened:
            expected += [('size',), ('read', workspace + 0xC, length)]
        expected += [('close',)]
        expected_stop = 0x192A68 if opened else 0x1929FC
        pointer = unpack('<I', bytes(uc.mem_read(workspace + 4, 4)))[0]
        if (calls != expected or stopped != [expected_stop]
                or pointer != (workspace + 0xC if opened else 0xA5A5A5A5)):
            raise AssertionError(f'open={opened}, length={length}, read={read_result}: calls={calls}, stopped={stopped}, pointer={pointer:#x}')
        print(f'open={opened} length={length} read returned={read_result}: call {[item[0] for item in calls]}, jump {expected_stop:#x}')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('firmware', type=Path)
    parser.add_argument('elf', type=Path)
    args = parser.parse_args()
    main(args.firmware, args.elf)
