# /// script
# requires-python = ">=3.10"
# dependencies = ["pyelftools", "unicorn"]
# ///
"""Exercise a firmware short-name directory matcher with synthetic entries."""

import argparse
import hashlib
from pathlib import Path
from struct import pack

from elftools.elf.elffile import ELFFile
from unicorn import UC_ARCH_ARM, UC_HOOK_CODE, UC_MODE_ARM, Uc
from unicorn.arm_const import (UC_ARM_REG_LR, UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R4,
                               UC_ARM_REG_R5, UC_ARM_REG_R6, UC_ARM_REG_SP)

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
    query_addr, entries_addr, global_addr, end = 0x70010000, 0x70011000, 0x70012000, 0x70000000
    cases = [
        ('Stock update name', b'FWUP0011DAT', [(b'FWUP0011DAT', 0)], 0),
        ('Custom short name', b'CUSTOM  BIN', [(b'CUSTOM  BIN', 0)], 0),
        ('Different extension', b'CUSTOM  BIN', [(b'CUSTOM  TXT', 0)], None),
        ('Skip directory', b'CUSTOM  BIN', [(b'CUSTOM  BIN', 0x10)], None),
        ('Second entry matches', b'CUSTOM  BIN', [(b'OTHER   BIN', 0), (b'CUSTOM  BIN', 0)], 1),
        ('Original lowercase differs', b'CUSTOM  BIN', [(b'custom  bin', 0)], None),
    ]
    for label, query, entries, expected in cases:
        if len(query) != 11 or any(len(name) != 11 for name, _ in entries):
            raise ValueError('Experimental short name must be 11 bytes')
        uc.mem_write(query_addr, query + b'\xa5' + bytes(4))
        uc.mem_write(entries_addr, bytes(0x100))
        for index, (name, attributes) in enumerate(entries):
            uc.mem_write(entries_addr + index * 0x14, name + bytes([attributes]) + bytes([0x70 + index]) * 8)
        uc.mem_write(global_addr, pack('<I', entries_addr))
        observed = []

        def record(emu, address, _size, _data):
            observed.append((address, emu.reg_read(UC_ARM_REG_R1)))
            if address != 0x17436C:
                emu.emu_stop()

        hooks = [uc.hook_add(UC_HOOK_CODE, record, begin=address, end=address)
                 for address in (0x17436C, 0x174384, 0x174388)]
        for reg, value in ((UC_ARM_REG_R4, query_addr), (UC_ARM_REG_R5, 0x18),
                           (UC_ARM_REG_R6, global_addr), (UC_ARM_REG_SP, 0x700FFF00),
                           (UC_ARM_REG_LR, end)):
            uc.reg_write(reg, value)
        # Start at the original mask calculation; initial I/O and list construction
        # are intentionally outside the experiment.
        uc.emu_start(0x1742A4, end, count=10_000)
        for hook in hooks:
            uc.hook_del(hook)
        if expected is None:
            if len(observed) != 1 or observed[0][0] != 0x174384:
                raise RuntimeError(f'{label} unexpected match')
        else:
            if (len(observed) != 2 or observed[0] != (0x17436C, entries_addr + 0x14 * expected)
                    or observed[1][0] != 0x174388):
                raise RuntimeError(f'{label} matched the wrong entry: {observed!r}')
            result = bytes(uc.mem_read(query_addr, 16))
            wanted = entries[expected][0] + bytes([entries[expected][1]]) + bytes(4)
            if result != wanted or uc.reg_read(UC_ARM_REG_R0) != 0:
                raise RuntimeError(f'{label} copy result or return code is wrong after success: {result.hex()}')
        print(f'{label}: ' + ('no match' if expected is None else f'matched entry {expected + 1} entries'))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('firmware', type=Path)
    parser.add_argument('elf', type=Path)
    args = parser.parse_args()
    main(args.firmware, args.elf)
