# X10 research: source manifest and first findings

Date: 2026-12-07. Evidence level for everything below: DOCUMENTED BY THIRD PARTY (read from public repos). Nothing here was observed on an X10 or verified against the firmware binary, which has not been acquired.

## Pinned sources

| Repo | Commit | Commit date | License |
|---|---|---|---|
| justjake/fujimod | cb824f4e0acda2746c6f264833596086c3147975 | 2026-12-06 | GPL-2.0 |
| fujihack/fujihack | 3f14615cf0c92e8a9d35aca00f67bb8f4733b2b3 | 2026-11-07 | GPL-3.0 |
| tiredboffin/fffw | ccee949884a6dad10095231441e4d608c10e59f0 | 2026-10-19 | MIT-style (LICENSE.md) |
| EnglandLobster/fujifilm-firmware-tools | 3500e34ee4df799042356ea9db73f46b44bfdfa9 | 2026-10-29 | MIT |

## Finding 1: fujimod now catalogs X10 firmware 2.01 (handoff section 5 is outdated)

Files: catalog/firmware-versions.generated.json, catalog/recovery/recipes.generated.json, catalog/recovery/green-led.generated.json

- firmware_id x10-201, public version 2.01, internal version 1.81, generation "exr"
- FPUPDATE.DAT size 25,887,752 bytes
- SHA-256 bfa394d40b7e9cdda2fd78ac1e5ebe21dbe1e41dbb1d6cc615b88d6c10295897 (use to verify any copy the owner obtains)
- Boot ROM: 16,384 bytes at 0x80000000, SHA-256 7dc7e332...; a fujimod test asserts it is identical to the X-Pro1 3.82 boot ROM

Claimed load plan (DAT offset -> load address, encoding, decoded size):

| Region | DAT offset | Address | Encoding | Decoded size |
|---|---|---|---|---|
| SD header parts | 0x25c | n/a | raw | 512 |
| loader | 0x825c | 0x0 | raw | 262,144 |
| kernel-0 | 0x4825c | 0x40000 | raw | 53,952 |
| kernel-1 | 0x5825c | 0xd0000 | raw | 53,920 |
| section-table | 0xc825c | 0x5a4000 | raw | 1,024 |
| row-0 | 0xcc25c | 0x5a4400 | method4 | 2,004,352 |
| row-2 | 0x1c025c | 0xde0000 | method4 | 7,244,576 |
| row-6 | 0x77425c | 0x130000 | raw | 1,909,924 |
| row-7 | 0xcb025c | 0x344000 | raw | 480,848 |

BSS: row-1 at 0x78d980 (3,190,176), row-4 at 0x14c8ae0 (2,792,000). Entry 0.

Implications:
- The "method 4" compression hypothesis in the handoff is corroborated by a second source. Still to confirm on the binary.
- Stock GPIO for the green LED is recorded as port 15.

## Finding 2: fujimod's X10 SD-boot recipe is incomplete

- recipe "missing": "five-word EXR stock updater acceptance", "version-independent stock updater acceptance"
- updater, sd_boot_combination, firmware_update, file_api, cold_start: all null
- 11 of 12 analysis tables are "unavailable" (bulk, card-files, controls, facts, first-start, flash, progress, service, settings, state, ui_setting_names); only "versions" is available
- ff80_limits locator: "usb_service_debug_dispatch: 0 candidates, 0 verified results"
- Conclusion at the time: no tested X10 SD boot, and fujimod's analysis did not locate the FF80 service dispatcher in this firmware.
- CORRECTION (2026-12-07, after decoding the firmware): the FF80 service mode IS present in X10 2.01. OBSERVED in code: USB descriptor 04CB:FF80 at 0x013F5A24, boot check in sub_005A9B7C (UP + full shutter press + USB cable at power-on selects boot mode 0xB), vendor dispatcher sub_00EEEC50 with commands 0x150000, 0x1A0000, 0x1A0001, 0x1A0002, 0x450006, 0x550001, 0x580000, 0x660002, 0x760001. There is no 0x200001 debug RAM command on this model. Never exercised on hardware.

## Finding 3: fffw

- ffraw/IOP-codes.yaml: X10 IopCode FF8LY903, SensorDesc "EXR-CMOS T8LY9 2/3 12M" (X-S1 FF8LY906, XF1 FF8LY909)
- README: ffun DAT-to-ELF conversion claims support "starting from EXR processor (for e.g XF1)"; ARM portions only
- README: SD updater runner "partially tested only on XE2"
- No X10-specific FF80 confirmation

## Finding 4: fujihack

- model/ headers: hs20exr_104, xf1_101, xa1_150, xa2_130, xpro1_382, xt10_131, xt20_210, xt2_440, xt4_150, z3_102. No X10.
- hs20exr_104.h (a 2011 EXR CMOS sibling) comments that custom firmware worked there by reversing a word in FPUPDATE.DAT, and that a printim code-injection hook works. Useful as a structural comparison only; no address carries over.

## Finding 5: EnglandLobster/fujifilm-firmware-tools

- Decodes 20-byte framed FFLZ sections; validated on X-T4, X100V, X-T5
- Earlier guess (wrong): that this FFLZ decoder would not apply to the X10's "method4" regions.
- CORRECTION (2026-12-07): method 4 uses the same 20-byte header and the same token format as FFLZ. The only difference on this generation is that the header's packed size INCLUDES the 20 header bytes, which is why this tool rejects the X10 streams as written. scripts/x10fw.py decodes both streams and reproduces fujimod's published SHA-256 values.

## Open items

- Firmware binary not acquired. Fujifilm's download terms restrict reverse engineering; owner decision pending.
- Installed firmware version on the camera unknown.
- Movie-still (MENU/OK during recording) test not yet run.
