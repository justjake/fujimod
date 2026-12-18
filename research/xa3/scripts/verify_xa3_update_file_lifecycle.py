# /// script
# requires-python = ">=3.10"
# dependencies = ["pyelftools", "unicorn"]
# ///
"""Run update file open, size, read and close against simulated device services."""

import argparse
import hashlib
from pathlib import Path
from struct import pack, unpack
from elftools.elf.elffile import ELFFile
from unicorn import UC_ARCH_ARM, UC_HOOK_CODE, UC_MODE_ARM, Uc
from unicorn.arm_const import (UC_ARM_REG_CPSR, UC_ARM_REG_LR, UC_ARM_REG_PC,
                               UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2,
                               UC_ARM_REG_R3, UC_ARM_REG_R5, UC_ARM_REG_R6, UC_ARM_REG_SP)
from build_xa3_ipl_elf import FIRMWARE_SHA256


def main(firmware, elf):
    if hashlib.sha256(firmware.read_bytes()).hexdigest() != FIRMWARE_SHA256:
        raise ValueError('Requires stock X-A3 2.22 firmware')
    if hashlib.sha256(elf.read_bytes()).hexdigest() != 'ca75a2e7cfdf5d21957deb9590aa6591434b8c93a8c962189daea2a89abd6fc9':
        raise ValueError('Requires the project-generated X-A3 2.22 main firmware ELF')
    for returned in (16, 5, 0, -3):
        uc = Uc(UC_ARCH_ARM, UC_MODE_ARM)
        for address, size in ((0, 0xDA0000), (0xC0D00000, 0x1100000), (0x70000000, 0x100000)):
            uc.mem_map(address, size)
        with elf.open('rb') as source:
            for section in ELFFile(source).iter_sections():
                if section['sh_flags'] & 2:
                    uc.mem_write(section['sh_addr'], section.data())
        read32 = lambda a: unpack('<I', bytes(uc.mem_read(a, 4)))[0]
        workspace, descriptor, device, freelist, sp = 0x70010000, 0x70030000, 0x70031000, 0x70032000, 0x700FF000
        uc.mem_write(read32(0x11ADC) + 0x5C, pack('<I', 1))
        uc.mem_write(read32(0x173F10), pack('<I', 0xFFFFFFFF))
        uc.mem_write(read32(0x1E7304), pack('<I', 0xFFFFFFFF))
        uc.mem_write(read32(0x1E7308), pack('<I', 0))
        uc.mem_write(read32(0x2EF61C), pack('<I', freelist))
        uc.mem_write(descriptor + 8, pack('<I', 0x55))
        uc.mem_write(descriptor + 0x4C, pack('<I', 1))
        uc.mem_write(descriptor + 0x88, pack('<Q', 16))
        uc.mem_write(device + 0x5C4, pack('<I', 0))
        uc.mem_write(sp + 0x7C, b'FWUP0011DAT\x20' + bytes(8))
        uc.mem_write(workspace, b'\xaa' * 0x40)
        events, contexts, counts, stopped = [], [], [], []

        def hook(emu, address, _size, _data):
            r0, r1, r2, r3 = (emu.reg_read(reg) for reg in (UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3))
            if address == 0x192A68:
                stopped.append(address)
                emu.emu_stop()
                return
            if address == 0x1E7100:
                events.append(('find', bytes(emu.mem_read(read32(r1), 11))))
                emu.mem_write(r3, pack('<I', 0))
                emu.mem_write(read32(emu.reg_read(UC_ARM_REG_SP)), pack('<II', 0, 1))
            elif address == 0x1E7340:
                events.append(('open',))
                emu.mem_write(r2, pack('<I', 0x123))
                emu.mem_write(read32(emu.reg_read(UC_ARM_REG_SP)), pack('<I', 0))
            elif address == 0x2EAB78 and r1 == 1:
                return
            elif address == 0x2EAB78:
                if r1 != 6:
                    raise AssertionError(f'Unexpected file query {r1}')
                emu.mem_write(r2, pack('<I', 0))
                emu.reg_write(UC_ARM_REG_R0, 0)
            elif address == 0x2EF4A0:
                if r0 != 0x123:
                    raise AssertionError(f'File handle ID error {r0:#x}')
                emu.reg_write(UC_ARM_REG_R0, descriptor)
            elif address == 0x2F2638:
                emu.reg_write(UC_ARM_REG_R0, device)
            elif address == 0x1E696C:
                contexts.append(r0)
                emu.reg_write(UC_ARM_REG_R5, r0)
            elif address == 0x1E7ACC:
                counts.append(read32(contexts[0] + 0xC))
                return
            elif address == 0x2E8EF0:
                events.append(('read', r0, r1, r2))
                if returned > 0:
                    emu.mem_write(r1, bytes(range(returned)))
                emu.reg_write(UC_ARM_REG_R0, returned & 0xFFFFFFFF)
            elif address == 0x2E8D3C:
                events.append(('close', r0))
                return
            elif address == 0x2E8AE8:
                emu.reg_write(UC_ARM_REG_R0, 0)
            elif address == 0x2E7708:
                emu.reg_write(UC_ARM_REG_CPSR, emu.reg_read(UC_ARM_REG_CPSR) | 0x40000000)
            elif address == 0x173EB0:
                emu.reg_write(UC_ARM_REG_R0, 0x70020000)
            elif address == 0x1AFDE0:
                emu.reg_write(UC_ARM_REG_R0, 0)
            elif address == 0x1F8F0:
                events.append(('error', r0))
            emu.reg_write(UC_ARM_REG_PC, emu.reg_read(UC_ARM_REG_LR))

        hooks = (0x192A68, 0x1E7100, 0x1E7340, 0x2EAB78, 0x2EF4A0, 0x2F2638,
                 0x1E696C, 0x1E7ACC, 0x2E8EF0, 0x2E8D3C, 0x2E8AE8, 0x2E7708, 0x173EB0,
                 0x1AFDE0, 0x1F8F0, 0xCE8E0, 0x174444, 0x175F58, 0x27F98C,
                 0x3DABCC, 0x3DAA44, 0x1E6994, 0x2F2830, 0x15F2FC, 0x1E69F0,
                 0x18B95C, 0x1E8F24, 0x2ED61C, 0x2EF390, 0x2F17F0, 0x1836D8)
        for address in hooks:
            uc.hook_add(UC_HOOK_CODE, hook, begin=address, end=address)
        for reg, value in ((UC_ARM_REG_SP, sp), (UC_ARM_REG_R5, workspace), (UC_ARM_REG_R6, 0)):
            uc.reg_write(reg, value)
        uc.emu_start(0x192994, 0x70000000, count=100000)
        actual = max(returned, 0)
        expected = [('find', b'FWUP0011DAT'), ('open',), ('read', 0x123, workspace + 0xC, 16)]
        if returned < 0:
            expected.append(('error', 0x54))
        expected.append(('close', 0x123))
        if (events != expected or stopped != [0x192A68] or len(contexts) != 1
                or counts != [actual] or read32(read32(0x173F10)) != 0xFFFFFFFF
                or read32(descriptor + 8) != 0xFFFFFFFF or read32(read32(0x2EF61C)) != descriptor
                or bytes(uc.mem_read(workspace + 0xC, 16)) != bytes(range(actual)) + b'\xaa' * (16 - actual)):
            raise AssertionError(f'simulated read={returned}, events={events}, stopped={stopped}, counts={counts}, handle={read32(read32(0x173F10)):#x}, record={read32(descriptor + 8):#x}, freelist={read32(read32(0x2EF61C)):#x}')
        print(f'Simulated read {returned}: handle ID 0x123 passed from open through read and close, record reclaimed, entering parsing preparation')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('firmware', type=Path)
    parser.add_argument('elf', type=Path)
    args = parser.parse_args()
    main(args.firmware, args.elf)
