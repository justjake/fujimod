#!/usr/bin/env python3
"""Decompile one function of the X10 RAM image with angr (pseudo-C, for reading only).

    decomp.py ADDR [ADDR ...]
String constants and known symbol names are substituted into the output afterwards.
"""
import logging, os, re, sys, json
logging.disable(logging.CRITICAL)
import angr
HERE=os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0,HERE)
from x10q import load
ROOT=os.path.dirname(HERE)
ELF=os.path.join(ROOT,"analysis/x10-2.01/x10_201.elf")
db=load()
proj=angr.Project(ELF, auto_load_libs=False)

def annotate(text):
    def rep(m):
        v=int(m.group(0),16)
        if v in db.sym: return db.sym[v]
        s=db.cstr(v)
        if s is not None and v>=0x1000: return f'{m.group(0)} /*"{s[:60]}"*/'
        return m.group(0)
    text=re.sub(r'0x[0-9a-fA-F]{5,8}', rep, text)
    def repg(m):
        v=int(m.group(2),16)
        if v in db.sym: return (m.group(1) or '')+db.sym[v]
        s=db.cstr(v)
        if s is not None and m.group(1): return f'"{s[:60]}"'
        return m.group(0)
    text=re.sub(r'(&)?g_([0-9a-f]{5,8})', repg, text)
    def repdec(m):
        v=int(m.group(0))
        if v>=0x10000:
            s=db.cstr(v) if v<len(db.raw) else None
            return f'{v:#x}' + (f' /*"{s[:50]}"*/' if s else '')
        return m.group(0)
    text=re.sub(r'(?<![\w.])\d{6,10}(?![\w.])', repdec, text)
    def rep2(m):
        v=int(m.group(1),16)
        return db.sym.get(v, m.group(0))
    return re.sub(r'sub_([0-9a-f]{5,8})', rep2, text)

def decompile(addr):
    start=db.func_of(addr); end=db.func_end(start)
    cfg=proj.analyses.CFGFast(regions=[(start,end)], function_starts=[start], normalize=True,
                              force_complete_scan=False, resolve_indirect_jumps=True, data_references=False,
                              cross_references=False, symbols=False, function_prologues=False)
    f=cfg.kb.functions.get(start)
    if f is None: return f"// no function at {start:#x}"
    try:
        d=proj.analyses.Decompiler(f, cfg=cfg.model)
        if d.codegen is None: return f"// decompilation failed for {start:#x}"
        return annotate(d.codegen.text)
    except Exception as e:
        return f"// decompiler error at {start:#x}: {e!r}"

if __name__=="__main__":
    for a in sys.argv[1:]:
        print(f"// ===== {int(a,16):#010x} =====")
        print(decompile(int(a,16)))
