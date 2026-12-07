# X10 2.01 electronic-shutter patch: specification

Status: verified offline, then installed on one X10 on 2026-12-07. It installed, booted, and stills exposed
correctly at normal shutter speeds. As predicted, exposures longer than about 1/20 s all come out the same.
One camera is not a population: read RISK_AND_ROLLBACK.md before installing.

Applies only to the official X10 firmware 2.01 update, SHA-256
`bfa394d40b7e9cdda2fd78ac1e5ebe21dbe1e41dbb1d6cc615b88d6c10295897`.
Output of `scripts/x10patch.py build` (labelled 2.02), SHA-256
`05f80324e98696f0abae70d3ad3eeb8086d50211cf603697908778e83e70bcc3`.
Restore file (`restore`, official contents labelled 2.03), SHA-256
`485732cb0bfceb202030ea20a8d7933f19608a2b2b224ddbb7f288b5eb4458dc`.

Evidence levels used below: OBSERVED (read in this exact binary, or produced by running the tools here),
DOCUMENTED (taken from a named third-party source), INFERRED (reasoned from observed code, not demonstrated),
UNVERIFIED (needs the camera).

## 1. What the stock firmware does for a still (OBSERVED)

1. The image-device task runs a "main exposure" state machine (command 0x352C, table 0x01407C64).
2. `sub_01294E28` picks a sensor mode from a 6 x 5 table at 0x013EADEC: six record-type groups, five variants each.
   Per-mode attributes live at 0x013EC00C (8 bytes per mode; byte 4 bits 0..1 = shutter type).
   In normal shooting the variant is 1: an exposure-only register set (10, 11, 14..17), shutter type 1,
   where the sensor is reset globally and the exposure is ended by the mechanical shutter.
3. `sub_01293EDC` fills the exposure request: shutter event type 1 and "mechanical" flag 1, unless the request
   kind is 3. A hardware timed event then closes the shutter (channels at MMIO 0xFFF100A0 + n * 0x20).
4. The sensor is switched to a readout mode and read with the shutter closed. For long exposures
   `sub_01293F5C` may add a dark-frame exposure, again relying on the closed shutter.

If the shutter does not close, every row keeps integrating until it is read. That matches the reported symptom:
heavy overexposure in stills, normal exposure in live view and movies, which never use the shutter.

## 2. The firmware already contains an electronic-shutter still path (OBSERVED)

In factory adjustment mode (flag at 0x007C12A0, read by `sub_0069E480`) with configuration byte 0xA9 = 2:

| Routine | Normal shooting | Adjustment mode, 0xA9 = 2 |
| --- | --- | --- |
| `sub_01293EDC` | shutter event type 1, mechanical = 1 | event type 6 (none), mechanical = 0 |
| `sub_01294E28` | variant 1: e.g. mode 22, register set 10, shutter type 1 | variant 3 or 4: e.g. mode 24 or 25, register set 0, shutter type 2 |
| `sub_01293F5C` | may select a dark frame, kind becomes 1 or 2 | dark-frame mode 0, kind 0 |

Shutter type 2 modes reuse the readout register sets (0..5). `sub_01299CA4` programs them as a plain rolling
exposure: shutter register = frame length - 12 - exposure (code at 0x0129A364..0x0129A3C4), with none of the
global-reset or shutter-lag calibration used by the mechanical types. A scan of both code regions for
`get_param(0xA9)` calls finds only these three routines, the alternative start handler `sub_01295B88` (value 3)
and a jig capture path (0x01290EC8).

## 3. The patch (three instruction words in row-2)

| Address | Stock | Patched | Effect |
| --- | --- | --- | --- |
| 0x01293EF0 | `0A000007` beq 0x1293F14 | `0A00000C` beq 0x1293F28 | Outside adjustment mode, always take the "no mechanical shutter event" exit. |
| 0x01294E78 | `0A000009` beq 0x1294EA4 | `0A000003` beq 0x1294E8C | Outside adjustment mode, always choose variant 3 (or 4 for exposures of half a second and longer): the electronic modes. |
| 0x012945F4 | `E3093F88` movw r3,#0x9F88 | `EAFFFFF4` b 0x12945CC | For requests of kind 0 (ordinary single shots), take the factory branch that sets dark-frame mode 0 and kind 0. Requests of kind 2 and 3 keep stock behaviour. |

Both `beq` instructions follow `cmp r0,#0` on the adjustment flag, so they are taken whenever the camera is not in
factory adjustment mode. Behaviour inside adjustment mode is unchanged. No other code branches to the three
addresses (scanned all B/BL targets in both code regions).

Nothing else changes: autofocus, zoom, iris drive, AE, EXR processing, RAW and JPEG paths, movie mode and the
updater are untouched. The mechanical shutter is simply never commanded during a still.

## 4. What was verified offline (OBSERVED, by running the tools)

`python3 -I scripts/x10emu.py FPUPDATE.DAT` executes the real firmware routines in an ARM emulator:

