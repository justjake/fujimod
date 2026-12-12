# /// script
# requires-python = ">=3.10"
# dependencies = ["pyelftools", "unicorn"]
# ///
"""Exercise firmware file-record pool initialization and exhaustion."""

import argparse
import hashlib
from pathlib import Path
from struct import pack, unpack
from elftools.elf.elffile import ELFFile
from unicorn import UC_ARCH_ARM, UC_HOOK_CODE, UC_MODE_ARM, Uc
from unicorn.arm_const import UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_SP
from build_xa3_ipl_elf import FIRMWARE_SHA256


def main(firmware, elf):
    if hashlib.sha256(firmware.read_bytes()).hexdigest() != FIRMWARE_SHA256:
        raise ValueError('Requires stock X-A3 2.22 firmware')
    if hashlib.sha256(elf.read_bytes()).hexdigest() != 'ca75a2e7cfdf5d21957deb9590aa6591434b8c93a8c962189daea2a89abd6fc9':
        raise ValueError('Requires the project-generated X-A3 2.22 main firmware ELF')
    uc = Uc(UC_ARCH_ARM, UC_MODE_ARM)
    for address, size in ((0, 0xDA0000), (0xC0D00000, 0x1100000), (0x70000000, 0x100000)):
        uc.mem_map(address, size)
    with elf.open('rb') as source:
        for section in ELFFile(source).iter_sections():
            if section['sh_flags'] & 2:
                uc.mem_write(section['sh_addr'], section.data())
    read32 = lambda a: unpack('<I', bytes(uc.mem_read(a, 4)))[0]
    free_ptr, counter_ptr, pool = (read32(a) for a in (0x2EF61C, 0x2EF610, 0x2EF614))
    uc.mem_write(free_ptr, pack('<I', 0))
    uc.mem_write(counter_ptr, pack('<I', 1))
    allocations = []

    def hook(emu, address, _size, _data):
        if address == 0x2F26C0:
            allocations.append(address)
            emu.reg_write(UC_ARM_REG_R0, 0x70040000)
        emu.reg_write(UC_ARM_REG_PC, emu.reg_read(UC_ARM_REG_LR))

    for address in (0x2F26C0, 0x2F15D0, 0x2ED61C, 0x2EF390):
        uc.hook_add(UC_HOOK_CODE, hook, begin=address, end=address)
    results = []
    for index in range(12):
        uc.reg_write(UC_ARM_REG_SP, 0x700FF000)
        uc.reg_write(UC_ARM_REG_LR, 0x70000000)
        uc.emu_start(0x2EF2CC, 0x70000000, count=100000)
        record = uc.reg_read(UC_ARM_REG_R0)
        if index < 11:
            if record != pool + index * 0x448 or read32(record) != index + 1 or read32(record + 8) != 0xFFFFFFFF:
                raise AssertionError(f'Item {index + 1} entry record or handle ID is incorrect: {record:#x}')
            results.append(read32(record))
        elif record != 0:
            raise AssertionError(f'Still returned a record after exhaustion: {record:#x}')
    if len(allocations) != 1 or read32(counter_ptr) != 12 or read32(free_ptr) != 0:
        raise AssertionError('Record pool initialization count, counter, or free list state is incorrect')
    print(f'Initialized 11 records, handle IDs in order: {results}; the 12th call returned empty, allocation backend called once')
    released = pool + 2 * 0x448
    for reg, value in ((UC_ARM_REG_R0, 0), (UC_ARM_REG_R1, released),
                       (UC_ARM_REG_SP, 0x700FF000), (UC_ARM_REG_LR, 0x70000000)):
        uc.reg_write(reg, value)
    uc.emu_start(0x2EF4C0, 0x70000000, count=100000)
    if read32(free_ptr) != released or read32(released + 8) != 0xFFFFFFFF:
        raise AssertionError('Released record did not enter the free list')
    uc.reg_write(UC_ARM_REG_SP, 0x700FF000)
    uc.reg_write(UC_ARM_REG_LR, 0x70000000)
    uc.emu_start(0x2EF2CC, 0x70000000, count=100000)
    if uc.reg_read(UC_ARM_REG_R0) != released or read32(released) != 3 or read32(free_ptr) != 0:
        raise AssertionError('Released record was not reallocated with the same handle ID')
    print('Release record 3 and reallocate: obtained the same record, handle ID still 3')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('firmware', type=Path)
    parser.add_argument('elf', type=Path)
    args = parser.parse_args()
    main(args.firmware, args.elf)
