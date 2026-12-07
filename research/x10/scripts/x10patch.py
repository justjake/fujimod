#!/usr/bin/env python3
"""Build and verify the electronic-shutter patch for Fujifilm X10 firmware 2.01.

WARNING. The output of `build` is an update file the camera's own updater will
accept. Installing it rewrites the camera's flash. Tested on ONE camera so far
(installed, booted, stills exposed correctly up to about 1/20 s, 2026-12-07).
Read RISK_AND_ROLLBACK.md first. Nothing in this script talks to a camera.

What the patch does (three ARM instruction words, all in the main image "row-2"):

  0x01293EF0  beq 0x1293F14 -> beq 0x1293F28   never schedule the mechanical shutter close
  0x01294E78  beq 0x1294EA4 -> beq 0x1294E8C   always pick the electronic (rolling) sensor mode
  0x012945F4  movw r3,#..   -> b   0x12945CC   no dark-frame second exposure for normal shots

Both beq instructions test "adjustment mode off", which is always true outside
the factory. The three results are the decisions the firmware itself takes in
its factory adjustment mode when configuration byte 0xA9 is 2; the patch makes
normal shooting take them. See PATCH_SPEC.md for the evidence.

How the file is rebuilt:
  * row-2 is stored as a "method 4" LZ stream that the camera expands with a
    hardware decompressor. Only the few tokens that produce (or copy from) the
    patched bytes are re-encoded, each piece at its exact original byte length,
    all inside one 16 KiB stream page. Every other byte of the file except the
    checksum word is identical to stock.
  * The re-encoder only emits token shapes the stock streams use: literal runs
    of 1..127 bytes, copies of 3..15 bytes, distance 3..2047, never overlapping.
  * The header checksum at 0x20C is recomputed with the algorithm read from the
    updater (sub_00F4FAB0): ~sum(payload bytes after XOR 0xFF) over section 1.

Usage:
    python3 -I x10patch.py build  STOCK_FPUPDATE.DAT OUT_DIR
    python3 -I x10patch.py verify STOCK_FPUPDATE.DAT PATCHED_FPUPDATE.DAT
    python3 -I x10patch.py restore STOCK_FPUPDATE.DAT OUT.DAT  # official contents labelled 2.03, to undo the patch
    python3 -I x10patch.py ram    STOCK_FPUPDATE.DAT OUT.bin    # patched RAM image for analysis only

Version labels: the camera refuses an update only when its version EQUALS the
installed one (sub_00E8518C), and the installed version normally reads as 2.01
from a constant in code (sub_005E3098). The patched file is labelled 2.02 and the
restore file 2.03, so both are always accepted. The official 2.01 file is
refused while 2.01 is installed, which is why the restore file exists.
"""
from __future__ import annotations

import hashlib
import json
import struct
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import x10fw  # noqa: E402

# address, expected stock word, new word, short name
PATCHES = [
    (0x01293EF0, 0x0A000007, 0x0A00000C, "no mechanical shutter event"),
    (0x012945F4, 0xE3093F88, 0xEAFFFFF4, "no dark-frame exposure for kind-0 requests"),
    (0x01294E78, 0x0A000009, 0x0A000003, "electronic rolling-shutter sensor mode"),
]
ROW2 = {r[0]: r for r in x10fw.REGIONS}["row-2"]
ROW2_DAT, ROW2_SIZE, ROW2_ADDR = ROW2[1], ROW2[2], ROW2[4]
HDR_CHECKSUM = 0x20C          # u32 LE, not obfuscated
HDR_MINOR = 0x208             # u32 LE version minor; outside every checksum
PATCH_LABEL, RESTORE_LABEL = 2, 3   # 2.02 and 2.03: the camera refuses only an EQUAL version
HDR_SEC = 0x23C               # off1,size1, off2,size2,ck2, off3,size3,ck3 (u32 LE)
PAYLOAD = 0x25C               # start of section 1 (the flash image), XOR 0xFF
PAGE = 0x4000                 # compressed stream is consumed in 16 KiB pages
MAX_DIST, MIN_MATCH, MAX_MATCH, MAX_LIT = 2047, 3, 15, 127

