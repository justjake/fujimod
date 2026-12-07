#!/usr/bin/env python3
"""Dump one recording (reccf) sub-machine: recstm.py INDEX"""
import struct, sys, os
HERE=os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0,HERE)
from x10q import load
db=load(); raw=db.raw
u=lambda a: struct.unpack_from('<I',raw,a)[0]
h=lambda a: struct.unpack_from('<H',raw,a)[0]
NAMES=["RECCURFRM","RECORD","REC_SINGLE","REC_SINGLE_AUTO","REC_MOVIE","REC_SINGLE_S2END_CTRL","DISP_REC_IMAGE","REC_CONT","ONEPUSH_AWB","DISP_REC_IMAGE_SINGLE","DISP_REC_IMAGE_CONT","ADD_RAW","REC_MULTIFRAME_S2END_CTRL","REC_MULTIFRAME","REC_MULTIFRAME_AUTO","REC_PANORAMA"]
i=int(sys.argv[1])
M=u(0x139f764+4*i); A=u(0x139f7a4+4*i); S=u(0x139f7e4+4*i); n=h(0x139f824+2*i)
nact=(S-A)//4
# events: matrix runs until next action table (sorted list of all tables)
allA=sorted(u(0x139f7a4+4*k) for k in range(16))+[0x139f764]
end=min(x for x in allA if x>M)
nev=(end-M)//(2*n)
print(f"machine {i} {NAMES[i]}: {n} states, {nev} events, {nact} actions; matrix @{M:08x} actions @{A:08x}")
print("actions:", " ".join(f"{k}:{u(A+4*k):08x}" for k in range(2,nact)))
for ev in range(nev):
    row=[]
    for st in range(n):
        a=raw[M+2*(ev*n+st)]; b=struct.unpack_from('<b',raw,M+2*(ev*n+st)+1)[0]
        row.append(f"{a:2d}/{('s'+str(-b)) if b<=0 else ('f'+str(b)):>3s}")
    print(f"ev{ev:2d}: "+" ".join(row))
