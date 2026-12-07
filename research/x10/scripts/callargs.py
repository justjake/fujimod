#!/usr/bin/env python3
"""For every call to FUNC, recover constant arguments r0..r3 set in the preceding instructions.
   callargs.py FUNC [min_args]  -> site, containing function, r0..r3 (hex or ?)"""
import sys, os, struct
HERE=os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0,HERE)
from x10q import load
db=load(); raw=db.raw
def rotimm(w):
    rot=((w>>8)&15)*2; imm=w&0xFF
    return ((imm>>rot)|(imm<<(32-rot)))&0xFFFFFFFF if rot else imm
def args_before(site, maxback=14):
    regs={}; done=set()
    f=db.func_of(site)
    a=site-4
    while a>=max(f,site-4*maxback):
        w=struct.unpack_from('<I',raw,a)[0]
        cond=w>>28
        if (w&0x0F000000)==0x0B000000 or (w&0x0F000000)==0x0A000000: break   # another call/branch: stop
        rd=(w>>12)&15
        if cond==0xE:
            if (w&0x0FF00000)==0x03000000 and rd<4:
                if rd not in done:
                    regs[rd]=(regs.get(rd,0)&0xFFFF0000)|(((w>>4)&0xF000)|(w&0xFFF)); done.add(rd)
            elif (w&0x0FF00000)==0x03400000 and rd<4:
                if rd not in done: regs[rd]=(regs.get(rd,0)&0xFFFF)|((((w>>4)&0xF000)|(w&0xFFF))<<16)
            elif (w&0x0FEF0000)==0x03A00000 and rd<4:
                if rd not in done and rd not in regs: regs[rd]=rotimm(w); done.add(rd)
            elif (w&0x0FEF0000)==0x03E00000 and rd<4:
                if rd not in done and rd not in regs: regs[rd]=(~rotimm(w))&0xFFFFFFFF; done.add(rd)
            elif (w&0x0F7F0000)==0x051F0000 and rd<4:
                if rd not in done and rd not in regs:
                    o=w&0xFFF; lit=a+8+(o if w&0x800000 else -o)
                    regs[rd]=struct.unpack_from('<I',raw,lit)[0]; done.add(rd)
            elif rd<4 and (w&0x0C000000)==0x00000000 and rd not in done and rd not in regs:
                done.add(rd); regs[rd]=None   # computed
        a-=4
    return [regs.get(i) for i in range(4)]
if __name__=="__main__":
    func=int(sys.argv[1],16)
    for site in sorted(db.callers(func)):
        r=args_before(site)
        f=db.func_of(site)
        print(f"{site:08x} {db.name(f):16s} "+" ".join(("%08x"%v) if v is not None else "?" for v in r))