# SHA-256 of the file `build` must produce from the official 2.01 update. Pinned
# after the first build so later runs and other machines can prove they made the
# same bytes. None = not pinned yet.
PATCHED_SHA256 = "05f80324e98696f0abae70d3ad3eeb8086d50211cf603697908778e83e70bcc3"   # labelled 2.02; installed and booted on an X10, 2026-12-07
RESTORE_SHA256 = "485732cb0bfceb202030ea20a8d7933f19608a2b2b224ddbb7f288b5eb4458dc"   # official contents labelled 2.03


class PatchError(Exception):
    pass


# --------------------------------------------------------------------------- stream
def parse_tokens(stream: bytes):
    """Return (tokens, output). token = (out_start, out_len, kind, stream_off, dist)."""
    unpacked, packed, pages, page_size, method = struct.unpack_from("<5I", stream, 0)
    if page_size != PAGE or method != 4 or packed != len(stream):
        raise PatchError("unexpected method-4 header")
    toks, out, pos = [], bytearray(), 20
    while pos < packed:
        t = stream[pos]
        if t < 0x80:
            toks.append((len(out), t, "L", pos, 0))
            out += stream[pos + 1:pos + 1 + t]
            pos += 1 + t
        else:
            b = stream[pos + 1]
            dist, ln = ((t & 0x7F) << 4) | (b >> 4), b & 15
            toks.append((len(out), ln, "M", pos, dist))
            s = len(out) - dist
            for i in range(ln):
                out.append(out[s + i])
            pos += 2
    if len(out) != unpacked:
        raise PatchError("stream does not decode to its declared size")
    return toks, bytes(out)


def strict_decode(stream: bytes) -> bytes:
    """Second, independent decoder that also enforces every structural property
    observed in the stock streams. It is fed page by page like the camera's loader.
    Any violation raises: this is the acceptance test for a re-encoded stream."""
    unpacked, packed, pages, page_size, method = struct.unpack_from("<5I", stream, 0)
    if (page_size, method) != (PAGE, 4) or packed != len(stream) or pages != (packed + PAGE - 1) // PAGE:
        raise PatchError("strict: bad header")
    out = bytearray(unpacked)
    o = 0
    for page in range(pages):
        lo = 20 if page == 0 else page * PAGE
        hi = min(packed, (page + 1) * PAGE)
        p = lo
        while p < hi:
            t = stream[p]
            if t < 0x80:
                if t == 0 or p + 1 + t > hi:
                    raise PatchError(f"strict: literal run crosses a page or is empty at {p:#x}")
                out[o:o + t] = stream[p + 1:p + 1 + t]
                o += t
                p += 1 + t
            else:
                if p + 2 > hi:
                    raise PatchError(f"strict: copy token crosses a page at {p:#x}")
                b = stream[p + 1]
                dist, ln = ((t & 0x7F) << 4) | (b >> 4), b & 15
                if ln == 0 or dist < ln or dist < 3 or dist > o:
                    raise PatchError(f"strict: copy len {ln} dist {dist} at {p:#x} is not a stock token shape")
                out[o:o + ln] = out[o - dist:o - dist + ln]   # block copy: valid only because dist >= ln
                o += ln
                p += 2
    if o != unpacked:
        raise PatchError("strict: wrong output length")
    return bytes(out)


