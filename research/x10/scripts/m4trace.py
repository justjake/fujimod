#!/usr/bin/env python3
"""Trace the method-4 stream of a region: which stream bytes produce a given output range.

Usage: python3 -I m4trace.py FPUPDATE.DAT row-2 ADDR [ADDR...]
For every 4-byte word at ADDR prints, per byte, the token kind and stream offset.
"""
import struct, sys
sys.path.insert(0, __import__('os').path.dirname(__file__))
import x10fw

def trace(stream):
    unpacked, packed, pages, page_size, method = struct.unpack_from("<5I", stream, 0)
    body = stream[20:packed]
    src = []            # per output byte: stream offset of the literal byte, or -(token offset) for match bytes
    out = bytearray()
    pos = 0
    n = len(body)
    toks = []           # (out_start, out_len, kind, stream_off, dist)
    while pos < n:
        t = body[pos]; tpos = pos; pos += 1
        if t < 0x80:
            toks.append((len(out), t, 'L', tpos + 20, 0))
            for i in range(t):
                src.append(pos + i + 20)
            out += body[pos:pos + t]; pos += t
        else:
            b = body[pos]; pos += 1
            dist = ((t & 0x7F) << 4) | (b >> 4); ln = b & 15
            toks.append((len(out), ln, 'M', tpos + 20, dist))
            start = len(out) - dist
            for i in range(ln):
                out.append(out[start + i]); src.append(-(tpos + 20))
    return bytes(out), src, toks

if __name__ == "__main__":
    dat, rname = sys.argv[1], sys.argv[2]
    view = x10fw.load_dat(dat)
    reg = {r[0]: r for r in x10fw.REGIONS}[rname]
    _, off, size, enc, addr, dsize, sha = reg
    out, src, toks = trace(view[off:off + size])
    import bisect
    starts = [t[0] for t in toks]
    for a in sys.argv[3:]:
        a = int(a, 16); o = a - addr
        print(f"addr {a:#010x} out_off {o:#x} word {out[o:o+4][::-1].hex()}")
        for i in range(4):
            k = bisect.bisect_right(starts, o + i) - 1
            ts, tl, kind, soff, dist = toks[k]
            if kind == 'L':
                print(f"   byte{i} {out[o+i]:02x}  LITERAL  stream+{src[o+i]:#x} (DAT {off+src[o+i]:#x})  run@{soff:#x} len {tl}")
            else:
                print(f"   byte{i} {out[o+i]:02x}  MATCH    token@{soff:#x} dist {dist} len {tl} (covers out {ts:#x}..{ts+tl:#x})")
        # who copies from these bytes later?
        users = []
        k = bisect.bisect_right(starts, o) - 1
        for ts, tl, kind, soff, dist in toks[k:k + 4000]:
            if kind == 'M':
                s0 = ts - dist
                if s0 < o + 4 and s0 + tl > o and ts > o:
                    users.append((ts, tl, dist, soff))
                # overlapping self-referential copies handled by diff later
            if ts - 2047 - 16 > o + 4:
                break
        print("   later matches reading these bytes:", [(hex(ts + addr), tl, dist) for ts, tl, dist, soff in users])
