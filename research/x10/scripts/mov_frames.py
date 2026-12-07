#!/usr/bin/env python3
"""Pull still frames out of an X10 movie clip. Works today, needs no firmware change.

The X10 exposes correctly in movie mode because movies never use the mechanical
shutter. This script turns a short 1080p clip into full-resolution stills and,
by default, keeps only the sharpest frames.

    python3 mov_frames.py CLIP.MOV OUT_DIR            # keep the 5 sharpest frames
    python3 mov_frames.py CLIP.MOV OUT_DIR --keep 12
    python3 mov_frames.py CLIP.MOV OUT_DIR --all      # keep every frame
    python3 mov_frames.py CLIP.MOV OUT_DIR --start 2.5 --duration 1.0

Needs ffmpeg on the PATH (macOS: brew install ffmpeg). Sharpness ranking uses
only ffmpeg and the Python standard library.
"""
from __future__ import annotations

import argparse
import shutil
import subprocess
import sys
from pathlib import Path


def run(cmd):
    proc = subprocess.run(cmd, capture_output=True)
    if proc.returncode != 0:
        sys.exit(f"ffmpeg failed:\n{proc.stderr.decode(errors='replace')[-800:]}")
    return proc


def sharpness_scores(clip: Path, start, duration, width=480):
    """One score per frame: mean absolute horizontal+vertical gradient of a small grey copy."""
    cmd = ["ffmpeg", "-v", "error"]
    if start is not None:
        cmd += ["-ss", str(start)]
    cmd += ["-i", str(clip)]
    if duration is not None:
        cmd += ["-t", str(duration)]
    height = width * 9 // 16
    cmd += ["-vf", f"scale={width}:{height}", "-pix_fmt", "gray", "-f", "rawvideo", "-"]
    data = run(cmd).stdout
    size = width * height
    scores = []
    for n in range(len(data) // size):
        frame = memoryview(data)[n * size:(n + 1) * size]
        total = 0
        for y in range(8, height - 8, 4):                 # sample every 4th row, skip the borders
            row = frame[y * width:(y + 1) * width]
            below = frame[(y + 1) * width:(y + 2) * width]
            total += sum(abs(row[x] - row[x + 1]) + abs(row[x] - below[x]) for x in range(8, width - 8, 2))
        scores.append(total)
    return scores


def main() -> int:
    ap = argparse.ArgumentParser(description="Extract stills from a movie clip.")
    ap.add_argument("clip", type=Path)
    ap.add_argument("out", type=Path)
    ap.add_argument("--keep", type=int, default=5, help="number of sharpest frames to keep (default 5)")
    ap.add_argument("--all", action="store_true", help="keep every frame")
    ap.add_argument("--start", type=float, help="start time in seconds")
    ap.add_argument("--duration", type=float, help="length in seconds")
    ap.add_argument("--png", action="store_true", help="write PNG instead of high-quality JPEG")
    args = ap.parse_args()
    if not shutil.which("ffmpeg"):
        sys.exit("ffmpeg not found. macOS: brew install ffmpeg")
    if not args.clip.is_file():
        sys.exit(f"no such file: {args.clip}")
    args.out.mkdir(parents=True, exist_ok=True)
    ext = "png" if args.png else "jpg"
    quality = [] if args.png else ["-q:v", "1", "-qmin", "1"]
    base = ["ffmpeg", "-v", "error", "-y"]
    if args.start is not None:
        base += ["-ss", str(args.start)]
    base += ["-i", str(args.clip)]
    if args.duration is not None:
        base += ["-t", str(args.duration)]
    if args.all:
        run(base + ["-vsync", "0", *quality, str(args.out / f"{args.clip.stem}_%05d.{ext}")])
        print(f"wrote {len(list(args.out.glob(f'{args.clip.stem}_*.{ext}')))} frames to {args.out}")
        return 0
    scores = sharpness_scores(args.clip, args.start, args.duration)
    if not scores:
        sys.exit("no frames decoded")
    best = sorted(sorted(range(len(scores)), key=lambda i: -scores[i])[:max(1, args.keep)])
    select = "+".join(f"eq(n\\,{i})" for i in best)
    run(base + ["-vf", f"select='{select}'", "-vsync", "0", *quality, str(args.out / f"{args.clip.stem}_best_%02d.{ext}")])
    print(f"{len(scores)} frames scanned; kept frames {best} (0-based) in {args.out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
