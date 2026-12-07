#!/usr/bin/env python3
"""List RTOS tasks: every call to the task-create routine with the name and entry it passes."""
import sys, os, struct, json
HERE=os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0,HERE)
from x10q import load
db=load()
CREATE=int(sys.argv[1],16) if len(sys.argv)>1 else 0x68cccc
CODE=[(0x4000,0x8000),(0x14000,0x18000),(0x40000,0x4D2C0),(0xD0000,0xDD2A0),(0x5A4400,0x6CC400),(0xDE0000,0x12CB8E0)]
def iscode(v): return any(lo<=v<hi for lo,hi in CODE) and v%4==0
rows=[]
for site in sorted(db.callers(CREATE)):
    f=db.func_of(site)
    consts=[]; pend={}
    for a in range(max(f,site-4*40), site, 4):
        w=struct.unpack_from('<I',db.raw,a)[0]
        if (w>>28)==0xF: continue
        if (w&0x0FF00000)==0x03000000:
            pend[(w>>12)&15]=((w>>4)&0xF000)|(w&0xFFF); last=(a,(w>>12)&15)
        elif (w&0x0FF00000)==0x03400000:
            r=(w>>12)&15
            if r in pend: consts.append((pend.pop(r)|((((w>>4)&0xF000)|(w&0xFFF))<<16)))
        elif (w&0x0F7F0000)==0x051F0000:
            o=w&0xFFF; lit=a+8+(o if w&0x800000 else -o)
            consts.append(struct.unpack_from('<I',db.raw,lit)[0])
        elif (w&0x0FF00000)==0x03A00000 and ((w>>12)&15)==3:  # mov r3,#imm
            rot=((w>>8)&15)*2; imm=w&0xFF; v=((imm>>rot)|(imm<<(32-rot)))&0xFFFFFFFF if rot else imm
            consts.append(('imm',v))
    name=None; entry=None; imms=[c[1] for c in consts if isinstance(c,tuple)]
    for c in consts:
        if isinstance(c,tuple): continue
        s=db.cstr(c,24)
        if s and name is None and not iscode(c): name=s
        elif iscode(c): entry=c
    rows.append((site,f,name,entry,imms))
for site,f,name,entry,imms in rows:
    print(f"{site:08x} creator={db.name(f):14s} name={name!s:14s} entry={('%08x'%entry) if entry else '?':8s} imms={[hex(i) for i in imms[-4:]]}")
print(len(rows),"task creations")