- `sub_01293EDC`, normal mode: stock gives event type 1 / mechanical 1 for kinds 0..2; patched gives event type 6 /
  mechanical 0 for all kinds. In adjustment mode both images behave identically for 0xA9 = 2, 3 and 4.
- `sub_01294E28`, normal mode: stock selects modes 22, 27, 34, 39, 44, 49 (shutter type 1); patched selects
  24/25, 29/30, 36/37, 41/42, 46/47, 51/52 (shutter type 2). Stock in adjustment mode with 0xA9 = 2 selects mode 24,
  the same mode the patched image selects in normal mode.
- `sub_01293F5C` fragment: kind 0 always ends with kind 0 and dark-frame mode 0; kinds 2 and 3 match stock.
- The updater's own checksum routine `sub_00F4FAB0` returns 0 (accept) for the official file and for the patched
  file, and 5 (reject) for the patched file with one bit flipped.

`python3 -I scripts/x10patch.py verify STOCK PATCHED` proves about the file itself:

- Same size as stock. 1344 bytes differ: the version label at 0x208 (1 becomes 2), 1 byte of the checksum word at
  0x20C (0x38261731 becomes 0x382617F6) and 1342 bytes inside DAT 0x466B4F..0x46787A, all within one 16 KiB page of the row-2 stream.
- Every other region (loader, both kernels, section table, row-0, row-6, row-7) still matches its official SHA-256.
- Two independent decoders (a reference decoder and a page-fed strict decoder) expand the patched stream to the
  same image, which differs from stock in exactly the three words above.
- The strict decoder enforces every structural property measured on the stock streams: no token crosses a 16 KiB
  stream page, literal runs of 1..127 bytes, copy distance 3..2047, copy never overlapping its own output.
  All 495 re-encoded tokens are literal runs of 1..20 bytes or copies of 3..15 bytes at distance 4..2024.
- The build is deterministic (two builds, identical SHA-256).

Not run: a third-party decoder cross-check. The sandbox blocked executing cloned third-party code. It can be run
on any normal machine and is not needed for the result above.

## 5. Expected behaviour and limits (INFERRED unless marked)

- Exposure is a rolling electronic shutter over the still readout. Fast subject or camera motion will skew.
  At full resolution the readout frame is 2221 lines at 20.03 frames per second (table 0x013EBB20, OBSERVED),
  so top-to-bottom skew is up to about 50 ms.
- Longest exposure is about one readout frame: roughly 1/20 s at full resolution (clamp at 0x0129A398, OBSERVED).
  Slower shutter speeds will be recorded as set but exposed for about 1/20 s, so they come out dark.
  Keep the shutter speed at 1/30 s or faster and raise ISO instead.
- Flash will not sync with a rolling shutter. Keep the flash down.
- Dark-frame subtraction is off for ordinary shots, as in the factory mode.
- The shutter counter is not incremented (the stock code only counts mechanical events).
- If the iris is also dead (same flex cable), the camera still assumes the aperture it asked for. Shoot wide open
  (f/2 at wide, f/2.8 at tele) in A or M so the assumption is true. The X10 limits its fastest shutter speed at
  wide apertures (a leaf-shutter rule that the exposure program still applies), so strong daylight at f/2 may
  still overexpose until the lens is repaired. That limit was not patched.
- Some burst, panorama, multi-frame and one-push white balance requests are issued with kind 3 (OBSERVED in the
  recording state machines), which already skips the shutter event in stock. With the patch they also get the
  electronic sensor modes. UNVERIFIED and the most likely place for surprises.
- Whether the first readout frame after the mode switch carries the intended exposure is UNVERIFIED. It is the
  factory's own combination, which is the reason to expect it to work.

## 6. On-camera test plan (after an authorised install)

1. Daylight, ISO 100, mode A at the widest aperture, flash down. Shoot 1/1000, 1/250, 1/60, 1/30.
   Pass: histogram near what live view showed; no bright gradient from top to bottom.
2. Same scene at f/5.6 and f/11. If exposure rises with the f-number, the iris is not moving.
3. JPEG L 4:3, then RAW, then EXR SN and DR modes.
4. Zoom to 112 mm and repeat step 1 (the fault was focal-length dependent).
5. Burst, panorama and Pro Low-Light: check for hangs. Battery pull is the recovery for a hang.
6. Record what fails. Installing the restore file (official contents labelled 2.03) restores stock behaviour.

## 7. Version labels (OBSERVED in code, confirmed on the camera)

The update dialog `sub_00E8518C` refuses a file only when its version equals the installed one (message 0x59;
the camera showed "latest firmware already installed" for both the official file and an unrelabelled patched
build). Higher and lower versions both pass, and BCD digits are checked (major and minor <= 0x99, low nibble
<= 9). The installed version comes from `sub_005E3098`: configuration bytes 0x204/0x205 when byte 0x206 is 0xFF,
otherwise the constant 2.01 in code, which is the factory default. So a 2.02 label always installs, and the
patched camera keeps reporting 2.01, which is why rollback uses a 2.03-labelled copy of the official contents.
