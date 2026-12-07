#!/usr/bin/env python3
"""Run the three patched decisions of the X10 2.01 firmware in an ARM emulator.

This executes the real firmware code (stock and patched RAM images) for the
three routines the patch touches and prints what each decides, then runs the
updater's own checksum routine over the official and the patched update file.
It proves the patch logic and the checksum. It proves nothing about the sensor,
the lens, the hardware decompressor or the flash-writing part of the updater.

    python3 -I x10emu.py STOCK_FPUPDATE.DAT

Needs: pip install unicorn
"""
from __future__ import annotations

import struct
import sys
from pathlib import Path

from unicorn import UC_ARCH_ARM, UC_HOOK_CODE, UC_HOOK_MEM_UNMAPPED, UC_MODE_ARM, Uc, UcError
from unicorn.arm_const import (UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2,
                               UC_ARM_REG_SP)

sys.path.insert(0, str(Path(__file__).resolve().parent))
import x10fw  # noqa: E402
import x10patch  # noqa: E402

CONFIG = 0x40A98720          # RAM mirror of the configuration bytes: get_param(i) = byte [CONFIG + i]
DEFAULTS_FLASH = 0x88000     # factory defaults for the first 0xF000 configuration bytes, inside the update
ADJUST_FLAG = 0x007C12A0     # factory adjustment mode flag (sub_0069E480 returns it)
CTX = 0x014F9F88             # image-device capture context
REQ_KIND, EFF_KIND, DARK, RECTYPE = CTX + 0xC8, CTX + 0x160, CTX + 0x164, CTX + 0x7C
STACK, SCRATCH, RET = 0x50000000, 0x50100000, 0x50200000


class Machine:
    def __init__(self, image: bytes, defaults: bytes):
        self.image, self.defaults = image, defaults

    def fresh(self) -> Uc:
        mu = Uc(UC_ARCH_ARM, UC_MODE_ARM)
        mu.mem_map(0, 0x1800000)
        mu.mem_write(0, bytes(self.image))
        mu.mem_map(0x40A98000, 0x20000)
        mu.mem_write(CONFIG, self.defaults)
        for base in (STACK - 0x10000, SCRATCH, RET):
            mu.mem_map(base, 0x10000)
        mu.reg_write(UC_ARM_REG_SP, STACK - 0x100)
        mu.reg_write(UC_ARM_REG_LR, RET)
        self.bad = []
        mu.hook_add(UC_HOOK_MEM_UNMAPPED, lambda u, a, addr, size, val, d: self.bad.append(addr) or False)
        return mu

    @staticmethod
    def w32(mu, addr, val):
        mu.mem_write(addr, struct.pack("<I", val & 0xFFFFFFFF))

    @staticmethod
    def r32(mu, addr):
        return struct.unpack("<I", mu.mem_read(addr, 4))[0]

    def run(self, mu, start, stop, limit=200000):
        try:
            mu.emu_start(start, stop, count=limit)       # limit 0 = no instruction limit
        except UcError as exc:
            raise RuntimeError(f"emulation fault at pc={mu.reg_read(UC_ARM_REG_PC):#x} mem={self.bad}: {exc}")
        if mu.reg_read(UC_ARM_REG_PC) != stop:
            raise RuntimeError("did not reach the stop address")

    # --- sub_01293EDC: mechanical shutter event or not
    def shutter_event(self, kind, adjust=0, a9=None):
        mu = self.fresh()
        self.w32(mu, ADJUST_FLAG, adjust)
        self.w32(mu, EFF_KIND, kind)
        if a9 is not None:
            mu.mem_write(CONFIG + 0xA9, bytes([a9]))
        mu.reg_write(UC_ARM_REG_R0, SCRATCH)
        self.run(mu, 0x01293EDC, RET)
        ev, strobe, mech = self.r32(mu, SCRATCH + 0x38), self.r32(mu, SCRATCH + 0x3C), self.r32(mu, SCRATCH + 0xC)
        return {"event_type": ev, "mechanical": mech, "p3c": strobe}

    # --- sub_01294E28: which sensor mode the exposure uses (stop at the call that consumes it)
    def sensor_mode(self, rectype, tv, adjust=0, a9=None):
        mu = self.fresh()
        self.w32(mu, ADJUST_FLAG, adjust)
        self.w32(mu, RECTYPE, rectype)
        if a9 is not None:
            mu.mem_write(CONFIG + 0xA9, bytes([a9]))
        mu.reg_write(UC_ARM_REG_R0, tv & 0xFFFF)
        self.run(mu, 0x01294E28, 0x01294EFC)
        return mu.reg_read(UC_ARM_REG_R0)

    # --- fragment of sub_01293F5C: effective kind and dark-frame mode
    def dark_frame(self, req_kind, dark, adjust=0):
        mu = self.fresh()
        self.w32(mu, ADJUST_FLAG, adjust)
        self.w32(mu, REQ_KIND, req_kind)
        self.w32(mu, DARK, dark)
        mu.reg_write(UC_ARM_REG_R2, dark)
        self.run(mu, 0x0129457C, 0x0129467C)
        return {"effective_kind": self.r32(mu, EFF_KIND), "dark_mode": self.r32(mu, DARK)}


    # --- sub_00F4FAB0: the updater's own checksum test of a whole update file
    def updater_checksum(self, dat: bytes):
        off1, size1, off2, size2, ck2, off3, size3, ck3 = struct.unpack_from("<8I", dat, 0x23C)
        mu = self.fresh()
        buf, hdr, ptrs = 0x60000000, 0x58000000, 0x58010000
        mu.mem_map(buf, (len(dat) + 0xFFFF) & ~0xFFFF)
        mu.mem_map(hdr, 0x20000)
        mu.mem_write(buf, dat[0x25C:])                       # sections exactly as the updater reads them
        mu.mem_write(hdr, dat[:0x25C])                       # parsed header keeps the file's field offsets
        mu.mem_write(ptrs, struct.pack("<3I", buf + off1, buf + off2, buf + off3))
        self.w32(mu, 0x01527798, 3)                          # both extra sections present
        self.w32(mu, 0x0068C33C, 0xE12FFF1E)                 # RTOS yield inside the loop -> return at once
        mu.reg_write(UC_ARM_REG_R0, ptrs)
        mu.reg_write(UC_ARM_REG_R1, hdr)
        self.run(mu, 0x00F4FAB0, RET, limit=0)
        return mu.reg_read(UC_ARM_REG_R0)


