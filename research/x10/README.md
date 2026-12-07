# X10 2.01: electronic-shutter stills for bodies with a failed shutter

A common X10 fault (usually the lens flex cable) leaves the mechanical shutter unable to close. Live view and
movies look normal, but every still is heavily overexposed. This directory contains a firmware patch that makes
the X10 take stills with its electronic rolling shutter instead, plus the research behind it.

Status: installed on one X10 on 2026-12-07. It installed, booted and took correctly exposed stills. Exposures
longer than about 1/20 s all come out the same (the electronic path is limited to one sensor readout frame).

No DAT, ROM, memory image or other Fujifilm binary is included. You supply the official 2.01 update and the
scripts check it by SHA-256 before touching it.

## Use

```sh
pip install unicorn            # only for the emulator checks
python3 -I scripts/x10fw.py verify FPUPDATE.DAT                    # official 2.01, sha256 bfa394d4...10295897
python3 -I scripts/x10patch.py build FPUPDATE.DAT out              # out/FPUPDATE.DAT, labelled 2.02
python3 -I scripts/x10patch.py restore FPUPDATE.DAT restore.DAT    # official contents labelled 2.03
python3 -I scripts/x10emu.py FPUPDATE.DAT                          # runs the patched routines and the updater checksum
```

Copy `out/FPUPDATE.DAT` to the card root, hold DISP/BACK and switch on. To undo, install `restore.DAT` renamed to
`FPUPDATE.DAT`. The official 2.01 file is refused while 2.01 is installed (see below). Read
[RISK_AND_ROLLBACK.md](RISK_AND_ROLLBACK.md) first.

Shooting with the patch: keep the shutter at 1/30 s or faster, flash down, expect rolling-shutter skew on fast
motion. If the iris is dead too, shoot wide open.

Without any firmware change, `scripts/mov_frames.py CLIP.MOV out` pulls the sharpest 1080p stills from a movie.

## The patch

Three instruction words in row-2, chosen so normal shooting takes the decisions the firmware already takes in
factory adjustment mode with configuration byte 0xA9 = 2. Details and evidence in [PATCH_SPEC.md](PATCH_SPEC.md).

| Address | Change | Effect |
| --- | --- | --- |
| 0x01293EF0 | `beq 0x1293F14` to `beq 0x1293F28` | no mechanical shutter event |
| 0x01294E78 | `beq 0x1294EA4` to `beq 0x1294E8C` | electronic sensor mode variant (shutter type 2) |
| 0x012945F4 | `movw r3,#0x9F88` to `b 0x12945CC` | no dark-frame exposure for ordinary shots |

Only the tokens of the method-4 stream that produce or copy from those bytes are re-encoded, each at its original
length, inside one 16 KiB stream page. All new tokens stay inside the shapes the stock stream uses. Everything
else in the file is byte-identical to the official update except the checksum word and the version label.

## Findings that may be useful to fujimod

- **Method 4 is FFLZ.** Same 20-byte header and tokens; on this generation the header's packed size includes the
  20 header bytes. The loader confirms it (`remaining = packed - consumed - 0x14`, `sub_00020980`). No token
  crosses a 16 KiB page in the stock streams. Decompression is a hardware engine (driver at 0x00020000).
- **Update file (type 4).** Header checksum at 0x20C = `~sum(byte ^ 0xFF)` over section 1 (the flash image).
  Sections 2 and 3 use `~sum(byte)`. No signature. Routines `sub_00F4FF54`, `sub_00F4FBC8`, `sub_00F4FAB0`.
- **Version check.** The update dialog (`sub_00E8518C`) refuses only an equal version, so downgrades and
  relabelled files install. Versions must be BCD. The installed version reads from configuration bytes
  0x204/0x205 when 0x206 is 0xFF, otherwise from the constant 2.01 in code (`sub_005E3098`). Confirmed on the
  camera: the official 2.01 file and an unrelabelled patched file were both refused as already installed.
- **Configuration across updates.** Section 2 lists 97 (offset, count) ranges and section 3 one range
  (0x13800, 0x9600) that survive an update; everything else is reset. Defaults live at flash 0x88000.
- **FF80 service mode exists on the X10.** Descriptor 04CB:FF80 at 0x013F5A24, entered with UP + full shutter
  press + USB cable at power-on (`sub_005A9B7C`). Dispatcher `sub_00EEEC50`: 0x150000, 0x1A0000, 0x1A0001,
  0x1A0002 (config size/read/write), 0x450006, 0x550001, 0x580000, 0x660002 (firmware upload), 0x760001.
  No 0x200001 debug command. Never exercised.
- **Factory facilities** gated by configuration bytes: 0x80 app80 commands, 0xA2 automation script
  `A:\DCAA\auto_act.scr`, 0xA9 capture sub-mode, 0xB6 timing-generator override files `A:\TGKAI\*.txt`,
  0xAB1C hidden RawDebug / WBManualSetting / EEPROMSetting screens.
- More addresses, tables and the update header layout are in [symbols.json](symbols.json).

## Not known

- The SD boot button combination for the X10 (the catalog recipe has none).
- Behaviour of burst, panorama and multi-frame modes with the patch (they use exposure kind 3).
- Whether the roughly 1/20 s limit can be lifted by lengthening the readout frame.

## Files

| File | Purpose |
| --- | --- |
| `scripts/x10fw.py` | Verify and unpack the official update (read-only) |
| `scripts/x10patch.py` | Build and verify the patched and restore files |
| `scripts/x10emu.py` | Emulate the patched routines and the updater checksum (unicorn) |
| `scripts/mov_frames.py` | Sharpest stills from a movie clip (ffmpeg) |
| `scripts/x10db.py`, `x10q.py`, `decomp.py`, `*stm.py` | Disassembly index, queries, decompiler wrapper, state-machine dumpers (capstone, numpy, angr) |
| `SOURCES.md` | Third-party sources consulted, pinned commits, corrections |
