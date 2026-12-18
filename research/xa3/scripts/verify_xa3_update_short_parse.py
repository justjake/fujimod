# /// script
# requires-python = ">=3.10"
# dependencies = ["pyelftools", "unicorn"]
# ///
"""Observe parser accesses on simulated incomplete text-format update data."""

import argparse
import hashlib
from pathlib import Path
from struct import pack, unpack
from elftools.elf.elffile import ELFFile
from unicorn import UC_ARCH_ARM, UC_HOOK_CODE, UC_HOOK_MEM_READ, UC_MODE_ARM, Uc
from unicorn.arm_const import (UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0,
                               UC_ARM_REG_R1, UC_ARM_REG_SP)
from build_xa3_ipl_elf import FIRMWARE_SHA256


def main(firmware, elf):
    if hashlib.sha256(firmware.read_bytes()).hexdigest() != FIRMWARE_SHA256:
        raise ValueError('Requires stock X-A3 2.22 firmware')
    if hashlib.sha256(elf.read_bytes()).hexdigest() != 'ca75a2e7cfdf5d21957deb9590aa6591434b8c93a8c962189daea2a89abd6fc9':
        raise ValueError('Requires the project-generated X-A3 2.22 main firmware ELF')
    for received in (0, 5, 15):
        uc = Uc(UC_ARCH_ARM, UC_MODE_ARM)
        for address, size in ((0, 0xDA0000), (0xC0D00000, 0x1100000), (0x70000000, 0x100000)):
            uc.mem_map(address, size)
        with elf.open('rb') as source:
            for section in ELFFile(source).iter_sections():
                if section['sh_flags'] & 2:
                    uc.mem_write(section['sh_addr'], section.data())
        output, control, buffer = 0x70010000, 0x70011000, 0x70020000
        uc.mem_write(buffer, b'\x41' * 0x400)
        uc.mem_write(buffer, b'LENGTH=32 SUM=0'[:received])
        uc.mem_write(control, pack('<II', received, buffer))
        reads, checkpoints = [], []

        def instruction(emu, address, _size, _data):
            if address == 0x1ED640:
                emu.reg_write(UC_ARM_REG_R0, 0)
                emu.reg_write(UC_ARM_REG_PC, emu.reg_read(UC_ARM_REG_LR))
            elif address == 0x19256C:
                checkpoints.append((emu.reg_read(UC_ARM_REG_R0), unpack('<I', bytes(emu.mem_read(output + 4, 4)))[0]))

        def memory(_emu, _access, address, size, _value, _data):
            reads.append((address - buffer, size))

        uc.hook_add(UC_HOOK_CODE, instruction, begin=0x1ED640, end=0x1ED640)
        uc.hook_add(UC_HOOK_CODE, instruction, begin=0x19256C, end=0x19256C)
        uc.hook_add(UC_HOOK_MEM_READ, memory, begin=buffer, end=buffer + 0x3FF)
        end = 0x70000000
        for reg, value in ((UC_ARM_REG_R0, output), (UC_ARM_REG_R1, control),
                           (UC_ARM_REG_SP, 0x700FF000), (UC_ARM_REG_LR, end)):
            uc.reg_write(reg, value)
        uc.emu_start(0x192494, end, count=100000)
        result = uc.reg_read(UC_ARM_REG_R0)
        if result != 0xFFFFFFFF or not any(offset >= received for offset, _ in reads):
            raise AssertionError(f'Received {received}: returned {result:#x}, read access {reads!r}')
        if received == 15 and (checkpoints != [(0, 32)] or not any(offset >= 0x100 for offset, _ in reads)):
            raise AssertionError(f'No check for declared length 32 observed: {checkpoints!r}')
        if received < 15 and checkpoints:
            raise AssertionError(f'Incomplete header unexpectedly reached the check: {checkpoints!r}')
        print(f'Received {received} bytes: parsing returned failure, access exceeded the received range, checkpoint {checkpoints}')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('firmware', type=Path)
    parser.add_argument('elf', type=Path)
    args = parser.parse_args()
    main(args.firmware, args.elf)
