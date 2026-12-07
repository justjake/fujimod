#!/usr/bin/env python3
"""Find loads/stores at BASE+OFF: find_access.py BASE OFF [window]
Looks for the base constant being materialised and a nearby ldr/str[b/h] with #OFF."""
import sys, os, struct
HERE=os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0,HERE)
from x10q import load, md
db=load()
base=int(sys.argv[1],16); off=int(sys.argv[2],16); win=int(sys.argv[3]) if len(sys.argv)>3 else 12
for x in db.xrefs_const(base):
    code=db.raw[x:x+4*win]
    for ins in md.disasm(code,x):
        if ins.mnemonic[:3] in ('str','ldr') and (f"#0x{off:x}]" in ins.op_str or (off<10 and f"#{off}]" in ins.op_str)):
            f=db.func_of(x)
            print(f"{ins.address:08x} {ins.mnemonic:6s} {ins.op_str:28s} in {db.name(f)}")
