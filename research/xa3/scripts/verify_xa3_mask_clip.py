# /// script
# requires-python = ">=3.10"
# dependencies = ["pyelftools", "unicorn"]
# ///
"""Check the X-A3 firmware mask rectangle clipping on a synthetic surface."""

import argparse
import hashlib
from pathlib import Path
from struct import pack, unpack

from elftools.elf.elffile import ELFFile
from unicorn import UC_ARCH_ARM, UC_HOOK_CODE, UC_MODE_ARM, Uc
from unicorn.arm_const import UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3, UC_ARM_REG_SP

from build_xa3_ipl_elf import FIRMWARE_SHA256


def verify(elf_path):
    uc = Uc(UC_ARCH_ARM, UC_MODE_ARM)
    for address, size in ((0, 0xDA0000), (0xC0D00000, 0x1100000), (0x70000000, 0x100000)):
        uc.mem_map(address, size)
    with elf_path.open('rb') as source:
        for section in ELFFile(source).iter_sections():
            if section['sh_flags'] & 2:
                uc.mem_write(section['sh_addr'], section.data())
    # Synthetic surface descriptor; run the firmware binder to install it.
    uc.mem_write(0x70020454, pack('<I', 0x70021000))
    uc.mem_write(0x70021000, pack('<I', 0x70022000))
    uc.mem_write(0x70021008, pack('<I', 0x70023000))
    uc.mem_write(0x70023000, pack('<6I', 0, 0, 720, 4, 480, 0))
    uc.mem_write(0x70022000, pack('<5I', 720, 480, 0, 0, 0))
    uc.reg_write(UC_ARM_REG_R0, 0x70020000)
    uc.reg_write(UC_ARM_REG_SP, 0x700FFF00)
    uc.reg_write(UC_ARM_REG_LR, 0x70000000)
    uc.emu_start(0x42F94C, 0x42FDA0, count=1000)
    if uc.reg_read(UC_ARM_REG_PC) != 0x42FDA0:
        raise RuntimeError('Firmware graphics target binding did not reach the expected location')
    installed, = unpack('<I', uc.mem_read(0xC1281E84, 4))
    actual_width, = unpack('<I', uc.mem_read(0xC1281ED4, 4))
    actual_height, = unpack('<I', uc.mem_read(0xC1281EC4, 4))
    resource, = unpack('<I', uc.mem_read(0xC1281EB8, 4))
    if (installed, actual_width, actual_height, resource) != (0x70020000, 720, 480, 0x70023000):
        raise RuntimeError('Firmware graphics target binding result abnormal')
    print('Stock binding flow sets the test target, 720×480 size, and simulated mask resource pointer')

    cases = [((142, 438, 122, 38), (142, 263, 438, 475)),
             ((142, 438, 182, 38), (142, 323, 438, 475)),
             ((142, 438, 344, 38), (142, 485, 438, 475)),
             ((-10, -5, 100, 100), (0, 89, 0, 94)),
             ((700, 470, 50, 30), (700, 719, 470, 479)),
             ((800, 0, 5, 5), None)]
    for rectangle, expected in cases:
        reached = []
        pointers = []

        def observe_pointer(emu, address, _size, _data):
            pointers.append((address, emu.reg_read(UC_ARM_REG_R2)))

        pointer_hooks = [uc.hook_add(UC_HOOK_CODE, observe_pointer, begin=a, end=a)
                         for a in (0x44AEBC, 0x44AEC4)]

        def stop(emu, address, _size, _data):
            result = None if address == 0x44B014 else unpack('<4i', emu.mem_read(emu.reg_read(UC_ARM_REG_SP) + 0x30, 16))
            reached.append(result)
            emu.emu_stop()

        hooks = [uc.hook_add(UC_HOOK_CODE, stop, begin=a, end=a) for a in (0x44AFC8, 0x44B014)]
        x, y, width, height = rectangle
        for reg, value in zip((UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3),
                              (0, 0x1501, x & 0xFFFFFFFF, y & 0xFFFFFFFF)):
            uc.reg_write(reg, value)
        uc.reg_write(UC_ARM_REG_SP, 0x700FFF00)
        uc.reg_write(UC_ARM_REG_LR, 0x70000000)
        uc.mem_write(0x700FFF00, pack('<2I', width, height))
        uc.emu_start(0x44AEA0, 0x70000000, count=2000)
        for hook in hooks + pointer_hooks:
            uc.hook_del(hook)
        if pointers != [(0x44AEBC, 0x70020000), (0x44AEC4, 0x70021000)]:
            raise RuntimeError(f'Graphics target pointer used for clipping abnormal: {pointers!r}')
        if reached != [expected]:
            raise RuntimeError(f'Rectangle {rectangle} result mismatch: {reached!r}')
        print(f'{rectangle} → {expected if expected is not None else "No intersection"}')