def reencode_window(new: bytes, ws: int, we: int, stock: dict, budget: int,
                    prev_literal: bool, next_literal: bool):
    """Encode new[ws:we] in exactly `budget` bytes, reusing stock tokens where they
    still produce the right bytes. Returns (bytes, stats)."""
    n = we - ws
    lmax, dist = [0] * (n + 1), [0] * (n + 1)
    for k in range(n):
        i = ws + k
        lo = max(0, i - MAX_DIST)
        hist = new[lo:i]                       # source must end before i: no overlap
        for ln in range(min(MAX_MATCH, n - k), MIN_MATCH - 1, -1):
            p = hist.rfind(new[i:i + ln])
            if p >= 0:
                lmax[k], dist[k] = ln, i - (lo + p)
                break
    INF, BAND = 1 << 30, 96
    mask = (1 << (BAND + 1)) - 1
    f = [[INF, INF] for _ in range(n + 1)]     # min bytes from k; state 1 = previous token was a literal run
    g = [[0, 0] for _ in range(n + 1)]         # bit b: cost f+b is reachable
    f[n][0], g[n][0] = 0, 1
    if not next_literal:
        f[n][1], g[n][1] = 0, 1

    def moves(k, s):
        for ln in range(MIN_MATCH, min(lmax[k], n - k) + 1):
            yield ("M", ln, dist[k]), 2, k + ln, 0
        if s == 0:
            for m in range(1, min(MAX_LIT, n - k) + 1):
                yield ("L", m, 0), 1 + m, k + m, 1

    for k in range(n - 1, -1, -1):
        for s in (0, 1):
            opts = [(c + f[j][t], c, j, t) for _, c, j, t in moves(k, s) if f[j][t] < INF]
            if not opts:
                continue
            best = min(o[0] for o in opts)
            bits = 0
            for tot, c, j, t in opts:
                if tot - best <= BAND:
                    bits |= (g[j][t] << (tot - best)) & mask
            f[k][s], g[k][s] = best, bits

    def reachable(j, t, r):
        d = r - f[j][t]
        return f[j][t] < INF and 0 <= d <= BAND and (g[j][t] >> d) & 1

    s0 = 1 if prev_literal else 0
    if not reachable(0, s0, budget):
        raise PatchError(f"window cannot be encoded in exactly {budget} bytes (minimum {f[0][s0]})")
    out, k, s, r = bytearray(), 0, s0, budget
    reused = fresh = 0
    while k < n:
        i = ws + k
        pick = None
        st = stock.get(i)
        if st is not None:                     # prefer the stock token if it is still right and still fits
            _, ln, kind, _, d = st
            if kind == "L" and s == 0 and reachable(k + ln, 1, r - 1 - ln):
                pick = (("L", ln, 0), 1 + ln, k + ln, 1, True)
            elif kind == "M" and ln >= MIN_MATCH and d >= ln and new[i - d:i - d + ln] == new[i:i + ln] \
                    and reachable(k + ln, 0, r - 2):
                pick = (("M", ln, d), 2, k + ln, 0, True)
        if pick is None:
            cands = [(mv, c, j, t) for mv, c, j, t in moves(k, s) if reachable(j, t, r - c)]
            if not cands:
                raise PatchError("internal: no feasible token")
            # prefer landing on a stock token boundary, then the longest copy, then the shortest run
            cands.sort(key=lambda x: (0 if (ws + x[2]) in stock or x[2] == n else 1,
                                      0 if x[0][0] == "M" else 1,
                                      -x[0][1] if x[0][0] == "M" else x[0][1]))
            mv, c, j, t = cands[0]
            pick = (mv, c, j, t, False)
        (kind, ln, d), c, j, t, was_stock = pick
        if kind == "L":
            out.append(ln)
            out += new[i:i + ln]
        else:
            out.append(0x80 | (d >> 4))
            out.append(((d & 15) << 4) | ln)
        reused += was_stock
        fresh += not was_stock
        k, s, r = j, t, r - c
    if r != 0 or len(out) != budget:
        raise PatchError("internal: budget not met")
    return bytes(out), {"minimum_bytes": f[0][s0], "tokens_reused": reused, "tokens_new": fresh}


