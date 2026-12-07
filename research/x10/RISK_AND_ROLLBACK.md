# Risk register, install procedure and rollback

The patched update has been installed on ONE camera (2026-12-07): it booted and works. Installing it is a
permanent firmware write until you install the restore file.
The owner's standing rule applies: nothing gets flashed without the owner's explicit decision.
This file exists so that decision can be made with the facts in hand.

## What is known and what is not

| Item | Level | Notes |
| --- | --- | --- |
| The updater accepts the file | OBSERVED offline | Its validation is: type word 4, size checks, three additive checksums. The camera's own checksum routine, run in an emulator, accepts the patched file. No signature. |
| Same version is refused, any other version accepted | OBSERVED | The dialog `sub_00E8518C` refuses only an equal version; confirmed on the camera. Hence the 2.02 and 2.03 labels. |
| The camera boots the patched image | OBSERVED on one camera | Only one 16 KiB page of the compressed main image differs, re-encoded with token shapes the stock stream uses hundreds of thousands of times. The decompressor is a hardware block (driver at 0x00020000 in the loader), so its behaviour cannot be read from code. This is the main residual risk. |
| Stills expose correctly | OBSERVED on one camera, up to about 1/20 s | The patch enables the factory's own electronic-shutter path. Sensor behaviour is not observable offline. |
| Recovery if the camera does not boot | NOT AVAILABLE | The updater lives in the main image. If that image does not start, the normal update procedure cannot run. A boot-ROM SD boot exists on this processor family (`ffsys.bin`, `ffboot.bin`, `ffuser.bin`, per fujimod), but the X10 button combination is unknown and nobody has demonstrated it on an X10. Treat a failed boot as a dead camera. |
| Settings after any update | OBSERVED / INFERRED | After writing, `sub_00F4F8E8` resets the configuration block and then restores 97 listed ranges (calibration and user data) plus 0x13800..0x1CDFF from the old values (OBSERVED). That the reset loads the default table stored in the update at flash 0x88000 is INFERRED. The official file behaves the same way. |

## Worst case

A USD 62 camera that already cannot take stills stops booting. Movie mode, which works today, would be lost too.
The interrupted-update risk (battery, card removal) is the same as for any official update.

## Before any firmware change (zero risk, do these first)

1. Movie workaround: record a short 1080p clip and run `scripts/mov_frames.py CLIP.MOV out`. That gives correctly
   exposed 2 MP stills today.
2. Try the stock modes that issue shutterless requests: motion panorama, Pro Low-Light (Adv. mode), the burst
   modes, and custom white balance capture. If one of them exposes correctly, it both helps now and shows that
   electronic exposure works on this body.
3. Look into the lens while shooting at f/11: does the iris close, do shutter blades flick? Note it down. It decides
   how useful a shutter-only fix can be.

## Install

1. Charge the battery fully. Format an SD card in the camera.
2. Build the patched file and the restore file from the official 2.01 download. Keep the restore file on a second card.
3. Check the hash: `shasum -a 256 FPUPDATE.DAT` must print
   `05f80324e98696f0abae70d3ad3eeb8086d50211cf603697908778e83e70bcc3`.
   Copy it to the card root under the exact name `FPUPDATE.DAT`. Hold DISP/BACK, switch on, confirm the update.
4. Do not switch off or touch the controls during writing. Fujifilm's update page says it can take up to about 5 minutes.
5. Run the test plan in PATCH_SPEC.md section 6.

## Rollback

Install the restore file (`x10patch.py restore`, official contents labelled 2.03) with the same procedure.
The official 2.01 file itself is refused as "already installed", because the patched camera still reports 2.01.

## Stop conditions

- The hash does not match: do not install.
- The camera shows the lens or zoom error during boot more often than before: stop, the fault is spreading.

## Legal note

Fujifilm's firmware download terms restrict reverse engineering. Repair and interoperability exceptions differ by
country. This is not legal advice. Keep the official and the patched binaries private. The scripts and notes in
this kit contain no Fujifilm code.

## Safety

Do not open the camera to "help" the shutter. The flash capacitor can hold a dangerous charge after the battery
is removed. Lens flex replacement is a job for someone equipped for it.
