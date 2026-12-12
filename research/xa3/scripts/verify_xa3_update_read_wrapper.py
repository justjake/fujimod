# /// script
# requires-python = ">=3.10"
# dependencies = ["pyelftools", "unicorn"]
# ///
"""Run the update read wrapper with a simulated lower-level file service."""

import argparse
import hashlib
from pathlib import Path
from struct import pack, unpack

from elftools.elf.elffile import ELFFile
from unicorn import UC_ARCH_ARM, UC_HOOK_CODE, UC_MODE_ARM, Uc
from unicorn.arm_const import (UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0,
                               UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3,
                               UC_ARM_REG_SP)

from build_xa3_ipl_elf import FIRMWARE_SHA256


def main(firmware, elf):
    if hashlib.sha256(firmware.read_bytes()).hexdigest() != FIRMWARE_SHA256:
        raise ValueError('Requires stock X-A3 2.22 firmware')
    if hashlib.sha256(elf.read_bytes()).hexdigest() != 'ca75a2e7cfdf5d21957deb9590aa6591434b8c93a8c962189daea2a89abd6fc9':
        raise ValueError('Requires the project-generated X-A3 2.22 main firmware ELF')
    for status, expected, errors in [(0, 1, []), (4, 1, []), (0x10, 0, []),
                                     (1, 0, [0x54]), (2, 0, [0x54]),
                                     (8, 0, [0x54]), (0x11, 0, [0x54])]:
        uc = Uc(UC_ARCH_ARM, UC_MODE_ARM)
        for address, size in ((0, 0xDA0000), (0xC0D00000, 0x1100000), (0x70000000, 0x100000)):
            uc.mem_map(address, size)
        with elf.open('rb') as source:
            for section in ELFFile(source).iter_sections():
                if section['sh_flags'] & 2:
                    uc.mem_write(section['sh_addr'], section.data())
        get32 = lambda a: unpack('<I', bytes(uc.mem_read(a, 4)))[0]
        uc.mem_write(get32(0x1759AC), pack('<I', 0x2C))
        uc.mem_write(get32(0x11ADC) + 0x5C, pack('<I', 1))
        dest, length, end = 0x70010000, 0x1234, 0x70000000
        calls, reported = [], []

        def service(emu, address, _size, _data):
            if address == 0x1E78D4:
                args = [emu.reg_read(reg) for reg in (UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3)]
                calls.append([get32(args[0]), *args[1:3]])
                emu.mem_write(args[3], pack('<I', status))
            else:
                reported.append(emu.reg_read(UC_ARM_REG_R0))
            emu.reg_write(UC_ARM_REG_PC, emu.reg_read(UC_ARM_REG_LR))

        for address in (0x1E78D4, 0x1F8F0):
            uc.hook_add(UC_HOOK_CODE, service, begin=address, end=address)
        for reg, value in ((UC_ARM_REG_R0, dest), (UC_ARM_REG_R1, length),
                           (UC_ARM_REG_SP, 0x700FFF00), (UC_ARM_REG_LR, end)):
            uc.reg_write(reg, value)
        uc.emu_start(0x176278, end, count=10000)
        result = uc.reg_read(UC_ARM_REG_R0)
        if calls != [[0x2C, dest, length]] or result != expected or reported != errors:
            raise AssertionError(f'status={status:#x}: calls={calls}, result={result}, errors={reported}')
        print(f'State {status:#04x}: returned {result}, reported {reported}')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('firmware', type=Path)
    parser.add_argument('elf', type=Path)
    args = parser.parse_args()
    main(args.firmware, args.elf)
