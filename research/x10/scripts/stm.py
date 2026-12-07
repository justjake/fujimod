#!/usr/bin/env python3
"""Dump a state-machine table: stm.py TABLE_ADDR [NSTATES] [TERMINATOR_HEX]
Each state points at a list of (event, handler) pairs ending with the terminator event."""
import sys, struct, os
HERE=os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0,HERE)
from x10q import load
db=load()
tbl=int(sys.argv[1],16); n=int(sys.argv[2]) if len(sys.argv)>2 else 64
term=int(sys.argv[3],16) if len(sys.argv)>3 else 0x3536
u=lambda a: struct.unpack_from('<I',db.raw,a)[0]
for st in range(n):
    p=u(tbl+4*st)
    if st and not (0x5a4400<=p<0x1772560): break
    if p==0: print(f"state {st}: (none)"); continue
    items=[]
    for i in range(200):
        ev,h=u(p+8*i),u(p+8*i+4)
        items.append((ev,h))
        if ev==term: break
    print(f"state {st} @{p:08x}: "+"  ".join(f"{ev:04x}->{db.name(h) if h else '-'}" for ev,h in items))