def verify_surface_constructor(elf_path):
    uc = Uc(UC_ARCH_ARM, UC_MODE_ARM)
    for address, size in ((0, 0xDA0000), (0xC0D00000, 0x1100000), (0x70000000, 0x100000)):
        uc.mem_map(address, size)
    with elf_path.open('rb') as source:
        for section in ELFFile(source).iter_sections():
            if section['sh_flags'] & 2:
                uc.mem_write(section['sh_addr'], section.data())
    config, info, fmt, context = 0x70011000, 0x70012000, 0x70013000, 0x70014000
    for width, has_aux, expected_stride, expected_bits in ((720, 0, 96, 1),
                                                              (721, 0, 96, 1),
                                                              (769, 0, 104, 1),
                                                              (720, 1, 360, 4)):
        for address, size in ((config, 0x100), (info, 0x100), (fmt, 0x100)):
            uc.mem_write(address, bytes(size))
        for address, value in ((config + 0x1C, width), (config + 0x20, 480),
                               (config + 0x7C, width), (config + 0x6C, 0x12340000),
                               (info + 4, context), (info + 8, fmt), (fmt + 4, 8),
                               (fmt + 0x40, has_aux), (fmt + 0x70, 1)):
            uc.mem_write(address, pack('<I', value))
        observed = []

        def before_binding(emu, _address, _size, _data):
            surface = emu.reg_read(UC_ARM_REG_R1)
            resource, = unpack('<I', emu.mem_read(surface + 8, 4))
            observed.append((emu.reg_read(UC_ARM_REG_R0),
                             unpack('<5I', emu.mem_read(resource, 20))))
            emu.emu_stop()

        hook = uc.hook_add(UC_HOOK_CODE, before_binding, begin=0x405778, end=0x405778)
        for reg, value in ((UC_ARM_REG_R0, 0), (UC_ARM_REG_R1, config), (UC_ARM_REG_R2, 0),
                           (UC_ARM_REG_R3, info), (UC_ARM_REG_SP, 0x700FFF00),
                           (UC_ARM_REG_LR, 0x70000000)):
            uc.reg_write(reg, value)
        uc.emu_start(0x455BF4, 0x70000000, count=1000)
        uc.hook_del(hook)
        expected = [(context, (width, 480, expected_stride, expected_bits, 0x12340000))]
        if observed != expected:
            raise RuntimeError(f'Firmware layer resource construction result mismatch: {observed!r}')
        print(f'Width {width}, auxiliary resource {has_aux} → row stride {expected_stride}, format field {expected_bits}')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('firmware', type=Path)
    parser.add_argument('elf', type=Path)
    args = parser.parse_args()
    if hashlib.sha256(args.firmware.read_bytes()).hexdigest() != FIRMWARE_SHA256:
        parser.error('Requires stock X-A3 2.22 firmware')
    if hashlib.sha256(args.elf.read_bytes()).hexdigest() != 'ca75a2e7cfdf5d21957deb9590aa6591434b8c93a8c962189daea2a89abd6fc9':
        parser.error('Requires the X-A3 2.22 main firmware ELF generated by the project scripts')
    verify_surface_constructor(args.elf)
    verify(args.elf)
