# /// script
# requires-python = ">=3.10"
# dependencies = ["pyelftools", "unicorn"]
# ///
"""Exercise close-wrapper control flow with simulated dependent services."""

import argparse
import hashlib
from pathlib import Path
from struct import pack, unpack
from elftools.elf.elffile import ELFFile
from unicorn import UC_ARCH_ARM, UC_HOOK_CODE, UC_MODE_ARM, Uc
from unicorn.arm_const import (UC_ARM_REG_CPSR, UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0,
                               UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_SP)
from build_xa3_ipl_elf import FIRMWARE_SHA256


def main(firmware, elf):
    if hashlib.sha256(firmware.read_bytes()).hexdigest() != FIRMWARE_SHA256:
        raise ValueError('Requires stock X-A3 2.22 firmware')
    if hashlib.sha256(elf.read_bytes()).hexdigest() != 'ca75a2e7cfdf5d21957deb9590aa6591434b8c93a8c962189daea2a89abd6fc9':
        raise ValueError('Requires the project-generated X-A3 2.22 main firmware ELF')
    for mode, state, close_result in ((0x2C, 0, 0), (0x2C, 2, 0), (0x2C, 1, 0),
                                      (0x2C, 1, 7), (0x0C, 1, 7)):
        uc = Uc(UC_ARCH_ARM, UC_MODE_ARM)
        for address, length in ((0, 0xDA0000), (0xC0D00000, 0x1100000), (0x70000000, 0x100000)):
            uc.mem_map(address, length)
        with elf.open('rb') as source:
            for section in ELFFile(source).iter_sections():
                if section['sh_flags'] & 2:
                    uc.mem_write(section['sh_addr'], section.data())
        read32 = lambda a: unpack('<I', bytes(uc.mem_read(a, 4)))[0]
        uc.mem_write(read32(0x176440), pack('<I', state))
        calls, errors = [], []

        def hook(emu, address, _size, _data):
            if address == 0x174508:
                calls.append(emu.reg_read(UC_ARM_REG_R0))
                emu.reg_write(UC_ARM_REG_R0, close_result)
            elif address == 0x1F8F0:
                errors.append(emu.reg_read(UC_ARM_REG_R0))
            emu.reg_write(UC_ARM_REG_PC, emu.reg_read(UC_ARM_REG_LR))

        for address in (0x175E6C, 0x175F58, 0x174508, 0x176068, 0xCE8E0, 0x1F8F0):
            uc.hook_add(UC_HOOK_CODE, hook, begin=address, end=address)
        end = 0x70000000
        for reg, value in ((UC_ARM_REG_R0, mode), (UC_ARM_REG_SP, 0x700FFF00), (UC_ARM_REG_LR, end)):
            uc.reg_write(reg, value)
        uc.emu_start(0x176164, end, count=10000)
        result = uc.reg_read(UC_ARM_REG_R0)
        expected_calls = 1 if state == 1 else 0
        expected_errors = [0x63] if state == 1 and mode == 0x0C and close_result else []
        if len(calls) != expected_calls or result != (1 if state == 1 else 0) or errors != expected_errors:
            raise AssertionError(f'mode={mode:#x}, state={state}, close={close_result}, calls={calls}, result={result}, errors={errors}')
        print(f'Mode {mode:#04x}, state {state}, lower layer returned {close_result}: call {len(calls)} times, returned {result}, reported {errors}')

    # Execute the intermediate close path too. File metadata lookup and the
    # device services are simulated; the close and record-cleanup routines,
    # wrapper and status conversion are original firmware instructions.
    for close_result in (0, -3):
        uc = Uc(UC_ARCH_ARM, UC_MODE_ARM)
        for address, length in ((0, 0xDA0000), (0xC0D00000, 0x1100000), (0x70000000, 0x100000)):
            uc.mem_map(address, length)
        with elf.open('rb') as source:
            for section in ELFFile(source).iter_sections():
                if section['sh_flags'] & 2:
                    uc.mem_write(section['sh_addr'], section.data())
        read32 = lambda a: unpack('<I', bytes(uc.mem_read(a, 4)))[0]
        uc.mem_write(read32(0x176440), pack('<I', 1))
        uc.mem_write(read32(0x173F10), pack('<I', 0x2C))
        uc.mem_write(read32(0x1E7304), pack('<I', 0xFFFFFFFF))
        descriptor, device, freelist = 0x70030000, 0x70031000, 0x70032000
        uc.mem_write(descriptor + 8, pack('<I', 0x55))
        uc.mem_write(descriptor + 0x4C, pack('<I', 1))
        uc.mem_write(device + 0x5C4, pack('<I', 0))
        uc.mem_write(read32(0x2EF61C), pack('<I', freelist))
        calls = []

        def integrated(emu, address, _size, _data):
            if address == 0x173EB0:
                emu.reg_write(UC_ARM_REG_R0, 0x70020000)
            elif address == 0x2EAB78:
                if emu.reg_read(UC_ARM_REG_R1) != 6:
                    raise AssertionError('Query type is not 6')
                emu.mem_write(emu.reg_read(UC_ARM_REG_R2), pack('<I', 0))
                emu.reg_write(UC_ARM_REG_R0, 0)
            elif address == 0x2E8D3C:
                calls.append(emu.reg_read(UC_ARM_REG_R0))
                return
            elif address == 0x2EF4A0:
                emu.reg_write(UC_ARM_REG_R0, descriptor)
            elif address == 0x2F2638:
                emu.reg_write(UC_ARM_REG_R0, device)
            elif address == 0x2E8AE8:
                emu.reg_write(UC_ARM_REG_R0, close_result & 0xFFFFFFFF)
            elif address == 0x2E7708:
                emu.reg_write(UC_ARM_REG_CPSR, emu.reg_read(UC_ARM_REG_CPSR) | 0x40000000)
            emu.reg_write(UC_ARM_REG_PC, emu.reg_read(UC_ARM_REG_LR))

        for address in (0x175F58, 0x173EB0, 0x27F98C, 0x3DABCC, 0x1E6994,
                        0x2F2830, 0x2EAB78, 0x2E8D3C, 0x2EF4A0, 0x2F2638,
                        0x2E8AE8, 0x2ED61C, 0x2EF390, 0x2E7708, 0x2F17F0,
                        0x15F2FC, 0xCE8E0):
            uc.hook_add(UC_HOOK_CODE, integrated, begin=address, end=address)
        end = 0x70000000
        for reg, value in ((UC_ARM_REG_R0, 0x2C), (UC_ARM_REG_SP, 0x700FFF00), (UC_ARM_REG_LR, end)):
            uc.reg_write(reg, value)
        uc.emu_start(0x176164, end, count=10000)
        result = uc.reg_read(UC_ARM_REG_R0)
        handle = read32(read32(0x173F10))
        if (calls != [0x2C] or result != 1 or handle != 0xFFFFFFFF
                or read32(descriptor + 8) != 0xFFFFFFFF
                or read32(read32(0x2EF61C)) != descriptor):
            raise AssertionError(f'Intermediate close returned {close_result}: calls={calls}, result={result}, handle={handle:#x}')
        print(f'Executed the full close path; simulated device returned {close_result}: handle ID reset, record reclaimed, upper layer returned {result}')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('firmware', type=Path)
    parser.add_argument('elf', type=Path)
    args = parser.parse_args()
    main(args.firmware, args.elf)
