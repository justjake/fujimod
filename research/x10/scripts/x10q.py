#!/usr/bin/env python3
"""Query tool over the X10 analysis index (see x10db.py).

    x10q.py str REGEX              strings matching REGEX with xref counts
    x10q.py xref ADDR              code that materialises constant ADDR
    x10q.py dis ADDR [MAXINSN]     annotated disassembly of the function containing ADDR
    x10q.py raw ADDR N             plain disassembly of N instructions at ADDR
    x10q.py callers ADDR           call sites of the function at ADDR
    x10q.py callees ADDR           functions called by the function at ADDR
    x10q.py name ADDR NAME [NOTE]  record a symbol (evidence note recommended)
    x10q.py words ADDR N           dump N 32-bit words with string/symbol hints
"""
from __future__ import annotations

import json
import os
import re
import struct
import sys

from capstone import CS_ARCH_ARM, CS_MODE_ARM, Cs

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from x10db import DB  # noqa: E402

ROOT = os.path.dirname(HERE)
IMAGE = os.path.join(ROOT, "analysis/x10-2.01/x10_201_ram.bin")
DBDIR = os.path.join(ROOT, "analysis/db")
STRINGS = os.path.join(ROOT, "analysis/strings.json")
SYMS = os.path.join(ROOT, "analysis/symbols.json")

md = Cs(CS_ARCH_ARM, CS_MODE_ARM)


def load() -> DB:
    return DB(IMAGE, DBDIR, STRINGS, SYMS)


def describe(db: DB, value: int) -> str:
    if value in db.sym:
        return db.sym[value]
    s = db.cstr(value)
    if s is not None:
        return json.dumps(s)
    return ""


def disasm(db: DB, start: int, end: int, limit: int = 100000):
    code = db.raw[start:end]
    pend = {}  # reg -> movw value
    n = 0
    out = []
    for off in range(0, len(code) - 3, 4):
        addr = start + off
        w = struct.unpack_from("<I", code, off)[0]
        ins = next(md.disasm(code[off:off + 4], addr), None)
        note = ""
        if ins is None:
            text = f".word 0x{w:08x}"
            d = describe(db, w)
            if d:
                note = d
        else:
            text = f"{ins.mnemonic} {ins.op_str}"
            cond_ok = (w >> 28) != 0xF
            if cond_ok and (w & 0x0FF00000) == 0x03000000:
                rd = (w >> 12) & 15
                v = ((w >> 4) & 0xF000) | (w & 0xFFF)
                pend[rd] = v
                d = describe(db, v) if v >= 0x1000 else ""
                note = d
            elif cond_ok and (w & 0x0FF00000) == 0x03400000:
                rd = (w >> 12) & 15
                hi = ((w >> 4) & 0xF000) | (w & 0xFFF)
                if rd in pend:
                    v = (hi << 16) | pend.pop(rd)
                    note = f"= 0x{v:08x} " + describe(db, v)
            elif cond_ok and (w & 0x0F7F0000) == 0x051F0000:
                o = w & 0xFFF
                lit = addr + 8 + (o if w & 0x00800000 else -o)
                if 0 <= lit < len(db.raw) - 4:
                    v = struct.unpack_from("<I", db.raw, lit)[0]
                    note = f"= 0x{v:08x} " + describe(db, v)
            elif cond_ok and (w & 0x0E000000) == 0x0A000000:
                imm = w & 0xFFFFFF
                if imm & 0x800000:
                    imm -= 0x1000000
                t = addr + 8 + imm * 4
                if (w & 0x0F000000) == 0x0B000000 or t in db.sym or not (start <= t < end):
                    note = db.name(t)
        label = f"{db.sym[addr]}:\n" if addr in db.sym else ""
        out.append(f"{label}{addr:08x}: {w:08x}  {text:<38s}{(' ; ' + note) if note.strip() else ''}")
        n += 1
        if n >= limit:
            break
    return out


def main(argv):
    if len(argv) < 2:
        print(__doc__)
        return 2
    db = load()
    cmd = argv[1]
    if cmd == "str":
        rx = re.compile(argv[2])
        for a in sorted(db.strings):
            s = db.strings[a]
            if rx.search(s):
                # a string may be referenced at an offset inside the run; try exact start only
                xs = db.xrefs_const(a)
                fn = sorted({db.func_of(x) for x in xs})
                print(f"{a:08x} x{len(xs):<3d} {s[:90]!r}  {' '.join(db.name(f) for f in fn[:6])}")
    elif cmd == "xref":
        v = int(argv[2], 16)
        for x in db.xrefs_const(v):
            f = db.func_of(x)
            print(f"{x:08x} in {db.name(f)} (+0x{x - f:x})")
    elif cmd == "dis":
        a = int(argv[2], 16)
        f = db.func_of(a)
        e = db.func_end(f)
        lim = int(argv[3]) if len(argv) > 3 else 400
        print(f"; function {db.name(f)} 0x{f:08x}..0x{e:08x}  callers={len(db.callers(f))}")
        print("\n".join(disasm(db, f, e, lim)))
    elif cmd == "raw":
        a = int(argv[2], 16)
        n = int(argv[3])
        print("\n".join(disasm(db, a, a + 4 * n, n)))
    elif cmd == "callers":
        f = int(argv[2], 16)
        seen = {}
        for x in db.callers(f):
            seen.setdefault(db.func_of(x), []).append(x)
        for g, xs in sorted(seen.items()):
            print(f"{db.name(g)} 0x{g:08x}: " + " ".join(f"{x:08x}" for x in xs[:8]))
    elif cmd == "callees":
        f = int(argv[2], 16)
        e = db.func_end(f)
        m = (db.calls[:, 0] >= f) & (db.calls[:, 0] < e)
        for x, t in db.calls[m]:
            print(f"{int(x):08x} -> {db.name(int(t))} 0x{int(t):08x}")
    elif cmd == "name":
        a = int(argv[2], 16)
        syms = {}
        if os.path.exists(SYMS):
            syms = json.load(open(SYMS))
        syms[f"{a:08x}"] = argv[3]
        json.dump(dict(sorted(syms.items())), open(SYMS, "w"), indent=0)
        if len(argv) > 4:
            with open(os.path.join(ROOT, "analysis/symbol_evidence.tsv"), "a") as fh:
                fh.write(f"{a:08x}\t{argv[3]}\t{' '.join(argv[4:])}\n")
    elif cmd == "words":
        a = int(argv[2], 16)
        n = int(argv[3])
        for i in range(n):
            v = struct.unpack_from("<I", db.raw, a + 4 * i)[0]
            print(f"{a + 4 * i:08x}: {v:08x}  {describe(db, v)}")
    else:
        print(__doc__)
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
