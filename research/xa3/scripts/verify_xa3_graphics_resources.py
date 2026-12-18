# /// script
# requires-python = ">=3.10"
# dependencies = ["pyelftools", "unicorn"]
# ///
"""Exercise the X-A3 firmware graphics resource allocator in isolation."""

import argparse
import hashlib
from pathlib import Path
from struct import pack, unpack

from elftools.elf.elffile import ELFFile
from unicorn import UC_ARCH_ARM, UC_HOOK_CODE, UC_MODE_ARM, Uc
from unicorn.arm_const import UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3, UC_ARM_REG_SP

from build_xa3_ipl_elf import FIRMWARE_SHA256

BASE = 0x75000000
END = 0x70000000
EXPECTED = [(0x800000, 48132), (0x80BC20, 936), (0x80BFE0, 2892), (0x80CB40, 2412)]


def run(elf_path, fail_metadata=False, full_init=False):
    uc = Uc(UC_ARCH_ARM, UC_MODE_ARM)
    for address, length in ((0, 0xDA0000), (0xC0D00000, 0x1100000),
                            (0x70000000, 0x100000), (0x30000000, 0x400000), (BASE, 0x1000000)):
        uc.mem_map(address, length)
    with elf_path.open('rb') as source:
        for section in ELFFile(source).iter_sections():
            if section['sh_flags'] & 2:
                uc.mem_write(section['sh_addr'], section.data())
    uc.mem_write(0xC1281E28, pack('<II', 0x301D0000, BASE))
    heap = 0x70020000
    allocations = []
    uploads = []

    def metadata(emu, _address, _size, _data):
        nonlocal heap
        size = emu.reg_read(UC_ARM_REG_R0)
        result = 0 if fail_metadata else heap
        heap += (size + 15) & ~15
        if heap >= 0x700E0000:
            raise RuntimeError('Simulated metadata space insufficient')
        emu.reg_write(UC_ARM_REG_R0, result)
        emu.reg_write(UC_ARM_REG_PC, emu.reg_read(UC_ARM_REG_LR))

    def ready(emu, _address, _size, _data):
        emu.reg_write(UC_ARM_REG_R0, 0)
        emu.reg_write(UC_ARM_REG_PC, emu.reg_read(UC_ARM_REG_LR))

    def observe(emu, address, _size, _data):
        if address == 0x45605C:
            allocations.append((emu.reg_read(UC_ARM_REG_R0), emu.reg_read(UC_ARM_REG_R1)))
        else:
            offset = emu.reg_read(UC_ARM_REG_R0)
            source = emu.reg_read(UC_ARM_REG_R1)
            count = emu.reg_read(UC_ARM_REG_R2)
            if offset > 0x1000000 or count > (0x1000000 - offset) // 4:
                raise RuntimeError('Resource copy exceeded simulated graphics memory')
            uploads.append((offset, bytes(emu.mem_read(source, count * 4))))

    for address, hook in ((0x1B0E94, metadata), (0x404744, ready),
                          (0x40470C, ready), (0x45605C, observe), (0x451748, observe)):
        uc.hook_add(UC_HOOK_CODE, hook, begin=address, end=address)
    uc.reg_write(UC_ARM_REG_SP, 0x700FFF00)
    uc.reg_write(UC_ARM_REG_LR, END)
    uc.emu_start(0x4310A8 if full_init else 0x44CC34, END, count=8_000_000)
    if uc.reg_read(UC_ARM_REG_PC) != END:
        raise RuntimeError('Graphics initialization did not return within the instruction limit')
    result = uc.reg_read(UC_ARM_REG_R0)
    if fail_metadata:
        if result != (0 if full_init else 1) or uploads or allocations != [(48132, 32)]:
            raise RuntimeError('Metadata allocation failure branch is abnormal')
        print('Metadata allocation failure: firmware stopped and returned 1, no resource upload')
        return
    expected_allocations = [(length, 32) for _, length in EXPECTED]
    if full_init:
        expected_allocations += [(8192, 32)] * 11
    if result != int(full_init) or allocations != expected_allocations:
        raise RuntimeError(f'Resource allocation result abnormal: {result}, {allocations}')
    if [(offset, len(data)) for offset, data in uploads] != EXPECTED:
        raise RuntimeError('Resource offset or length abnormal')
    for offset, data in uploads:
        if bytes(uc.mem_read(BASE + offset, len(data))) != data:
            raise RuntimeError(f'Resource copy mismatch at 0x{offset:X}')
        print(f'Offset 0x{offset:08X}, {len(data)} bytes; firmware copy matches')
    if full_init:
        slots = unpack('<11I', uc.mem_read(0xC1281E48, 44))
        expected_slots = tuple(0x80D4C0 + i * 0x2000 for i in range(11))
        capacity, = unpack('<I', uc.mem_read(0xC1281E38, 4))
        current, = unpack('<I', uc.mem_read(0xC1281E74, 4))
        if slots != expected_slots or capacity != 0x800 or current != BASE + slots[0]:
            raise RuntimeError('Rotation buffer initialization abnormal')
        print(f'11 rotation slots: first offset 0x{slots[0]:X}, 8192 bytes per slot; capacity 0x{capacity:X} glyphs')