def mode_info(image, mode):
    a = image[0x013EC00C + 8 * mode:0x013EC00C + 8 * mode + 8]
    b = image[0x013BB204 + 16 * mode:0x013BB204 + 16 * mode + 16]
    st = {0: "mechanical", 1: "mechanical+cal", 2: "ELECTRONIC", 3: "mechanical+cal2"}[a[4] & 3]
    return f"mode {mode:2d} regset {a[0]:2d} {st}"


def main(argv) -> int:
    if len(argv) != 2:
        print(__doc__)
        return 2
    stock_raw = x10patch.load_stock(argv[1])
    view = bytes(b ^ 0xFF for b in stock_raw)
    stock = bytes(x10fw.flat_image(view))
    patched = bytearray(stock)
    for addr, old, word, _ in x10patch.PATCHES:
        assert struct.unpack_from("<I", patched, addr)[0] == old
        struct.pack_into("<I", patched, addr, word)
    defaults = view[0x25C + DEFAULTS_FLASH:0x25C + DEFAULTS_FLASH + 0xF000]
    print(f"factory default config bytes: 0xA9={defaults[0xA9]}  0x510D={defaults[0x510D]:#x}  0x80={defaults[0x80]}")
    machines = {"stock": Machine(stock, defaults), "patched": Machine(bytes(patched), defaults)}
    ok = True

    print("\n1. Mechanical shutter event (sub_01293EDC); event_type 1 = shutter close, 6 = none")
    for kind in (0, 1, 2, 3):
        row = {n: m.shutter_event(kind) for n, m in machines.items()}
        print(f"   normal mode, kind {kind}: stock {row['stock']}  patched {row['patched']}")
        ok &= row["patched"] == {"event_type": 6, "mechanical": 0, "p3c": 2}
        ok &= row["stock"]["mechanical"] == (0 if kind == 3 else 1)
    for a9 in (2, 3, 4):
        row = {n: m.shutter_event(0, adjust=1, a9=a9) for n, m in machines.items()}
        print(f"   factory mode, 0xA9={a9}: stock {row['stock']}  patched {row['patched']}")
        ok &= row["stock"] == row["patched"]

    print("\n2. Sensor mode for the exposure (sub_01294E28)")
    for rectype in (0, 3, 5, 6, 9, 10):
        for tv, label in ((0x0200, "short"), (-0x0400, "long ")):
            row = {n: m.sensor_mode(rectype, tv) for n, m in machines.items()}
            print(f"   rectype {rectype:2d} {label}: stock {mode_info(stock, row['stock'])} | patched {mode_info(stock, row['patched'])}")
            ok &= "ELECTRONIC" in mode_info(stock, row["patched"]) and "ELECTRONIC" not in mode_info(stock, row["stock"])
    fac = {n: m.sensor_mode(0, 0x0200, adjust=1, a9=2) for n, m in machines.items()}
    print(f"   factory mode 0xA9=2      : stock {mode_info(stock, fac['stock'])} | patched {mode_info(stock, fac['patched'])}")
    ok &= fac["stock"] == fac["patched"] == machines["patched"].sensor_mode(0, 0x0200)

    print("\n3. Dark-frame decision (sub_01293F5C fragment); dark_mode 0 = no second exposure")
    for req in (0, 2, 3):
        for dark in (0, 1, 2):
            row = {n: m.dark_frame(req, dark) for n, m in machines.items()}
            print(f"   requested kind {req}, dark {dark}: stock {row['stock']}  patched {row['patched']}")
            if req == 0:
                ok &= row["patched"] == {"effective_kind": 0, "dark_mode": 0}
            else:
                ok &= row["patched"] == row["stock"]
    print("\n4. The updater's own checksum routine (sub_00F4FAB0); 0 = accepted, 5 = rejected")
    m = machines["stock"]
    patched_dat, _, _, _ = x10patch.build_dat(stock_raw)
    broken = bytearray(patched_dat)
    broken[0x466B60] ^= 0x01
    for label, dat, want in (("official 2.01", stock_raw, 0), ("patched build", patched_dat, 0),
                             ("patched, one bit flipped", bytes(broken), 5)):
        got = m.updater_checksum(dat)
        print(f"   {label:26s}: returns {got}")
        ok &= got == want
    print("\nRESULT:", "all checks passed" if ok else "CHECK FAILED")
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
