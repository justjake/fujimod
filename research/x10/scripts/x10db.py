#!/usr/bin/env python3
"""Static-analysis index for the X10 2.01 RAM image (ARM, little-endian, ARMv7 MOVW/MOVT style).

Builds, with a linear sweep over the known code ranges:
  * call edges (BL / B)                      -> calls.npy   (from, to)
  * function starts (BL targets, PUSH {..lr}) -> funcs.npy
  * constant materialisations (MOVW+MOVT pairs, LDR literals, ADR) -> consts.npy (at, value)

Usage:
    python3 -I x10db.py build IMAGE OUTDIR
Query helpers are imported by x10q.py.
"""
from __future__ import annotations

import bisect
import json
import sys
from pathlib import Path

import numpy as np

# (name, start, end) of ranges that hold ARM code, found by instruction density.
CODE = [
    ("loader-a", 0x00004000, 0x00008000),
    ("loader-b", 0x00014000, 0x00018000),
    ("kernel-0", 0x00040000, 0x0004D2C0),
    ("kernel-1", 0x000D0000, 0x000DD2A0),
    ("row-0", 0x005A4400, 0x006CC400),
    ("row-2", 0x00DE0000, 0x012CB8E0),
]


def sweep(img: np.ndarray, lo: int, hi: int):
    w = img[lo // 4:hi // 4].astype(np.uint32)
    addr = (np.arange(len(w), dtype=np.int64) * 4 + lo)
    cond = w >> 28
    valid = cond != 0xF

    # BL / B
    is_bl = ((w & 0x0F000000) == 0x0B000000) & valid
    is_b = ((w & 0x0F000000) == 0x0A000000) & valid
    imm24 = (w & 0x00FFFFFF).astype(np.int64)
    imm24 = np.where(imm24 & 0x800000, imm24 - 0x1000000, imm24)
    target = addr + 8 + imm24 * 4

    calls = np.stack([addr[is_bl], target[is_bl]], axis=1)
    jumps = np.stack([addr[is_b], target[is_b]], axis=1)

    # PUSH {..., lr}  (stmdb sp!, {...lr})
    is_push = (w & 0xFFFF4000) == 0xE92D4000
    pushes = addr[is_push]

    consts = []
    # LDR Rd, [PC, #+/-imm12]
    is_ldr = ((w & 0x0F7F0000) == 0x051F0000) & valid
    off = (w & 0xFFF).astype(np.int64)
    off = np.where(w & 0x00800000, off, -off)
    lit = addr + 8 + off
    ok = is_ldr & (lit >= 0) & (lit + 4 <= len(img) * 4)
    vals = img[(lit[ok] // 4)]
    aligned = (lit[ok] % 4) == 0
    consts.append(np.stack([addr[ok][aligned], vals[aligned].astype(np.int64)], axis=1))

    # MOVW / MOVT pairing: for each MOVT find the nearest earlier MOVW to the same
    # register within 16 instructions with no intervening write we can see cheaply.
    is_movw = ((w & 0x0FF00000) == 0x03000000) & valid
    is_movt = ((w & 0x0FF00000) == 0x03400000) & valid
    rd = (w >> 12) & 0xF
    imm16 = ((w >> 4) & 0xF000) | (w & 0xFFF)
    last_w = {}  # register -> (index, value)
    pair_at, pair_val = [], []
    idx_w = np.flatnonzero(is_movw | is_movt)
    for i in idx_w:
        r = int(rd[i])
        if is_movw[i]:
            last_w[r] = (i, int(imm16[i]))
        else:
            if r in last_w and i - last_w[r][0] <= 16:
                pair_at.append(int(addr[last_w[r][0]]))
                pair_val.append((int(imm16[i]) << 16) | last_w[r][1])
    if pair_at:
        consts.append(np.stack([np.array(pair_at, dtype=np.int64), np.array(pair_val, dtype=np.int64)], axis=1))

    # ADR: add/sub Rd, pc, #rot_imm
    is_adr_add = ((w & 0x0FFF0000) == 0x028F0000) & valid
    is_adr_sub = ((w & 0x0FFF0000) == 0x024F0000) & valid
    rot = ((w >> 8) & 0xF).astype(np.uint32) * 2
    imm8 = (w & 0xFF).astype(np.uint32)
    immv = ((imm8 >> rot) | (imm8 << ((32 - rot) % 32))) & 0xFFFFFFFF
    immv = np.where(rot == 0, imm8, immv).astype(np.int64)
    a_add = addr + 8 + immv
    a_sub = addr + 8 - immv
    consts.append(np.stack([addr[is_adr_add], a_add[is_adr_add]], axis=1))
    consts.append(np.stack([addr[is_adr_sub], a_sub[is_adr_sub]], axis=1))

    return calls, jumps, pushes, np.concatenate(consts)


def build(image: str, outdir: str) -> None:
    img = np.fromfile(image, dtype="<u4")
    out = Path(outdir)
    out.mkdir(parents=True, exist_ok=True)
    all_calls, all_jumps, all_push, all_consts = [], [], [], []
    for _, lo, hi in CODE:
        c, j, p, k = sweep(img, lo, hi)
        all_calls.append(c)
        all_jumps.append(j)
        all_push.append(p)
        all_consts.append(k)
    calls = np.concatenate(all_calls)
    jumps = np.concatenate(all_jumps)
    pushes = np.concatenate(all_push)
    consts = np.concatenate(all_consts)

    def in_code(a):
        m = np.zeros(len(a), dtype=bool)
        for _, lo, hi in CODE:
            m |= (a >= lo) & (a < hi)
        return m

    calls = calls[in_code(calls[:, 1])]
    jumps = jumps[in_code(jumps[:, 1])]
    funcs = np.unique(np.concatenate([calls[:, 1], pushes]))
    np.save(out / "calls.npy", calls)
    np.save(out / "jumps.npy", jumps)
    np.save(out / "funcs.npy", funcs)
    consts = consts[np.argsort(consts[:, 1], kind="stable")]
    np.save(out / "consts.npy", consts)
    json.dump({"calls": len(calls), "jumps": len(jumps), "funcs": len(funcs), "consts": len(consts)},
              open(out / "stats.json", "w"))
    print(json.load(open(out / "stats.json")))


class DB:
    def __init__(self, image: str, dbdir: str, strings: str | None = None, symbols: str | None = None):
        self.raw = open(image, "rb").read()
        d = Path(dbdir)
        self.calls = np.load(d / "calls.npy")
        self.jumps = np.load(d / "jumps.npy")
        self.funcs = np.load(d / "funcs.npy")
        self.consts = np.load(d / "consts.npy")
        self._cv = self.consts[:, 1]
        order = np.argsort(self.calls[:, 1], kind="stable")
        self.calls_by_to = self.calls[order]
        self.strings = {}
        if strings:
            self.strings = {int(a): s for a, s in json.load(open(strings))}
        self.sym = {}
        self.symfile = symbols
        if symbols and Path(symbols).exists():
            self.sym = {int(k, 16): v for k, v in json.load(open(symbols)).items()}

    # --- lookups ---------------------------------------------------------
    def func_of(self, addr: int) -> int:
        i = bisect.bisect_right(self.funcs, addr) - 1
        return int(self.funcs[i]) if i >= 0 else 0

    def func_end(self, start: int) -> int:
        i = bisect.bisect_right(self.funcs, start)
        end = int(self.funcs[i]) if i < len(self.funcs) else start + 0x400
        for _, lo, hi in CODE:
            if lo <= start < hi:
                return min(end, hi)
        return end

    def xrefs_const(self, value: int):
        lo = np.searchsorted(self._cv, value, "left")
        hi = np.searchsorted(self._cv, value, "right")
        return [int(a) for a in self.consts[lo:hi, 0]]

    def callers(self, func: int):
        lo = np.searchsorted(self.calls_by_to[:, 1], func, "left")
        hi = np.searchsorted(self.calls_by_to[:, 1], func, "right")
        res = [int(a) for a in self.calls_by_to[lo:hi, 0]]
        res += [int(a) for a, t in self.jumps[self.jumps[:, 1] == func]
                if self.func_of(int(a)) != func]
        return res

    def cstr(self, addr: int, maxlen: int = 80):
        if not 0 <= addr < len(self.raw):
            return None
        end = self.raw.find(b"\0", addr, addr + maxlen + 1)
        if end <= addr:
            return None
        s = self.raw[addr:end]
        if len(s) >= 3 and all(32 <= c < 127 or c in (9, 10, 13) for c in s):
            return s.decode("ascii")
        return None

    def name(self, addr: int) -> str:
        return self.sym.get(addr, f"sub_{addr:08x}")


if __name__ == "__main__":
    if len(sys.argv) == 4 and sys.argv[1] == "build":
        build(sys.argv[2], sys.argv[3])
    else:
        print(__doc__)
