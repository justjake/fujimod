# /// script
# requires-python = ">=3.10"
# dependencies = ["pyelftools", "unicorn"]
# ///
"""Exercise firmware handle publication with a simulated record allocator."""

import argparse
import hashlib
from pathlib import Path
from struct import pack, unpack
from elftools.elf.elffile import ELFFile
from unicorn import UC_ARCH_ARM, UC_HOOK_CODE, UC_MODE_ARM, Uc
from unicorn.arm_const import (UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0,
                               UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3, UC_ARM_REG_SP)
from build_xa3_ipl_elf import FIRMWARE_SHA256


def main(firmware, elf):
    if hashlib.sha256(firmware.read_bytes()).hexdigest() != FIRMWARE_SHA256:
        raise ValueError('Requires stock X-A3 2.22 firmware')
    if hashlib.sha256(elf.read_bytes()).hexdigest() != 'ca75a2e7cfdf5d21957deb9590aa6591434b8c93a8c962189daea2a89abd6fc9':
        raise ValueError('Requires the project-generated X-A3 2.22 main firmware ELF')
    for available in (True, False):
        uc = Uc(UC_ARCH_ARM, UC_MODE_ARM)
        for address, size in ((0, 0xDA0000), (0xC0D00000, 0x1100000), (0x70000000, 0x100000)):
            uc.mem_map(address, size)
        with elf.open('rb') as source:
            for section in ELFFile(source).iter_sections():
                if section['sh_flags'] & 2:
                    uc.mem_write(section['sh_addr'], section.data())
        read32 = lambda a: unpack('<I', bytes(uc.mem_read(a, 4)))[0]
        # Open publishes to 0x173f10, the read wrapper uses 0x1759ac,
        # and the close wrapper reaches the same global via 0x18ce74.
        globals_used = [read32(address) for address in (0x173F10, 0x1759AC, 0x18CE74)]
        if globals_used != [0xC1209514] * 3:
            raise AssertionError(f'Handle ID locations differ across open, read, and close: {globals_used!r}')
        device, record, name, out_handle, out_record = 0x70010000, 0x70020000, 0x70030000, 0x70031000, 0x70032000
        uc.mem_write(device, pack('<I', 0x55))
        uc.mem_write(record, pack('<II', 0x123, 0))
        uc.mem_write(read32(0x2EF61C), pack('<I', record if available else 0))
        uc.mem_write(read32(0x2EF610), pack('<I', 12))
        uc.mem_write(name, b'FWUP0011.DAT\0')
        uc.mem_write(out_handle, pack('<I', 0xDEADBEEF))
        uc.mem_write(out_record, pack('<I', 0xDEADBEEF))
        calls = []

        def hook(emu, address, _size, _data):
            if address == 0x2E8100:
                emu.mem_write(emu.reg_read(UC_ARM_REG_R3), pack('<I', name))
                emu.reg_write(UC_ARM_REG_R0, 0)
            elif address == 0x2EF2CC:
                calls.append('allocate')
                return
            emu.reg_write(UC_ARM_REG_PC, emu.reg_read(UC_ARM_REG_LR))

        for address in (0x2E8100, 0x2EF2CC, 0x2F1638):
            uc.hook_add(UC_HOOK_CODE, hook, begin=address, end=address)
        end, sp = 0x70000000, 0x700FF000
        uc.mem_write(sp, pack('<II', 0, 0))
        for reg, value in ((UC_ARM_REG_R0, device), (UC_ARM_REG_R1, name),
                           (UC_ARM_REG_R2, out_handle), (UC_ARM_REG_R3, out_record),
                           (UC_ARM_REG_SP, sp), (UC_ARM_REG_LR, end)):
            uc.reg_write(reg, value)
        uc.emu_start(0x2EF3D4, end, count=10000)
        result = uc.reg_read(UC_ARM_REG_R0)
        if (calls != ['allocate'] or result != (0 if available else 0xFFFFFFF9)
                or read32(out_handle) != (0x123 if available else 0xDEADBEEF)
                or read32(out_record) != (record if available else 0xDEADBEEF)
                or read32(device + 0x11B0) != (record if available else 0)):
            raise AssertionError(f'available={available}: result={result:#x}, handle={read32(out_handle):#x}, record={read32(out_record):#x}')
        print(f'Record available={available}: returned {result:#x}, handle ID {read32(out_handle):#x}, record {read32(out_record):#x}')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('firmware', type=Path)
    parser.add_argument('elf', type=Path)
    args = parser.parse_args()
    main(args.firmware, args.elf)