# --------------------------------------------------------------------------- image
def patched_output(stock_out: bytes) -> bytes:
    new = bytearray(stock_out)
    for addr, old, word, name in PATCHES:
        o = addr - ROW2_ADDR
        got = struct.unpack_from("<I", new, o)[0]
        if got != old:
            raise PatchError(f"{addr:#010x}: expected {old:08x}, found {got:08x} ({name})")
        struct.pack_into("<I", new, o, word)
    return bytes(new)


def patch_stream(stream: bytes):
    """Re-encode the smallest possible pieces of the stream.

    Every stock token whose bytes are still right is kept at its original stream
    offset. A token that covers a patched byte, or copies from one, is replaced
    together with as few neighbours as it takes to hit the same byte length."""
    import bisect
    toks, stock_out = parse_tokens(stream)
    new_out = patched_output(stock_out)
    first = min(a for a, *_ in PATCHES) - ROW2_ADDR
    last = max(a for a, *_ in PATCHES) - ROW2_ADDR + 3
    starts = [t[0] for t in toks]
    a = bisect.bisect_right(starts, first) - 1                  # token containing the first patched byte
    b = bisect.bisect_left(starts, last + 1 + MAX_DIST)         # first token no copy from a patched byte can reach

    def still_right(t):
        o, ln, kind, soff, d = t
        if kind == "L":
            return stream[soff + 1:soff + 1 + ln] == new_out[o:o + ln]
        return new_out[o - d:o - d + ln] == new_out[o:o + ln]

    pieces, i = [], a
    while i < b:
        if still_right(toks[i]):
            i += 1
            continue
        found = None
        for total in list(range(1, 33)) + list(range(40, 401, 8)):  # grow the piece until the length can be matched
            for back in range(0, min(total - 1, 12) + 1):
                lo, hi = i - back, i - back + total
                if lo < a - 12 or hi > b:
                    continue
                s_lo, s_hi = toks[lo][3], toks[hi][3]
                if s_lo // PAGE != (s_hi - 1) // PAGE:
                    continue                                    # never touch a 16 KiB page boundary
                try:
                    data, st = reencode_window(
                        new_out, toks[lo][0], toks[hi][0], {t[0]: t for t in toks[lo:hi]}, s_hi - s_lo,
                        prev_literal=toks[lo - 1][2] == "L", next_literal=toks[hi][2] == "L")
                except PatchError:
                    continue
                found = (lo, hi, s_lo, s_hi, data, st)
                break
            if found:
                break
        if not found:
            raise PatchError(f"no same-length re-encoding found near {toks[i][0] + ROW2_ADDR:#010x}")
        pieces.append(found)
        i = found[1]
    new_stream = bytearray(stream)
    for lo, hi, s_lo, s_hi, data, st in pieces:
        new_stream[s_lo:s_hi] = data
    new_stream = bytes(new_stream)
    stats = {
        "pieces": [{"output": [f"{toks[lo][0] + ROW2_ADDR:#010x}", f"{toks[hi][0] + ROW2_ADDR:#010x}"],
                    "stream": [f"{s_lo:#x}", f"{s_hi:#x}"], "stock_tokens": hi - lo, **st}
                   for lo, hi, s_lo, s_hi, data, st in pieces],
        "scanned_output": [f"{toks[a][0] + ROW2_ADDR:#010x}", f"{toks[b][0] + ROW2_ADDR:#010x}"],
        "stream_bytes_changed": sum(x != y for x, y in zip(stream, new_stream)),
    }
    return new_stream, stock_out, new_out, stats


def section_sums(raw: bytes):
    """Checksums exactly as the updater computes them (sub_00F4FAB0, sub_00F4FA4C)."""
    off1, size1, off2, size2, ck2, off3, size3, ck3 = struct.unpack_from("<8I", raw, HDR_SEC)
    ck1 = struct.unpack_from("<I", raw, HDR_CHECKSUM)[0]
    s1 = sum(raw[PAYLOAD + off1:PAYLOAD + off1 + size1])
    c1 = (~(255 * size1 - s1)) & 0xFFFFFFFF                     # ~sum(byte ^ 0xFF)
    c2 = (~sum(raw[PAYLOAD + off2:PAYLOAD + off2 + size2])) & 0xFFFFFFFF
    c3 = (~sum(raw[PAYLOAD + off3:PAYLOAD + off3 + size3])) & 0xFFFFFFFF
    return {"section1": (ck1, c1), "section2": (ck2, c2), "section3": (ck3, c3)}