def verify_mask_allocation(elf_path):
    uc = Uc(UC_ARCH_ARM, UC_MODE_ARM)
    for address, size in ((0, 0xDA0000), (0xC0D00000, 0x1100000), (0x70000000, 0x100000)):
        uc.mem_map(address, size)
    with elf_path.open('rb') as source:
        for section in ELFFile(source).iter_sections():
            if section['sh_flags'] & 2:
                uc.mem_write(section['sh_addr'], section.data())
    heap = 0x70020000
    requests = []

    def service(emu, address, _size, _data):
        nonlocal heap
        if address == 0x45605C:
            requests.append((emu.reg_read(UC_ARM_REG_R0), emu.reg_read(UC_ARM_REG_R1)))
            return
        if address == 0x1B0E94:
            size = emu.reg_read(UC_ARM_REG_R0)
            value = heap
            heap += (size + 15) & ~15
            if heap >= 0x700E0000:
                raise RuntimeError('Simulated allocator metadata space insufficient')
        else:
            value = 0  # Display synchronization is outside this isolated test.
        emu.reg_write(UC_ARM_REG_R0, value)
        emu.reg_write(UC_ARM_REG_PC, emu.reg_read(UC_ARM_REG_LR))

    for address in (0x1B0E94, 0x455F44, 0x45605C):
        uc.hook_add(UC_HOOK_CODE, service, begin=address, end=address)
    cases = ((720, 1, 96, 46080), (721, 1, 96, 46080),
             (769, 1, 104, 53760), (720, 4, 360, 176640))
    previous_end = 0
    for width, bits, row_bytes, expected_size in cases:
        requests.clear()
        for reg, value in ((UC_ARM_REG_R0, width), (UC_ARM_REG_R1, 480),
                           (UC_ARM_REG_R2, bits), (UC_ARM_REG_R3, 5),
                           (UC_ARM_REG_SP, 0x700FFF00), (UC_ARM_REG_LR, END)):
            uc.reg_write(reg, value)
        uc.emu_start(0x455AFC, END, count=20_000)
        offset = uc.reg_read(UC_ARM_REG_R0)
        if (uc.reg_read(UC_ARM_REG_PC) != END or requests != [(expected_size, 32)]
                or offset & 31 or offset < previous_end or expected_size < row_bytes * 480):
            raise RuntimeError(f'Mask allocation or capacity mismatch: {width}, {bits}, {requests!r}')
        previous_end = offset + expected_size
        print(f'Width {width}, format parameter {bits}: firmware allocated {expected_size} bytes; row stride requires {row_bytes * 480} bytes')


def verify_context(elf_path):
    uc = Uc(UC_ARCH_ARM, UC_MODE_ARM)
    for address, size in ((0, 0xDA0000), (0xC0D00000, 0x1100000), (0x70000000, 0x100000)):
        uc.mem_map(address, size)
    with elf_path.open('rb') as source:
        for section in ELFFile(source).iter_sections():
            if section['sh_flags'] & 2:
                uc.mem_write(section['sh_addr'], section.data())
    uc.mem_write(0x70060460, pack('<I', 0x70070000))

    def service(emu, address, _size, _data):
        emu.reg_write(UC_ARM_REG_R0, 0x70020000 if address == 0x1B0E94 else 0)
        emu.reg_write(UC_ARM_REG_PC, emu.reg_read(UC_ARM_REG_LR))

    for address in (0x1B0E94, 0x40ABC0):
        uc.hook_add(UC_HOOK_CODE, service, begin=address, end=address)
    uc.reg_write(UC_ARM_REG_R0, 0x70060000)
    uc.reg_write(UC_ARM_REG_SP, 0x700FFF00)
    uc.reg_write(UC_ARM_REG_LR, END)
    uc.emu_start(0x406718, END, count=200_000)
    context = uc.reg_read(UC_ARM_REG_R0)
    if uc.reg_read(UC_ARM_REG_PC) != END or context != 0x70020000:
        raise RuntimeError('Simulated graphics context creation failed')
    matrices = [unpack('<2I', uc.mem_read(context + offset + 0x24, 8))
                for offset in (0, 0x2C, 0x58, 0x84)]
    shared, = unpack('<I', uc.mem_read(context + 0x460, 4))
    if matrices != [(5, 0x1400 + i) for i in range(4)] or shared != 0x70070000:
        raise RuntimeError(f'Firmware context matrix state abnormal: {matrices!r}')
    print('Stock context creation function sets four matrix states and inherits the test shared object')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('firmware', type=Path)
    parser.add_argument('elf', type=Path)
    args = parser.parse_args()
    if hashlib.sha256(args.firmware.read_bytes()).hexdigest() != FIRMWARE_SHA256:
        parser.error('Requires stock X-A3 2.22 firmware')
    if hashlib.sha256(args.elf.read_bytes()).hexdigest() != 'ca75a2e7cfdf5d21957deb9590aa6591434b8c93a8c962189daea2a89abd6fc9':
        parser.error('Requires the X-A3 2.22 main firmware ELF generated by the project scripts')
    run(args.elf)
    run(args.elf, fail_metadata=True)
    run(args.elf, full_init=True)
    verify_context(args.elf)
    verify_mask_allocation(args.elf)
