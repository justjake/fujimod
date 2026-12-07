#!/usr/bin/env python3
"""Dump one lens-side state machine: lensstm.py ID
matrix[event][state] = (action index, next) ; next<=0 -> new state = -next ; next>0 -> follow-up function index"""
import struct, sys, os
HERE=os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0,HERE)
from x10q import load
db=load(); raw=db.raw
u=lambda a: struct.unpack_from('<I',raw,a)[0]
h=lambda a: struct.unpack_from('<H',raw,a)[0]
i=int(sys.argv[1])
M=u(0x76b840+4*i); A=u(0x76b87c+4*i); S=u(0x76b8b8+4*i); n=h(0x76b8f4+2*i)
nextA=u(0x76b87c+4*(i+1)) if i<14 else 0x76b840
nev=(nextA-M)//(2*n)
nact=(S-A)//4
print(f"machine {i}: {n} states, {nev} events, {nact} actions; matrix @{M:08x} actions @{A:08x} second @{S:08x}")
print("actions:", " ".join(f"{k}:{db.name(u(A+4*k)) if u(A+4*k) else '-'}" for k in range(nact)))
print("second :", " ".join(f"{k}:{db.name(u(S+4*k)) if u(S+4*k) else '-'}" for k in range((M-S)//4)))
for ev in range(nev):
    row=[]
    for st in range(n):
        a=raw[M+2*(ev*n+st)]; b=struct.unpack_from('<b',raw,M+2*(ev*n+st)+1)[0]
        row.append(f"{a:2d}/{('s'+str(-b)) if b<=0 else ('f'+str(b)):>3s}")
    print(f"ev{ev:2d}: "+" ".join(row))
