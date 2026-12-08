# /// script
# requires-python = ">=3.10"
# dependencies = ["pyelftools", "unicorn"]
# ///
"""Exercise update-mode open preparation with a simulated lower open call."""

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
    for state, lower_result in ((1, 0), (1, 1), (1, 8), (0, 0), (2, 0)):
        uc = Uc(UC_ARCH_ARM, UC_MODE_ARM)
        for address, size in ((0, 0xDA0000), (0xC0D00000, 0x1100000), (0x70000000, 0x100000)):
            uc.mem_map(address, size)
        with elf.open('rb') as source:
            for section in ELFFile(source).iter_sections():
                if section['sh_flags'] & 2:
                    uc.mem_write(section['sh_addr'], section.data())
        read32 = lambda a: unpack('<I', bytes(uc.mem_read(a, 4)))[0]
        uc.mem_write(read32(0x11ADC) + 0x5C, pack('<I', state))
        name_addr, end = 0x70010000, 0x70000000
        item = b'FWUP0011DAT\x20' + bytes(range(8))
        uc.mem_write(name_addr, item)
        open_calls = []

        def hook(emu, address, _size, _data):
            if address == 0x174498:
                ptr = emu.reg_read(UC_ARM_REG_R0)
                open_calls.append((ptr, emu.reg_read(UC_ARM_REG_R1), bytes(emu.mem_read(ptr, 20))))
                emu.reg_write(UC_ARM_REG_R0, lower_result)
            emu.reg_write(UC_ARM_REG_PC, emu.reg_read(UC_ARM_REG_LR))

        for address in (0xCE8E0, 0x174444, 0x174498, 0x1836D8):
            uc.hook_add(UC_HOOK_CODE, hook, begin=address, end=address)
        for reg, value in ((UC_ARM_REG_R0, 0x2C), (UC_ARM_REG_R1, name_addr),
                           (UC_ARM_REG_R2, 0), (UC_ARM_REG_SP, 0x700FFF00), (UC_ARM_REG_LR, end)):
            uc.reg_write(reg, value)
        uc.emu_start(0x175DF4, end, count=10000)
        result = uc.reg_read(UC_ARM_REG_R0)
        expected_calls = [(read32(0x175990), 0, item)] if state == 1 else []
        expected = (int(lower_result == 0) if state == 1 else 0x2C)
        if open_calls != expected_calls or result != expected:
            raise AssertionError(f'state={state}, lower layer={lower_result}, calls={open_calls}, returned={result:#x}')
        print(f'State {state}, lower layer returned {lower_result}: open call {len(open_calls)} times, upper layer returned {result:#x}')

    # Keep the firmware's open wrapper and handle publication, replacing only
    # directory lookup and device open with deterministic outcomes.
    for index, status, handle in ((0, 0, 0x123), (-1, 0, 0), (0, 8, -1)):
        uc = Uc(UC_ARCH_ARM, UC_MODE_ARM)
        for address, size in ((0, 0xDA0000), (0xC0D00000, 0x1100000), (0x70000000, 0x100000)):
            uc.mem_map(address, size)
        with elf.open('rb') as source:
            for section in ELFFile(source).iter_sections():
                if section['sh_flags'] & 2:
                    uc.mem_write(section['sh_addr'], section.data())
        read32 = lambda a: unpack('<I', bytes(uc.mem_read(a, 4)))[0]
        uc.mem_write(read32(0x11ADC) + 0x5C, pack('<I', 1))
        uc.mem_write(read32(0x173F10), pack('<I', 0xFFFFFFFF))
        name_addr, end = 0x70010000, 0x70000000
        item = b'FWUP0011DAT\x20' + bytes(range(8))
        uc.mem_write(name_addr, item)
        searched, opened = [], []

        def integrated(emu, address, _size, _data):
            if address == 0x1E7100:
                args = emu.reg_read(UC_ARM_REG_R1)
                searched.append(bytes(emu.mem_read(read32(args), 20)))
                emu.mem_write(emu.reg_read(UC_ARM_REG_R3), pack('<I', index & 0xFFFFFFFF))
                emu.mem_write(read32(emu.reg_read(UC_ARM_REG_SP)), pack('<II', 0, 1))
            elif address == 0x1E7340:
                opened.append(emu.reg_read(UC_ARM_REG_R3))
                emu.mem_write(emu.reg_read(UC_ARM_REG_R2), pack('<I', handle & 0xFFFFFFFF))
                emu.mem_write(read32(emu.reg_read(UC_ARM_REG_SP)), pack('<I', status))
            emu.reg_write(UC_ARM_REG_PC, emu.reg_read(UC_ARM_REG_LR))

        for address in (0xCE8E0, 0x174444, 0x1E7100, 0x1E7340, 0x1836D8):
            uc.hook_add(UC_HOOK_CODE, integrated, begin=address, end=address)
        for reg, value in ((UC_ARM_REG_R0, 0x2C), (UC_ARM_REG_R1, name_addr),
                           (UC_ARM_REG_R2, 0), (UC_ARM_REG_SP, 0x700FFF00), (UC_ARM_REG_LR, end)):
            uc.reg_write(reg, value)
        uc.emu_start(0x175DF4, end, count=10000)
        result = uc.reg_read(UC_ARM_REG_R0)
        stored = read32(read32(0x173F10))
        expected = int(index == 0 and status == 0)
        if (searched != [item] or opened != ([0] if index == 0 else []) or result != expected
                or stored != (handle if expected else 0xFFFFFFFF)):
            raise AssertionError(f'index={index} status={status}, searched={searched}, opened={opened}, result={result}, stored={stored:#x}')
        print(f'Directory index {index}, open state {status}: upper layer returned {result}, stored handle ID {stored:#x}')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('firmware', type=Path)
    parser.add_argument('elf', type=Path)
    args = parser.parse_args()
    main(args.firmware, args.elf)
