# /// script
# requires-python = ">=3.10"
# dependencies = ["pyelftools", "unicorn"]
# ///
"""Verify X-A3 2.22 shooting-menu title metrics and placement in an ARM emulator."""

import argparse
import hashlib
from math import isfinite
from pathlib import Path
from struct import pack, pack_into, unpack_from

from elftools.elf.elffile import ELFFile
from unicorn import UC_ARCH_ARM, UC_HOOK_CODE, UC_HOOK_MEM_READ, UC_MODE_ARM, Uc
from unicorn.arm_const import (
    UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0, UC_ARM_REG_R1,
    UC_ARM_REG_R2, UC_ARM_REG_R3, UC_ARM_REG_R4, UC_ARM_REG_R5, UC_ARM_REG_R6, UC_ARM_REG_R7,
    UC_ARM_REG_R8, UC_ARM_REG_R9, UC_ARM_REG_R10, UC_ARM_REG_SP,
)

from build_xa3_ipl_elf import FIRMWARE_SHA256
from inspect_xa3_firmware import inspect
from xa3_outline_svg import render_svg


ND1_BASE = 0x60000000
PRIMARY_FONT = 0x5F2AEC00
LANGUAGE_FONT = 0x5F33D400
RETURN = 0x70000000
STACK = 0x700FFF00
TITLE_DESCRIPTOR = 0x70011000
TEST_TEXT = 0x70012000
ARGUMENT_REGISTERS = (UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3)
OUTLINE_CASES = {
    "拍摄菜单": 1948,
    "我的拍摄菜单": 2896,
    "我的拍摄菜单" * 3: 8688,
}


def load_font(nd1, index, emulator, address):
    relative_sector, = unpack_from("<H", nd1, 0x804)
    length, start_sector = unpack_from("<II", nd1, 0x808 + index * 8)
    start = (relative_sector - 0x20 + start_sector) * 512
    font = nd1[start:start + length]
    if len(font) != length or not font.startswith(b"FDL Font"):
        raise ValueError(f"FDL font bank {index} invalid.")
    emulator.mem_write(address, font)
    return length


def measure(firmware, elf, outline_text=None, buffer_probe=False, native_buffer=False, identity_matrix=False, firmware_matrix=False, svg_dir=None, bound_surface=False, inspect_mask_backend=False, mask_resource=False):
    if hashlib.sha256(firmware).hexdigest() != FIRMWARE_SHA256:
        raise ValueError("Requires the verified X-A3 2.22 firmware FWUP0011.DAT.")
    _, section, *_ = inspect(firmware)
    nd1 = firmware[section[3]:section[4]]
    emulator = Uc(UC_ARCH_ARM, UC_MODE_ARM)
    for address, size in (
        (0, 0xDA0000), (0xC0D00000, 0x1100000), (0x30000000, 0x400000),
        (0x22000000, 0x10000), (0x5F2AE000, 0x200000), (ND1_BASE, 0x1000000),
        (RETURN, 0x100000), (0x71000000, 0x1000000),
    ):
        emulator.mem_map(address, size)
    for segment in elf.iter_sections():
        if segment["sh_flags"] & 2:
            emulator.mem_write(segment["sh_addr"], segment.data())
    emulator.mem_write(ND1_BASE, nd1)

    def call(entry, args=(), *, stack_args=(), end=RETURN):
        for register, value in zip(ARGUMENT_REGISTERS, (*args, 0, 0, 0, 0)):
            emulator.reg_write(register, value)
        emulator.reg_write(UC_ARM_REG_LR, RETURN)
        emulator.reg_write(UC_ARM_REG_SP, STACK)
        if stack_args:
            emulator.mem_write(STACK, pack(f"<{len(stack_args)}I", *stack_args))
        emulator.emu_start(entry, end, count=2_000_000)
        if emulator.reg_read(UC_ARM_REG_PC) != end:
            raise RuntimeError(f"Firmware routine 0x{entry:08X} did not reach the expected stop position.")
        return emulator.reg_read(UC_ARM_REG_R0)

    def return_value(value):
        emulator.reg_write(UC_ARM_REG_R0, value)
        emulator.reg_write(UC_ARM_REG_PC, emulator.reg_read(UC_ARM_REG_LR))

    heap = 0x71000000

    def allocate(uc, _address, _size, _data):
        nonlocal heap
        size = uc.reg_read(UC_ARM_REG_R0)
        if not 0 < size <= 0x72000000 - heap:
            raise RuntimeError("Simulated font bank heap space is insufficient.")
        return_value(heap)
        heap += (size + 0x3FF) & ~0x3FF

    emulator.hook_add(UC_HOOK_CODE, allocate, begin=0x400A08, end=0x400A08)

    def skip_service(_uc, _address, _size, _data):
        return_value(0)

    for address in (0x401C40, 0x3ECC44, 0x4C048, 0x3C41C):
        emulator.hook_add(UC_HOOK_CODE, skip_service, begin=address, end=address)
    if outline_text is not None:
        # Provide the logical surface size and skip the background color probe.
        emulator.mem_write(0xC140FFEC, pack("<2I", 720, 480))
        emulator.hook_add(UC_HOOK_CODE, skip_service, begin=0x400F58, end=0x400F58)
    primary_size = load_font(nd1, 0, emulator, PRIMARY_FONT)
    language_size = load_font(nd1, 3, emulator, LANGUAGE_FONT)
    config = 0x70010000
    emulator.mem_write(config, pack("<6I", config + 16, 2, 720, 480, 0xB6D8EC, 0xB6D909))
    if call(0x400D8C, (config,)) or call(
        0x400E34, (PRIMARY_FONT, primary_size, LANGUAGE_FONT), stack_args=(language_size,)
    ):
        raise RuntimeError("Firmware font bank initialization failed.")

    directory_base, = unpack_from("<H", nd1, 0x604)
    language_block = None
    for relative_start, sector_count in (
        unpack_from("<II", nd1, 0x608 + index * 8) for index in range(35)
    ):
        if not sector_count:
            break
        start = (directory_base - 0x20 + relative_start) * 512
        if b"LANG=CHS" in nd1[start + 512:start + 608]:
            language_block = ND1_BASE + start
            break
    if language_block is None:
        raise ValueError("ND1 is missing the Simplified Chinese language block.")
    language_id = call(0x25B28, (language_block + 512,))
    if language_id != 10 or emulator.mem_read(0xB66FDF + language_id, 1) != b"\x03":
        raise RuntimeError("Simplified Chinese language to FDL font bank mapping mismatch.")
    emulator.mem_write(0xC13271CD, bytes((language_id,)))
    call(0x25600, (language_block,))
    original = call(0x263C0, (0x013B,))
    if emulator.mem_read(original, 10) != "拍摄菜单\0".encode("utf-16le"):
        raise RuntimeError("Simplified Chinese original title does not match resource 0x013B.")

    title = bytearray(0x24)
    pack_into("<7H", title, 0, 142, 0, 0, 0, 355, 0xFFD0, 0x14)
    pack_into("<I", title, 0x14, 0x10000)
    pack_into("<I", title, 0x1C, 1)
    measurements = []

    def collect(uc, _address, _size, _data):
        stack = uc.reg_read(UC_ARM_REG_SP)
        font_size, = unpack_from("<H", uc.mem_read(stack + 0xB0, 2))
        width = uc.reg_read(UC_ARM_REG_R0) >> 16
        measurements.append((font_size, width))

    for address in (0x3CF70, 0x3CFB0):
        emulator.hook_add(UC_HOOK_CODE, collect, begin=address, end=address)

    glyph_attempts = []

    def observe_lookup(uc, _address, _size, _data):
        font, = unpack_from("<I", uc.mem_read(uc.reg_read(UC_ARM_REG_R0) + 8, 4))
        glyph_attempts.append((font, uc.reg_read(UC_ARM_REG_R1)))

    lookup_results = []

    def observe_result(uc, _address, _size, _data):
        lookup_results.append(uc.reg_read(UC_ARM_REG_R0))

    emulator.hook_add(UC_HOOK_CODE, observe_lookup, begin=0x470BA8, end=0x470BA8)
    emulator.hook_add(UC_HOOK_CODE, observe_result, begin=0x470A34, end=0x470A34)
    for label, expected in (
        ("拍摄菜单", [(30, 120)]),
        ("我的拍摄菜单", [(30, 180)]),
        ("我的拍摄菜单" * 3, [(30, 540), (19, 342)]),
        ("AA", [(30, 44)]),
        ("A士A", [(30, 74)]),
        ("A★A", [(30, 74)]),
        ("A😀A", [(30, 44)]),
    ):
        if outline_text is not None and outline_text != label:
            continue
        measurements.clear()
        glyph_attempts.clear()
        lookup_results.clear()
        emulator.mem_write(TITLE_DESCRIPTOR, bytes(title))
        emulator.mem_write(TEST_TEXT, (label + "\0").encode("utf-16le"))
        source = original if label == "拍摄菜单" else TEST_TEXT
        draw = call(0x3CCAC, (source, TITLE_DESCRIPTOR), end=0x401A10)
        if measurements != expected:
            raise RuntimeError(f"{label} has an abnormal width measurement: {measurements}")
        x, y, font_size, line_height = unpack_from("<4h", emulator.mem_read(draw + 0x18, 8))
        if (x, y, font_size, line_height) != (142, 6, expected[-1][0], 36):
            raise RuntimeError(f"{label} has abnormal drawing parameters: {(x, y, font_size, line_height)}")
        traces = dict(zip(glyph_attempts, lookup_results, strict=True))
        for character in "士★":
            if character in label:
                code = ord(character)
                if (traces.get((PRIMARY_FONT, code)) != 0xFFFFD8F0
                        or traces.get((LANGUAGE_FONT, code), 0xFFFFD8F0) == 0xFFFFD8F0):
                    raise RuntimeError(f"{character} has an abnormal font bank fallback result.")
        if "😀" in label:
            for code in (0xD83D, 0xDE00):
                if any(traces.get((font, code)) != 0xFFFFD8F0 for font in (PRIMARY_FONT, LANGUAGE_FONT)):
                    raise RuntimeError("Lookup result for the emoji character is abnormal.")
        results = " → ".join(f"Font size parameter {size}, width {width} pixels" for size, width in measurements)
        print(f"{label}  {results}, drawing origin ({x}, {y})")
        if outline_text is not None:
            verify_outlines(emulator, label, buffer_probe, native_buffer, identity_matrix, firmware_matrix, svg_dir, bound_surface, inspect_mask_backend, mask_resource)