def build_dat(stock_raw: bytes):
    view = bytes(b ^ 0xFF for b in stock_raw)
    stream = view[ROW2_DAT:ROW2_DAT + ROW2_SIZE]
    new_stream, stock_out, new_out, stats = patch_stream(stream)
    if len(new_stream) != len(stream):
        raise PatchError("stream length changed")
    raw = bytearray(stock_raw)
    raw[ROW2_DAT:ROW2_DAT + ROW2_SIZE] = bytes(b ^ 0xFF for b in new_stream)
    struct.pack_into("<I", raw, HDR_CHECKSUM, section_sums(bytes(raw))["section1"][1])
    struct.pack_into("<I", raw, HDR_MINOR, PATCH_LABEL)
    return bytes(raw), stock_out, new_out, stats


def build_restore(stock_raw: bytes) -> bytes:
    """Official contents, relabelled so the camera accepts it over the patched build."""
    raw = bytearray(stock_raw)
    struct.pack_into("<I", raw, HDR_MINOR, RESTORE_LABEL)
    return bytes(raw)


def check(stock_raw: bytes, patched_raw: bytes) -> dict:
    """Everything that can be proven about a patched file without a camera."""
    rep = {}
    if len(patched_raw) != len(stock_raw):
        raise PatchError("file size differs from stock")
    diff = [i for i in range(len(stock_raw)) if stock_raw[i] != patched_raw[i]]
    outside = [i for i in diff if not (HDR_CHECKSUM <= i < HDR_CHECKSUM + 4 or HDR_MINOR <= i < HDR_MINOR + 4
                                       or ROW2_DAT <= i < ROW2_DAT + ROW2_SIZE)]
    if outside:
        raise PatchError(f"bytes changed outside row-2 and the checksum word, first at {outside[0]:#x}")
    body = [i for i in diff if i >= ROW2_DAT]
    if not body:
        raise PatchError("row-2 is unchanged: this is the official update, not a patched one")
    rep["dat_bytes_changed"] = len(diff)
    rep["dat_changed_range"] = (min(body), max(body) + 1)
    if (min(body) - ROW2_DAT) // PAGE != (max(body) - ROW2_DAT) // PAGE:
        raise PatchError("changes span more than one 16 KiB stream page")
    for name, (stored, computed) in section_sums(patched_raw).items():
        if stored != computed:
            raise PatchError(f"{name} checksum would be rejected by the updater")
    rep["checksum_section1"] = f"{section_sums(patched_raw)['section1'][0]:08x}"
    view_s = bytes(b ^ 0xFF for b in stock_raw)
    view_p = bytes(b ^ 0xFF for b in patched_raw)
    for name, off, size, enc, addr, dsize, sha in x10fw.REGIONS:      # every other region still hashes as stock
        if name == "row-2":
            continue
        blob = view_p[off:off + size]
        if enc == "method4":
            blob = x10fw.decode_method4(blob)
        if hashlib.sha256(blob).hexdigest() != sha:
            raise PatchError(f"{name} no longer matches the official image")
    s_stream = view_s[ROW2_DAT:ROW2_DAT + ROW2_SIZE]
    p_stream = view_p[ROW2_DAT:ROW2_DAT + ROW2_SIZE]
    if p_stream[:20] != s_stream[:20]:
        raise PatchError("stream header changed")
    stock_out = x10fw.decode_method4(s_stream)
    if hashlib.sha256(stock_out).hexdigest() != ROW2[6]:
        raise PatchError("stock row-2 does not match the official image")
    out_a = x10fw.decode_method4(p_stream)          # reference decoder
    out_b = strict_decode(p_stream)                 # page-fed decoder with stock-shape rules
    if out_a != out_b:
        raise PatchError("the two decoders disagree")
    if strict_decode(s_stream) != stock_out:
        raise PatchError("strict decoder rejects the stock stream (rules are wrong)")
    want = patched_output(stock_out)
    if out_a != want:
        bad = next(i for i in range(len(want)) if out_a[i] != want[i])
        raise PatchError(f"decoded image differs from the intended patch at {bad + ROW2_ADDR:#010x}")
    words = [(i + ROW2_ADDR) for i in range(0, len(want), 4) if want[i:i + 4] != stock_out[i:i + 4]]
    if words != sorted(a for a, *_ in PATCHES):
        raise PatchError("decoded image differs from stock in unexpected words")
    rep["decoded_words_changed"] = [f"{w:#010x}" for w in words]
    rep["decoded_row2_sha256"] = hashlib.sha256(out_a).hexdigest()
    rep["patched_dat_sha256"] = hashlib.sha256(patched_raw).hexdigest()
    return rep


def load_stock(path) -> bytes:
    raw = Path(path).read_bytes()
    if len(raw) != x10fw.DAT_SIZE or hashlib.sha256(raw).hexdigest() != x10fw.DAT_SHA256:
        raise PatchError("input is not the official X10 2.01 update (size or SHA-256 mismatch)")
    return raw


def main(argv) -> int:
    if len(argv) != 4 or argv[1] not in ("build", "verify", "ram", "restore"):
        print(__doc__)
        return 2
    try:
        stock = load_stock(argv[2])
        if argv[1] == "restore":
            out = build_restore(stock)
            if hashlib.sha256(out).hexdigest() != RESTORE_SHA256:
                raise PatchError("restore build is not byte-identical to the pinned file")
            Path(argv[3]).write_bytes(out)
            print(f"restore file written: official 2.01 contents labelled 2.03, sha256 {RESTORE_SHA256}")
            return 0
        if argv[1] == "ram":
            image = x10fw.flat_image(bytes(b ^ 0xFF for b in stock))
            for addr, old, word, name in PATCHES:
                if struct.unpack_from("<I", image, addr)[0] != old:
                    raise PatchError(f"{addr:#010x}: unexpected stock word")
                struct.pack_into("<I", image, addr, word)
            Path(argv[3]).write_bytes(image)
            print(f"patched RAM image written ({len(image)} bytes) - analysis only, not flashable")
            return 0
        if argv[1] == "build":
            patched, _, _, stats = build_dat(stock)
            rep = check(stock, patched)
            rep.update(reencode=stats, stock_dat_sha256=x10fw.DAT_SHA256,
                       patches=[{"address": f"{a:#010x}", "old": f"{o:08x}", "new": f"{n:08x}", "what": w}
                                for a, o, n, w in PATCHES])
            if PATCHED_SHA256 and rep["patched_dat_sha256"] != PATCHED_SHA256:
                raise PatchError("build is not byte-identical to the pinned patched image")
            outdir = Path(argv[3])
            outdir.mkdir(parents=True, exist_ok=True)
            (outdir / "FPUPDATE.DAT").write_bytes(patched)
            (outdir / "build_report.json").write_text(json.dumps(rep, indent=2) + "\n")
            print(json.dumps(rep, indent=2))
            print("\nBUILT. Tested on one camera only. Read RISK_AND_ROLLBACK.md before installing.")
            return 0
        patched = Path(argv[3]).read_bytes()
        rep = check(stock, patched)
        if PATCHED_SHA256 and rep["patched_dat_sha256"] != PATCHED_SHA256:
            raise PatchError("file passes the structural checks but is not the pinned build")
        print(json.dumps(rep, indent=2))
        print("verify: OK (offline checks only)")
        return 0
    except (PatchError, x10fw.FirmwareError) as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