def verify_outlines(emulator, label, buffer_probe, native_buffer, identity_matrix, firmware_matrix, svg_dir, bound_surface, inspect_mask_backend, mask_resource):
    matrix_enabled = identity_matrix or firmware_matrix
    # Resume with the original stack and live drawing descriptor.
    emulator.emu_start(0x401A10, 0x45A4F4, count=2_000_000)
    if emulator.reg_read(UC_ARM_REG_PC) != 0x45A4F4:
        raise RuntimeError("Did not reach the glyph drawing function.")
    text_units = emulator.reg_read(UC_ARM_REG_R2)
    stack = emulator.reg_read(UC_ARM_REG_SP)
    x, = unpack_from("<f", pack("<I", emulator.reg_read(UC_ARM_REG_R3)))
    y, = unpack_from("<f", emulator.mem_read(stack, 4))
    if (text_units, x, y) != (len(label), 142.0, 438.0):
        raise RuntimeError("Character count or graphics coordinates of the drawing call mismatch.")

    # The native font engine has generated its draw lists at this point.
    emulator.emu_start(0x45A4F4, 0x45A5E8, count=2_000_000)
    if emulator.reg_read(UC_ARM_REG_PC) != 0x45A5E8:
        raise RuntimeError("Did not reach the glyph buffer handoff point.")
    stack = emulator.reg_read(UC_ARM_REG_SP)
    descriptor, = unpack_from("<I", emulator.mem_read(stack + 0x18, 4))
    count, codes = unpack_from("<2I", emulator.mem_read(descriptor, 8))
    lengths, used_bytes, outlines = unpack_from("<3I", emulator.mem_read(descriptor + 0x18, 12))
    if count != len(label) or emulator.mem_read(codes, count * 2) != label.encode("utf-16le"):
        raise RuntimeError("Characters in the glyph buffer do not match the input.")
    sizes = unpack_from(f"<{count}I", emulator.mem_read(lengths, count * 4))
    if used_bytes != OUTLINE_CASES[label] or 2 * sum(sizes) != used_bytes:
        raise RuntimeError("Glyph outline data length mismatch.")
    data = emulator.mem_read(outlines, used_bytes)
    offset = 0
    for size in sizes:
        end = offset + size * 2
        if not any(data[offset:end]):
            raise RuntimeError("Title contains an empty glyph outline.")
        offset = end
    print(f"  Graphics coordinates ({x:g}, {y:g}), {count} glyphs all have outline data, totaling {used_bytes} bytes")
    saved_context = emulator.context_save()
    initial_stack = bytes(emulator.mem_read(0x700E0000, 0x20000))
    emulator.emu_start(0x45A5E8, 0x45A9E8, count=200_000)
    context, = unpack_from("<I", emulator.mem_read(0xC1281E30, 4))
    if (emulator.reg_read(UC_ARM_REG_PC) != 0x45A9E8
            or context != 0 or emulator.reg_read(UC_ARM_REG_R0) != 0xFFFFFF9B):
        raise RuntimeError("Uninitialized graphics context error branch did not match expectations.")
    print("  Graphics context is not yet initialized; firmware returns error -101")
    emulator.mem_write(0x700E0000, initial_stack)
    emulator.context_restore(saved_context)
    emulator.mem_write(0xC1281E30, pack("<I", 0x70030000))

    graphics_next = 0x70040000

    def allocate_graphics(uc, _address, _size, _data):
        nonlocal graphics_next
        size = uc.reg_read(UC_ARM_REG_R0)
        if not 0 < size <= 0x700FFF00 - graphics_next:
            raise RuntimeError("Simulated graphics allocation space insufficient.")
        uc.reg_write(UC_ARM_REG_R0, graphics_next)
        graphics_next += (size + 15) & ~15
        uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))

    emulator.hook_add(UC_HOOK_CODE, allocate_graphics, begin=0x1B0E94, end=0x1B0E94)
    if native_buffer and firmware_matrix:
        resume_context = emulator.context_save()
        emulator.reg_write(UC_ARM_REG_SP, STACK)
        emulator.reg_write(UC_ARM_REG_LR, RETURN)
        emulator.reg_write(UC_ARM_REG_R0, 0)
        emulator.emu_start(0x406718, RETURN, count=500_000)
        real_context = emulator.reg_read(UC_ARM_REG_R0)
        if emulator.reg_read(UC_ARM_REG_PC) != RETURN or not real_context:
            raise RuntimeError("Stock graphics context creation failed.")
        emulator.mem_write(0x700E0000, initial_stack)
        emulator.context_restore(resume_context)
        emulator.mem_write(0xC1281E30, pack("<I", real_context))
        print("  Firmware creates the graphics context and shared objects; memory allocation is provided by the emulator")
        saved_cpu = emulator.context_save()
        saved_test_stack = bytes(emulator.mem_read(0x700E0000, 0x20000))
        saved_flags = [bytes(emulator.mem_read(real_context + offset, 4))
                       for offset in (0x434, 0x458, 0x45C)]
        for expected in (1, 0):
            emulator.reg_write(UC_ARM_REG_R0, 0x1131)
            emulator.reg_write(UC_ARM_REG_R1, expected)
            emulator.reg_write(UC_ARM_REG_LR, RETURN)
            emulator.reg_write(UC_ARM_REG_SP, STACK)
            emulator.emu_start(0x405A18, RETURN, count=10_000)
            actual, = unpack_from("<I", emulator.mem_read(real_context + 0x434, 4))
            if emulator.reg_read(UC_ARM_REG_PC) != RETURN or actual != expected:
                raise RuntimeError("Firmware clipping state parameter comparison mismatch.")
        for offset, data in zip((0x434, 0x458, 0x45C), saved_flags):
            emulator.mem_write(real_context + offset, data)
        emulator.mem_write(0x700E0000, saved_test_stack)
        emulator.context_restore(saved_cpu)
    emulator.emu_start(0x45A5E8, 0x459D1C, count=200_000)
    if emulator.reg_read(UC_ARM_REG_PC) != 0x459D1C:
        raise RuntimeError("Did not reach contour processing entry after providing a simulated graphics context.")
    print("  With a simulated context and allocator provided, reached contour processing entry 0x00459D1C")
    emulator.emu_start(0x459D1C, 0x459D80, count=2_000_000)
    if emulator.reg_read(UC_ARM_REG_PC) != 0x459D80 or emulator.reg_read(UC_ARM_REG_R0) == 0:
        raise RuntimeError("Simulated environment did not create contour processing resources.")
    emulator.emu_start(0x459D80, 0x4597B4, count=2_000_000)
    if emulator.reg_read(UC_ARM_REG_PC) != 0x4597B4:
        raise RuntimeError("Did not reach the expected contour processing function.")
    print("  Firmware creates the contour processing resource and enters 0x004597B4")
    glyph_calls = []
    contour_calls = []
    path_objects = []

    def observe_contours(uc, address, _size, _data):
        if address == 0x4597B4:
            glyph_calls.append(address)
        elif address == 0x406018:
            contour_calls.append(uc.reg_read(UC_ARM_REG_R1))
        else:
            path_objects.append(uc.reg_read(UC_ARM_REG_R0))

    for address in (0x4597B4, 0x406018, 0x409114):
        emulator.hook_add(UC_HOOK_CODE, observe_contours, begin=address, end=address)
    emulator.emu_start(0x4597B4, 0x45A698, count=5_000_000)
    expected_calls = {"拍摄菜单": 43, "我的拍摄菜单": 61, "我的拍摄菜单" * 3: 183}
    if (emulator.reg_read(UC_ARM_REG_PC) != 0x45A698
            or len(glyph_calls) != count or len(contour_calls) != expected_calls[label]
            or emulator.reg_read(UC_ARM_REG_R0) != sum(sizes)):
        raise RuntimeError("Contour processing count or length mismatch.")
    print(f"  Processed {len(glyph_calls)} glyphs, submitted {len(contour_calls)} contour paths")
    if len(path_objects) != len(contour_calls) or len(set(path_objects)) != 1:
        raise RuntimeError("Graphics path object count abnormal.")
    path = path_objects[0]
    segment_count, coordinate_count = unpack_from("<2I", emulator.mem_read(path + 0x10, 8))
    coordinates, segments = unpack_from("<2I", emulator.mem_read(path + 0x1C, 8))
    expected = {"拍摄菜单": (286, 602), "我的拍摄菜单": (416, 910),
                "我的拍摄菜单" * 3: (1248, 2730)}
    if ((segment_count, coordinate_count) != expected[label]
            or not any(emulator.mem_read(segments, segment_count))
            or not any(emulator.mem_read(coordinates, coordinate_count * 4))):
        raise RuntimeError("Contour path object segment or coordinate data abnormal.")
    print(f"  Path object stores {segment_count} segments and {coordinate_count} coordinates")
    emulator.emu_start(0x45A698, 0x45A344, count=2_000_000)
    if emulator.reg_read(UC_ARM_REG_PC) != 0x45A344:
        raise RuntimeError("Did not reach the subsequent graphics processing function.")
    print("  Firmware continues by calling graphics processing function 0x0045A344")
    saved_context = emulator.context_save()
    saved_stack_address = emulator.reg_read(UC_ARM_REG_SP) - 0x1000
    saved_stack = bytes(emulator.mem_read(saved_stack_address, 0x70100000 - saved_stack_address))
    emulator.mem_write(0xC1281E2C, pack("<I", 0x70080000))
    emulator.reg_write(UC_ARM_REG_LR, RETURN)
    emulator.emu_start(0x404764, RETURN, count=50)
    mmio_base, command_base = unpack_from("<2I", emulator.mem_read(0xC1281E28, 8))
    if (emulator.reg_read(UC_ARM_REG_PC) != RETURN or mmio_base != 0x301D0000
            or command_base != 0):
        raise RuntimeError("Graphics register base initialization abnormal.")
    emulator.mem_write(mmio_base + 0x14, pack("<I", 0))
    emulator.reg_write(UC_ARM_REG_R0, 0x14)
    emulator.reg_write(UC_ARM_REG_R1, 0x800)
    emulator.reg_write(UC_ARM_REG_LR, RETURN)
    emulator.emu_start(0x405254, RETURN, count=50)
    if emulator.reg_read(UC_ARM_REG_PC) == RETURN:
        raise RuntimeError("Wait function returned unexpectedly with no graphics-ready status.")
    emulator.mem_write(mmio_base + 0x14, pack("<I", 0x800))
    emulator.reg_write(UC_ARM_REG_R0, 0x14)
    emulator.reg_write(UC_ARM_REG_R1, 0x800)
    emulator.reg_write(UC_ARM_REG_LR, RETURN)
    emulator.emu_start(0x405254, RETURN, count=50)
    if emulator.reg_read(UC_ARM_REG_PC) != RETURN:
        raise RuntimeError("Wait function did not return after graphics-ready status was provided.")
    emulator.mem_write(0xC14128F8, pack("<I", 0))
    emulator.reg_write(UC_ARM_REG_R0, 0x800)
    emulator.reg_write(UC_ARM_REG_LR, RETURN)
    emulator.emu_start(0x4045A4, RETURN, count=100)
    enabled, = unpack_from("<I", emulator.mem_read(0xC14128F8, 4))
    set_register, = unpack_from("<I", emulator.mem_read(mmio_base + 0x10, 4))
    mask_register, = unpack_from("<I", emulator.mem_read(mmio_base + 0x0C, 4))
    if (enabled, set_register, mask_register) != (0x800, 0x800, 0x800):
        raise RuntimeError("Graphics status mask set procedure abnormal.")
    emulator.reg_write(UC_ARM_REG_R0, 0x800)
    emulator.reg_write(UC_ARM_REG_LR, RETURN)
    emulator.emu_start(0x4045D4, RETURN, count=100)
    disabled, = unpack_from("<I", emulator.mem_read(0xC14128F8, 4))
    mask_register, = unpack_from("<I", emulator.mem_read(mmio_base + 0x0C, 4))
    if (disabled, mask_register) != (0, 0):
        raise RuntimeError("Graphics status mask clear procedure abnormal.")
    command_buffer = 0x700D0000
    for mode, expected in (
        (1, (0x4052B0, 0, 0, 0x12345678)),
        (2, (0x4052AC, 1, 0x12345678, 0)),
        (3, (0x4052C0, 1, 0x12345678, 0x12345678)),
    ):
        emulator.mem_write(command_buffer, pack("<I", 0))
        emulator.mem_write(mmio_base, pack("<I", 0))
        emulator.reg_write(UC_ARM_REG_R0, command_buffer)
        emulator.reg_write(UC_ARM_REG_R1, mode)
        emulator.reg_write(UC_ARM_REG_LR, RETURN)
        emulator.emu_start(0x4047C4, RETURN, count=100)
        handler, = unpack_from("<I", emulator.mem_read(0xC0DD0788, 4))
        emulator.reg_write(UC_ARM_REG_R0, 0x12345678)
        emulator.reg_write(UC_ARM_REG_LR, RETURN)
        emulator.emu_start(handler, RETURN, count=100)
        queued, = unpack_from("<I", emulator.mem_read(0xC1412908, 4))
        stored, = unpack_from("<I", emulator.mem_read(command_buffer, 4))
        register, = unpack_from("<I", emulator.mem_read(mmio_base, 4))
        if (handler, queued, stored, register) != expected:
            raise RuntimeError(f"Graphics command submission mode {mode} mismatch.")
    # Check the actual caller's flag gate while stubbing unrelated services.
    calls = []
    temporary_hooks = []

    def init_service(uc, address, _size, _data):
        calls.append(address)
        if address != 0x404764:
            uc.reg_write(UC_ARM_REG_R0, 0)
            uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))

    for address in (0x508F0C, 0x4047C4, 0x404764, 0x4047F0, 0x404744, 0x404D34):
        temporary_hooks.append(emulator.hook_add(UC_HOOK_CODE, init_service, begin=address, end=address))
    for flags in (0, 2):
        calls.clear()
        emulator.reg_write(UC_ARM_REG_R0, flags)
        emulator.reg_write(UC_ARM_REG_SP, STACK)
        emulator.reg_write(UC_ARM_REG_LR, RETURN)
        emulator.emu_start(0x404ABC, 0x404B10, count=1000)
        if (emulator.reg_read(UC_ARM_REG_PC) != 0x404B10
                or calls.count(0x404764) != 1 or calls.count(0x4047F0) != flags // 2):
            raise RuntimeError(f"Graphics initialization flag branch abnormal: {flags}, {calls!r}")
    for hook in temporary_hooks:
        emulator.hook_del(hook)
    wrapper_flags = []

    def observe_init_entry(uc, _address, _size, _data):
        wrapper_flags.append(uc.reg_read(UC_ARM_REG_R0))
        uc.emu_stop()

    wrapper_hook = emulator.hook_add(UC_HOOK_CODE, observe_init_entry, begin=0x404ABC, end=0x404ABC)
    emulator.reg_write(UC_ARM_REG_R0, 0xFFFFFFFF)
    emulator.emu_start(0x455E64, RETURN, count=10)
    emulator.hook_del(wrapper_hook)
    if wrapper_flags != [0]:
        raise RuntimeError(f"Graphics initialization wrapper entry flags mismatch: {wrapper_flags!r}")
    print("  Firmware wrapper entry 0x00455E64 passes flag 0; flag bit 2 is checked against device configuration")
    config = 0x700B0000
    override = RETURN + 0x100
    selected = []
    branch_hooks = []

    def selected_init(uc, address, _size, _data):
        selected.append(address)
        uc.reg_write(UC_ARM_REG_R0, 1)
        uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))

    for address in (0x455E64, 0x455BA0, override):
        branch_hooks.append(emulator.hook_add(UC_HOOK_CODE, selected_init, begin=address, end=address))
    for callback, expected_calls in ((0, [0x455E64, 0x455BA0]),
                                     (override, [override, 0x455BA0])):
        emulator.mem_write(config, bytes(0x40))
        emulator.mem_write(config + 0x24, pack("<I", callback))
        emulator.reg_write(UC_ARM_REG_R5, config)
        selected.clear()
        emulator.emu_start(0x454AE8, 0x454B24, count=100)
        if emulator.reg_read(UC_ARM_REG_PC) != 0x454B24 or selected != expected_calls:
            raise RuntimeError(f"Graphics initialization callback selection abnormal: {selected!r}")
    for hook in branch_hooks:
        emulator.hook_del(hook)
    print("  Firmware selects the default or custom initialization callback, then calls the subsequent default graphics initialization")
    init_state_address = 0xC1412F14
    init_state = bytes(emulator.mem_read(init_state_address, 0x40))
    requests = []
    fail_allocation = False

    def init_resource_service(uc, address, _size, _data):
        if address == 0x44B5EC:
            requests.append(tuple(uc.reg_read(reg) for reg in ARGUMENT_REGISTERS))
            value = 0xFFFFFFFF if fail_allocation else 0x10000 * len(requests)
        else:
            value = 0
        uc.reg_write(UC_ARM_REG_R0, value)
        uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))

    resource_hooks = [emulator.hook_add(UC_HOOK_CODE, init_resource_service, begin=a, end=a)
                      for a in (0x404744, 0x44B5EC)]
    old_resource_base = bytes(emulator.mem_read(0xC1281E2C, 4))
    emulator.mem_write(0xC1281E2C, pack("<I", 0x71E00000))
    uploads = []

    def observe_upload(uc, _address, _size, _data):
        offset, source, count = (uc.reg_read(reg) for reg in ARGUMENT_REGISTERS[:3])
        uploads.append((offset, bytes(uc.mem_read(source, count * 4))))

    upload_hook = emulator.hook_add(UC_HOOK_CODE, observe_upload, begin=0x451748, end=0x451748)
    for failure in (False, True):
        uploads.clear()
        fail_allocation = failure
        requests.clear()
        emulator.mem_write(init_state_address, init_state)
        emulator.reg_write(UC_ARM_REG_SP, STACK)
        emulator.reg_write(UC_ARM_REG_LR, RETURN)
        emulator.emu_start(0x44CC34, RETURN, count=2_000_000)
        expected_requests = [(12033, 1, 32, 32), (234, 1, 32, 32),
                             (723, 1, 32, 32), (603, 1, 32, 32)]
        if (emulator.reg_read(UC_ARM_REG_PC) != RETURN
                or emulator.reg_read(UC_ARM_REG_R0) != int(failure)
                or requests != (expected_requests[:1] if failure else expected_requests)):
            raise RuntimeError(f"Graphics resource initialization comparison abnormal: {failure}, {requests!r}")
        if not failure:
            values = [unpack_from("<I", emulator.mem_read(init_state_address + offset, 4))[0]
                      for offset in (0, 0x30, 0x2C, 0x28)]
            if values != [0x10000, 0x20000, 0x30000, 0x40000]:
                raise RuntimeError("Graphics resource initialization saved resources mismatch.")
            if len(uploads) != 4 or any(bytes(emulator.mem_read(0x71E00000 + offset, len(data))) != data
                                        for offset, data in uploads):
                raise RuntimeError("Stock firmware uploaded resource data mismatch.")
        elif uploads:
            raise RuntimeError("Upload executed unexpectedly after resource allocation failed.")
    emulator.hook_del(upload_hook)
    emulator.mem_write(0xC1281E2C, old_resource_base)
    for hook in resource_hooks:
        emulator.hook_del(hook)
    emulator.mem_write(init_state_address, init_state)
    print("  Firmware requests and uploads four sets of graphics resources; returns an error when the first allocation fails")
    # 0x451748 delegates to the original offset-based word-copy routine.
    old_base = bytes(emulator.mem_read(0xC1281E2C, 4))
    gpu_base, source, offset = 0x71E00000, 0x700C0000, 0x120
    words = pack("<3I", 0x12345678, 0xABCDEF01, 0x55AA33CC)
    emulator.mem_write(0xC1281E2C, pack("<I", gpu_base))
    emulator.mem_write(source, words)
    emulator.mem_write(gpu_base + offset - 4, bytes(20))
    for length in (0, 3):
        emulator.reg_write(UC_ARM_REG_R0, offset)
        emulator.reg_write(UC_ARM_REG_R1, source)
        emulator.reg_write(UC_ARM_REG_R2, length)
        emulator.reg_write(UC_ARM_REG_SP, STACK)
        emulator.reg_write(UC_ARM_REG_LR, RETURN)
        emulator.emu_start(0x451748, RETURN, count=500)
        actual = bytes(emulator.mem_read(gpu_base + offset - 4, 20))
        expected = bytes(4) + (words if length else bytes(12)) + bytes(4)
        if emulator.reg_read(UC_ARM_REG_PC) != RETURN or actual != expected:
            raise RuntimeError(f"Graphics resource relative-base copy abnormal: {length}")
    emulator.mem_write(0xC1281E2C, old_base)
    print("  Firmware resource upload copies 32-bit data at graphics base plus offset; zero length writes nothing")
    emulator.mem_write(saved_stack_address, saved_stack)
    emulator.context_restore(saved_context)
    print("  Stock graphics initialization sets the register base and clears the command buffer base")
    print("  Graphics register status wait and mask set/clear checks passed")
    print("  Stock command submission function matched in all three modes")
    # This synthetic all-ready state only explores the next software branch;
    # it does not model device completion or validate rendered pixels.
    emulator.mem_write(0xC1281E28, pack("<I", mmio_base))
    emulator.mem_write(mmio_base + 0x14, pack("<I", 0xFFFFFFFF))
    if buffer_probe:
        emulator.mem_write(0xC1281E2C, pack("<I", 0x71F00000))
    if native_buffer:
        emulator.mem_map(0x75000000, 0x1000000)
        emulator.mem_write(0xC1281E28, pack("<2I", 0x301D0000, 0x75000000))
        resume = emulator.context_save()
        stack_snapshot = bytes(emulator.mem_read(0x700E0000, 0x20000))

        def ready(uc, _address, _size, _data):
            uc.reg_write(UC_ARM_REG_R0, 0)
            uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))

        ready_hooks = [emulator.hook_add(UC_HOOK_CODE, ready, begin=a, end=a)
                       for a in (0x404744, 0x40470C)]
        emulator.reg_write(UC_ARM_REG_SP, STACK)
        emulator.reg_write(UC_ARM_REG_LR, RETURN)
        emulator.emu_start(0x4310A8, RETURN, count=8_000_000)
        if emulator.reg_read(UC_ARM_REG_PC) != RETURN or emulator.reg_read(UC_ARM_REG_R0) != 1:
            raise RuntimeError("Stock graphics rotation buffer initialization failed.")
        for hook in ready_hooks:
            emulator.hook_del(hook)
        emulator.mem_write(0x700E0000, stack_snapshot)
        emulator.context_restore(resume)
        if identity_matrix:
            emulator.mem_write(0x70030000, pack("<9f", 1, 0, 0, 0, 1, 0, 0, 0, 1))
        elif firmware_matrix:
            state = unpack_from("<2I", emulator.mem_read(real_context + 0x24, 8))
            if state != (5, 0x1400):
                raise RuntimeError(f"Stock context matrix state abnormal: {state!r}")
    if bound_surface:
        binder_context = emulator.context_save()
        binder_stack = bytes(emulator.mem_read(0x700E0000, 0x20000))
        if mask_resource:
            allocator_cpu = emulator.context_save()
            allocator_stack = bytes(emulator.mem_read(0x700E0000, 0x20000))

            def skip_display_sync(uc, _address, _size, _data):
                uc.reg_write(UC_ARM_REG_R0, 0)
                uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))

            sync_hook = emulator.hook_add(UC_HOOK_CODE, skip_display_sync,
                                          begin=0x455F44, end=0x455F44)
            for reg, value in zip(ARGUMENT_REGISTERS, (720, 480, 1, 5)):
                emulator.reg_write(reg, value)
            emulator.reg_write(UC_ARM_REG_LR, RETURN)
            emulator.reg_write(UC_ARM_REG_SP, STACK)
            emulator.emu_start(0x455AFC, RETURN, count=100_000)
            allocated_offset = emulator.reg_read(UC_ARM_REG_R0)
            emulator.hook_del(sync_hook)
            if (emulator.reg_read(UC_ARM_REG_PC) != RETURN or allocated_offset == 0xFFFFFFFF
                    or allocated_offset & 31 or allocated_offset + 46080 > 0x1000000):
                raise RuntimeError("Firmware mask resource allocation failed or exceeded simulated graphics memory.")
            emulator.mem_write(0x700E0000, allocator_stack)
            emulator.context_restore(allocator_cpu)
            config, info, format_info = 0x700B1000, 0x700B2000, 0x700B3000
            for address, value in ((config + 0x1C, 720), (config + 0x20, 480),
                                   (config + 0x7C, 720), (config + 0x6C, allocated_offset),
                                   (info + 4, real_context), (info + 8, format_info),
                                   (format_info + 4, 8), (format_info + 0x70, 1)):
                emulator.mem_write(address, pack("<I", value))
            # This is a synthetic device capacity, not a measured hardware value.
            emulator.mem_write(0x301D0060, pack("<I", 0x10000))
            binder_reads = []

            def guard_binder(uc, _access, address, size, _value, _data):
                binder_reads.append((uc.reg_read(UC_ARM_REG_PC), address, size))
                uc.emu_stop()

            binder_guard = emulator.hook_add(UC_HOOK_MEM_READ, guard_binder, begin=0, end=0xFFF)
            for reg, value in zip(ARGUMENT_REGISTERS, (0, config, 0, info)):
                emulator.reg_write(reg, value)
            emulator.reg_write(UC_ARM_REG_SP, STACK)
            emulator.reg_write(UC_ARM_REG_LR, RETURN)
            emulator.emu_start(0x455BF4, RETURN, count=2_000_000)
            emulator.hook_del(binder_guard)
            resource, = unpack_from("<I", emulator.mem_read(0xC1281EB8, 4))
            if (binder_reads or emulator.reg_read(UC_ARM_REG_PC) != RETURN
                    or emulator.reg_read(UC_ARM_REG_R0) != 1 or resource < 0xC0D00000
                    or unpack_from("<5I", emulator.mem_read(resource, 20)) != (720, 480, 96, 1, allocated_offset)):
                raise RuntimeError(f"Firmware layer creation or mask resource binding abnormal: {binder_reads!r}")
            print(f"  Firmware allocates and binds the mask resource: offset 0x{allocated_offset:X}, capacity 46080 bytes, row stride 96 bytes")
        else:
            surface, descriptor = 0x700B1000, 0x700B2000
            emulator.mem_write(real_context + 0x454, pack("<I", surface))
            emulator.mem_write(surface, pack("<I", descriptor))
            emulator.mem_write(surface + 8, pack("<I", 1))
            emulator.mem_write(descriptor, pack("<5I", 720, 480, 0, 0, 0))
            emulator.reg_write(UC_ARM_REG_R0, real_context)
            emulator.reg_write(UC_ARM_REG_SP, STACK)
            emulator.reg_write(UC_ARM_REG_LR, RETURN)
            emulator.emu_start(0x42F94C, 0x42FA60, count=1000)
            if emulator.reg_read(UC_ARM_REG_PC) != 0x42FA60:
                raise RuntimeError("Some bindings of the firmware test layer were not completed.")
        if (unpack_from("<I", emulator.mem_read(0xC1281E84, 4))[0] != real_context
                or unpack_from("<I", emulator.mem_read(0xC1281ED4, 4))[0] != 720
                or unpack_from("<I", emulator.mem_read(0xC1281EC4, 4))[0] != 480):
            raise RuntimeError("Firmware graphics target binding failed.")
        emulator.mem_write(0x700E0000, binder_stack)
        emulator.context_restore(binder_context)
    transform_example = []

    def observe_transform_in(uc, _address, _size, _data):
        if not transform_example:
            pointer = uc.reg_read(UC_ARM_REG_R1)
            matrix = unpack_from("<9f", uc.mem_read(uc.reg_read(UC_ARM_REG_R0), 36))
            original = unpack_from("<2f", uc.mem_read(pointer, 8))
            transform_example.append([pointer, matrix, original, None])

    def observe_transform_out(uc, _address, _size, _data):
        if transform_example and transform_example[0][3] is None:
            transform_example[0][3] = unpack_from("<2f", uc.mem_read(transform_example[0][0], 8))

    if native_buffer and matrix_enabled:
        transform_hooks = [emulator.hook_add(UC_HOOK_CODE, callback, begin=address, end=address)
                           for address, callback in ((0x409CA4, observe_transform_in),
                                                     (0x409D30, observe_transform_out))]
    graphics_rectangles = []
    translations = []
    masking_stages = []
    scissor_at_draw = []

    def observe_masking_stage(uc, address, _size, _data):
        parameter = uc.reg_read(UC_ARM_REG_R0)
        value = uc.reg_read(UC_ARM_REG_R1)
        masking, = unpack_from("<I", uc.mem_read(real_context + 0x430, 4))
        masking_stages.append((address, parameter, value, masking))
        if address == 0x40667C:
            scissor_at_draw.append(unpack_from("<I", uc.mem_read(real_context + 0x434, 4))[0])

    if native_buffer and firmware_matrix:
        masking_hooks = [emulator.hook_add(UC_HOOK_CODE, observe_masking_stage, begin=a, end=a)
                         for a in (0x405A18, 0x405CD4, 0x40667C)]
    missing_surfaces = []

    def skip_unbound_mask(uc, _address, _size, _data):
        target, = unpack_from("<I", uc.mem_read(0xC1281E84, 4))
        if target:
            raise RuntimeError("Graphics target is already bound; please recheck the simulated mask path.")
        missing_surfaces.append(target)
        uc.reg_write(UC_ARM_REG_R0, 0)
        uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))

    if native_buffer and not bound_surface:
        missing_surface_hook = emulator.hook_add(UC_HOOK_CODE, skip_unbound_mask,
                                                 begin=0x44AEA0, end=0x44AEA0)

    def observe_geometry(uc, address, _size, _data):
        if address == 0x405CD4:
            args = tuple(uc.reg_read(reg) for reg in ARGUMENT_REGISTERS)
            width, height = unpack_from("<2I", uc.mem_read(uc.reg_read(UC_ARM_REG_SP), 8))
            graphics_rectangles.append((*args, width, height))
        else:
            x, y = (unpack_from("<f", pack("<I", uc.reg_read(reg)))[0]
                    for reg in (UC_ARM_REG_R0, UC_ARM_REG_R1))
            translations.append((x, y))

    clipped_rectangles = []

    def skip_mask_backend(uc, address, _size, _data):
        if address in (0x41BF24, 0x41B600):
            clipped_rectangles.append(unpack_from("<4i", uc.mem_read(uc.reg_read(UC_ARM_REG_R0), 16)))
        uc.reg_write(UC_ARM_REG_R0, 0)
        uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))

    invalid_reads = []

    def stop_on_null_read(uc, _access, address, size, _value, _data):
        invalid_reads.append((uc.reg_read(UC_ARM_REG_PC), address, size))
        uc.emu_stop()

    if bound_surface and inspect_mask_backend:
        low_read_hook = emulator.hook_add(UC_HOOK_MEM_READ, stop_on_null_read, begin=0, end=0xFFF)
    elif bound_surface:
        backend_hooks = [emulator.hook_add(UC_HOOK_CODE, skip_mask_backend, begin=a, end=a)
                         for a in (0x4212F0, 0x41BF24, 0x41B600)]
    if native_buffer:
        geometry_hooks = [emulator.hook_add(UC_HOOK_CODE, observe_geometry, begin=address, end=address)
                          for address in (0x405CD4, 0x405CA4)]
    coordinate_copies = []

    def observe_coordinate_copy(uc, _address, _size, _data):
        destination = uc.reg_read(UC_ARM_REG_R0)
        source = uc.reg_read(UC_ARM_REG_R1)
        size = uc.reg_read(UC_ARM_REG_R2)
        if 0x70040000 <= destination < 0x700F0000 and size == coordinate_count * 4:
            coordinate_copies.append((source, bytes(uc.mem_read(source, size))))

    if native_buffer:
        copy_hook = emulator.hook_add(UC_HOOK_CODE, observe_coordinate_copy,
                                      begin=0x1AEEC8, end=0x1AEEC8)
    encoded_records = []

    def observe_encoded(uc, _address, _size, _data):
        fields = (uc.reg_read(reg) for reg in
                  (UC_ARM_REG_R10, UC_ARM_REG_R9, UC_ARM_REG_R6, UC_ARM_REG_R7))
        encoded_records.append(pack("<5I", 0x80000004, *fields))

    if native_buffer:
        encoded_hook = emulator.hook_add(UC_HOOK_CODE, observe_encoded,
                                         begin=0x43DD1C, end=0x43DD1C)
    reached = []
    pointer_inputs = []

    def observe_pointer(uc, _address, _size, _data):
        pointer_inputs.append((uc.reg_read(UC_ARM_REG_R0), uc.reg_read(UC_ARM_REG_R1)))

    emulator.hook_add(UC_HOOK_CODE, observe_pointer, begin=0x44BA64, end=0x44BA64)

    def observe_next(uc, address, _size, _data):
        reached.append((address, uc.reg_read(UC_ARM_REG_R0),
                        uc.reg_read(UC_ARM_REG_R2)))
        uc.emu_stop()

    stop_hook = emulator.hook_add(UC_HOOK_CODE, observe_next, begin=0x44BA9C, end=0x44BA9C)
    emulator.emu_start(0x45A344, RETURN, count=2_000_000)
    if inspect_mask_backend:
        if mask_resource and not invalid_reads and emulator.reg_read(UC_ARM_REG_PC) == 0x44BA9C:
            emulator.hook_del(stop_hook)
            emulator.emu_start(0x44BA9C, 0x45A7AC, count=5_000_000)
        emulator.hook_del(low_read_hook)
        actual_resource, = unpack_from("<I", emulator.mem_read(0xC1281EB8, 4))
        if mask_resource:
            if (invalid_reads or actual_resource != resource
                    or emulator.reg_read(UC_ARM_REG_PC) != 0x45A7AC
                    or emulator.reg_read(UC_ARM_REG_R0) != 0):
                raise RuntimeError(f"Test mask resource path abnormal: {invalid_reads!r}")
            print("  Firmware completes binding and runs the mask backend until the title function returns; no low-address reads observed")
        else:
            if invalid_reads != [(0x421424, 0xC, 4)] or actual_resource != 0:
                raise RuntimeError(f"Uninitialized reads of the mask backend changed: {invalid_reads!r}")
            print("  Mask resource pointer 0xC1281EB8 is zero; firmware stopped before reading at 0x00421424")
        return
    if native_buffer:
        emulator.hook_del(stop_hook)
        current, = unpack_from("<I", emulator.mem_read(0xC1281E74, 4))
        if len(reached) != 1 or reached[0][2] != 12 or not current <= reached[0][1] < current + 8192:
            raise RuntimeError(f"Stock rotation buffer write address abnormal: {reached!r}")
        captures = []

        def observe_chunks(uc, _address, _size, _data):
            captures.append(uc.reg_read(UC_ARM_REG_R0))
            if len(captures) == 8:
                uc.emu_stop()

        chunks_hook = emulator.hook_add(UC_HOOK_CODE, observe_chunks, begin=0x44BA9C, end=0x44BA9C)
        emulator.emu_start(0x44BA9C, RETURN, count=1_000_000)
        emulator.hook_del(chunks_hook)
        if (len(captures) != 8 or captures[0] != reached[0][1]
                or any(b - a != 16 for a, b in zip(captures, captures[1:]))
                or captures[-1] + 12 > current + 8192):
            raise RuntimeError(f"Consecutive writes in the rotation slot abnormal: {captures!r}")
        submissions = []
        captured_buffers = []
        path_uploads = []

        def observe_path_upload(uc, _address, _size, _data):
            if uc.reg_read(UC_ARM_REG_LR) != 0x43EAC0:
                return
            offset, source, count = (uc.reg_read(reg) for reg in ARGUMENT_REGISTERS[:3])
            upload_context = uc.reg_read(UC_ARM_REG_R4)
            saved_source, = unpack_from("<I", uc.mem_read(upload_context + 0x20, 4))
            saved_count, = unpack_from("<I", uc.mem_read(upload_context + 0x58, 4))
            if (source, count) != (saved_source, saved_count) or count > 4096:
                raise RuntimeError("Graphics upload structure parameters mismatch.")
            path_uploads.append((offset, bytes(uc.mem_read(source, count * 4))))

        path_hook = emulator.hook_add(UC_HOOK_CODE, observe_path_upload,
                                      begin=0x451748, end=0x451748)

        def observe_registers(uc, _address, _size, _data):
            register = uc.reg_read(UC_ARM_REG_R0)
            value = uc.reg_read(UC_ARM_REG_R1)
            if register in (0x50, 0x54):
                submissions.append((register, value))
                if register == 0x54:
                    if len(submissions) < 2 or submissions[-2][0] != 0x50 or value >> 30 != 1:
                        raise RuntimeError("Graphics buffer submission format abnormal.")
                    offset = submissions[-2][1]
                    count = (value & 0x3FFFFFFF) + 1
                    if offset >= 0x1000000 or count > (0x1000000 - offset) // 4:
                        raise RuntimeError("Graphics buffer submission exceeded simulated memory.")
                    captured_buffers.append((offset, bytes(uc.mem_read(0x75000000 + offset, count * 4)),
                                             uc.reg_read(UC_ARM_REG_LR), uc.reg_read(UC_ARM_REG_R8)))

        submit_hook = emulator.hook_add(UC_HOOK_CODE, observe_registers,
                                        begin=0x40470C, end=0x40470C)
        emulator.emu_start(0x44BA9C, 0x45A7AC, count=5_000_000)
        emulator.hook_del(submit_hook)
        emulator.hook_del(path_hook)
        emulator.hook_del(encoded_hook)
        emulator.hook_del(copy_hook)
        for hook in geometry_hooks:
            emulator.hook_del(hook)
        if firmware_matrix:
            for hook in masking_hooks:
                emulator.hook_del(hook)
            if (len(masking_stages) != 5
                    or masking_stages[:4] != [(0x405A18, 0x1100, 0x1400, 0),
                                              (0x405A18, 0x1130, 1, 0),
                                              (0x405CD4, 0, 0x1501, 1),
                                              (0x405A18, 0x1130, 0, 1)]
                    or masking_stages[4][0] != 0x40667C
                    or masking_stages[4][2:] != (2, 0)
                    or scissor_at_draw != [0]):
                raise RuntimeError(f"Title drawing mask state sequence abnormal: {masking_stages!r}")
            print("  Mask state is 1 during rectangle operations; both mask and rectangle clipping states are 0 during glyph path submission")
        if bound_surface:
            for hook in backend_hooks:
                emulator.hook_del(hook)
        else:
            emulator.hook_del(missing_surface_hook)
            if missing_surfaces != [0]:
                raise RuntimeError(f"Call count with no bound mask target abnormal: {missing_surfaces!r}")
            print("  Graphics target is unbound, the mask device call was substituted, and no actual clipping was performed")
        mask_width = {"拍摄菜单": 122, "我的拍摄菜单": 182, "我的拍摄菜单" * 3: 344}[label]
        if (graphics_rectangles != [(0, 0x1501, 142, 438, mask_width, 38)]
                or translations != [(71.0, 219.0), (-71.0, -219.0)]
                or 142 + mask_width > 720 or 438 + 38 > 480):
            raise RuntimeError(f"Title graphics area or translation mismatch: {graphics_rectangles!r}, {translations!r}")
        print(f"  Firmware specifies rectangle (142, 438, {mask_width}, 38), within the simulated 720×480 range")
        if bound_surface:
            expected_rectangle = (142, 142 + mask_width - 1, 438, 475)
            if clipped_rectangles != [expected_rectangle]:
                raise RuntimeError(f"Simulated target clipping result abnormal: {clipped_rectangles!r}")
            print(f"  Firmware clipped area {expected_rectangle}; mask backend drawing was substituted")
        if matrix_enabled:
            for hook in transform_hooks:
                emulator.hook_del(hook)
            if not transform_example or transform_example[0][3] is None:
                raise RuntimeError("No coordinate transformation observed.")
            _, matrix, original, transformed = transform_example[0]
            if (matrix != (1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 71.0, 219.0, 1.0)
                    or any(abs(transformed[i] - original[i] - matrix[6 + i]) > 0.0001 for i in (0, 1))):
                raise RuntimeError(f"Simulated matrix coordinate transformation mismatch: {transform_example!r}")
        if emulator.reg_read(UC_ARM_REG_PC) != 0x45A7AC or emulator.reg_read(UC_ARM_REG_R0) != 0:
            raise RuntimeError("The title graphics function did not return normally under the manual-ready condition.")
        expected_fields = ({"拍摄菜单": 1334, "我的拍摄菜单": 1978, "我的拍摄菜单" * 3: 5928}
                           if matrix_enabled else
                           {"拍摄菜单": 216, "我的拍摄菜单": 306, "我的拍摄菜单" * 3: 916})
        expected_length_field = expected_fields[label]
        if (len(submissions) != 10
                or [register for register, _ in submissions] != [0x50, 0x54] * 5
                or any(not 0x800000 <= value < 0x1000000 for register, value in submissions if register == 0x50)
                or submissions[7][1] != 0x40000000 | expected_length_field):
            raise RuntimeError(f"Graphics buffer submission record abnormal: {submissions!r}")
        expected_counts = (158, 8, 188 if bound_surface else 134, expected_length_field + 1, 8)
        if (tuple(len(data) // 4 for _, data, _, _ in captured_buffers) != expected_counts
                or any(not any(data) for _, data, _, _ in captured_buffers)
                or captured_buffers[3][2:] != (0x4495E4, expected_length_field + 1)):
            raise RuntimeError("Graphics submission buffer length or firmware count mismatch.")
        matching = [(offset, data) for offset, data in path_uploads
                    if offset == captured_buffers[3][0]]
        if (len(matching) != 1 or not captured_buffers[3][1].startswith(matching[0][1])
                or (not matrix_enabled and matching[0][1] != captured_buffers[3][1])):
            raise RuntimeError("Graphics upload data is inconsistent with submission 4.")
        uploaded = captured_buffers[3][1]
        if len(encoded_records) != len(contour_calls):
            raise RuntimeError("Firmware encoded record count does not match contour path calls.")
        if not matrix_enabled and uploaded[8:] != b"".join(encoded_records):
            raise RuntimeError("Firmware encoded records are inconsistent with title graphics submission data.")
        if (len(coordinate_copies) != 1 or coordinate_copies[0][0] == coordinates
                or bool(any(coordinate_copies[0][1])) != matrix_enabled):
            raise RuntimeError("Coordinate buffer copy result does not match the matrix comparison.")
        if matrix_enabled:
            values = unpack_from(f"<{coordinate_count}f", coordinate_copies[0][1])
            if coordinate_count % 2 or not all(isfinite(value) for value in values):
                raise RuntimeError("Coordinates contain invalid floats or are unpaired.")
            bounds = (min(values[::2]), max(values[::2]), min(values[1::2]), max(values[1::2]))
            expected_bounds = {"拍摄菜单": (72.2890625, 188.890625, 220.40625, 253.59375),
                               "我的拍摄菜单": (72.5234375, 248.890625, 220.40625, 253.59375),
                               "我的拍摄菜单" * 3: (71.96484375, 411.6640625, 220.40625, 253.59375)}[label]
            if any(abs(actual - expected) > 0.0001 for actual, expected in zip(bounds, expected_bounds)):
                raise RuntimeError(f"Transformed coordinate range mismatch: {bounds!r}")
            coordinate_pairs = {coordinate_copies[0][1][i:i + 8]
                                for i in range(0, len(coordinate_copies[0][1]), 8)}
            if any(record[4:12] != record[12:20] or record[4:12] not in coordinate_pairs
                   for record in encoded_records):
                raise RuntimeError("Graphics records do not correspond to transformed coordinates.")
            print(f"  Transformed coordinate range: horizontal {bounds[0]:.3f}–{bounds[1]:.3f}, vertical {bounds[2]:.3f}–{bounds[3]:.3f}; not yet converted to screen pixels")
            print(f"  {len(encoded_records)} records have identical field pairs, all found in transformed coordinates")
            if svg_dir is not None:
                names = {"拍摄菜单": "original.svg", "我的拍摄菜单": "custom.svg",
                         "我的拍摄菜单" * 3: "long.svg"}
                svg_dir.mkdir(parents=True, exist_ok=True)
                output = svg_dir / names[label]
                output.write_text(render_svg(bytes(emulator.mem_read(segments, segment_count)),
                                             coordinate_copies[0][1]), encoding="utf-8")
                print(f"  Generated software outline preview: {output}")
        zero_fields = sum(not any(record[4:]) for record in encoded_records)
        if zero_fields != (0 if matrix_enabled else len(encoded_records)):
            raise RuntimeError(f"Record fields in the simulated context changed: {zero_fields}/{len(encoded_records)} records all zero")
        digest = hashlib.sha256(uploaded).hexdigest()[:12]
        print(f"  Coordinates nonzero={matrix_enabled}, {len(encoded_records)} records, {zero_fields} records have all-zero data fields; submission digest {digest}")
        return
    base = 0x71F00000 if buffer_probe else 0
    if pointer_inputs != [(0, base)] or reached != [(0x44BA9C, base + 4, 12)]:
        raise RuntimeError(f"Graphics copy parameters in the simulated context changed: {pointer_inputs!r}, {reached!r}")
    if buffer_probe:
        emulator.hook_del(stop_hook)
        source = emulator.reg_read(UC_ARM_REG_R1)
        payload = bytes(emulator.mem_read(source, 12))
        emulator.emu_start(0x44BA9C, 0x44BAA0, count=1000)
        if (emulator.reg_read(UC_ARM_REG_PC) != 0x44BAA0
                or bytes(emulator.mem_read(base + 4, 12)) != payload):
            raise RuntimeError("Firmware copy operations on the simulated buffer are inconsistent.")
        print("  After injecting the simulated buffer, the first 12 bytes copied by firmware match the source; actual device meaning is unconfirmed")
        limits = []

        def observe_limit(uc, _address, _size, _data):
            limits.append((uc.reg_read(UC_ARM_REG_R0), uc.reg_read(UC_ARM_REG_R1)))
            uc.emu_stop()

        emulator.hook_add(UC_HOOK_CODE, observe_limit, begin=0x44B988, end=0x44B988)
        emulator.emu_start(0x44BAA0, RETURN, count=500_000)
        if limits != [(8, 0)]:
            raise RuntimeError(f"Simulated command buffer capacity check changed: {limits!r}")
        print("  Next capacity check is 8 vs 0; buffer capacity not yet initialized")
    else:
        print("  Buffer base and rotation table offset are both 0; firmware is about to copy 12 bytes to 0x00000004, stopped before the write")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("firmware", type=Path)
    parser.add_argument("elf", type=Path)
    parser.add_argument("--outlines", action="store_true", help="Check the glyph outline buffers of all three titles one by one")
    parser.add_argument("--buffer-probe", action="store_true", help="Provide a manual graphics buffer and verify the first copy")
    parser.add_argument("--native-buffer", action="store_true", help="Run stock rotation buffer initialization and trace subsequent writes")
    parser.add_argument("--identity-matrix", action="store_true", help="Use a manual identity matrix to compare against the zero matrix")
    parser.add_argument("--firmware-matrix", "--firmware-context", dest="firmware_matrix", action="store_true", help="Create the graphics context with firmware and initialize the matrix")
    parser.add_argument("--svg-dir", type=Path, help="Output software-reconstructed outline SVG files")
    parser.add_argument("--bound-surface", action="store_true", help="Bind a manual layer and verify firmware clipping")
    parser.add_argument("--inspect-mask-backend", action="store_true", help="Diagnose uninitialized resources of the mask backend")
    parser.add_argument("--mask-resource", action="store_true", help="Provide a manual mask resource descriptor during diagnostics")
    arguments = parser.parse_args()
    if arguments.mask_resource and not arguments.inspect_mask_backend:
        parser.error("--mask-resource requires --inspect-mask-backend")
    if arguments.inspect_mask_backend and not arguments.bound_surface:
        parser.error("--inspect-mask-backend requires --bound-surface")
    if arguments.bound_surface and not (arguments.native_buffer and arguments.firmware_matrix):
        parser.error("--bound-surface requires --native-buffer --firmware-context")
    if arguments.svg_dir and not (arguments.native_buffer and (arguments.identity_matrix or arguments.firmware_matrix)):
        parser.error("--svg-dir requires --native-buffer and a matrix comparison")
    if arguments.identity_matrix and arguments.firmware_matrix:
        parser.error("The two matrix comparisons cannot be used together")
    if (arguments.identity_matrix or arguments.firmware_matrix) and not arguments.native_buffer:
        parser.error("Matrix comparison requires --native-buffer")
    if arguments.buffer_probe and arguments.native_buffer:
        parser.error("--buffer-probe and --native-buffer cannot be used together")
    if (arguments.buffer_probe or arguments.native_buffer) and not arguments.outlines:
        parser.error("Buffer verification requires --outlines")
    firmware = arguments.firmware.read_bytes()
    with arguments.elf.open("rb") as file:
        elf = ELFFile(file)
        if arguments.outlines:
            for title in OUTLINE_CASES:
                measure(firmware, elf, outline_text=title, buffer_probe=arguments.buffer_probe,
                        native_buffer=arguments.native_buffer, identity_matrix=arguments.identity_matrix,
                        firmware_matrix=arguments.firmware_matrix, svg_dir=arguments.svg_dir,
                        bound_surface=arguments.bound_surface, inspect_mask_backend=arguments.inspect_mask_backend,
                        mask_resource=arguments.mask_resource)
        else:
            measure(firmware, elf)
