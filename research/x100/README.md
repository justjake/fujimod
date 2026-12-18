# X100 (EXR, firmware 2.11): SD-card boot

The original X100 boots its stock 2.11 firmware from the SD card to the normal
UI with the files built here. Card-only: nothing is written to internal flash,
and AUTOMATIC/autostart mode is not used. Tested on one camera.

The build starts from FujiMod's own `x100-211` startup card and changes two
things: the loader (`ffboot.bin`) and how the firmware reads its installed
data (a RAM mirror instead of runtime card reads).

## Build

Inputs: your own X100 2.11 `FPUPDATE.DAT` (SHA-256
`ee1895d639ee6c64fff118a9fe4bab3dc821b145bbfa381110ff678a3ddc8998`). Nothing
from Fujifilm is included here.

```sh
cargo build --release -p fujimod-recovery --bin fujimod-sd-card
target/release/fujimod-sd-card sd-boot-v1-startup x100-211 FPUPDATE.DAT base/
python3 research/x100/x100_card.py --marker base/ card/
```

Copy `card/ffsys.bin`, `card/ffboot.bin` and `card/ffuser.bin` to the card
root. Do not put `FPUPDATE.DAT` on the card. `--marker` changes the menu title
"SHOOTING MENU" to "FUJIMOD  MENU" (English UI) so you can see that the camera
runs the card's firmware; leave it out for a stock-looking UI.

`x100_card.py` checks the base files and the result by SHA-256. Expected
output:

| File         | SHA-256                                                            |
| ------------ | ------------------------------------------------------------------ |
| `ffsys.bin`  | `0a38109bc0e7439049c8c565daf472f413d569d00b108ddc1a0edc9bbbe4f0d9` |
| `ffboot.bin` | `9ddef5424a9fd8619ebba079e9cced6b7ccc91ed8372a2b04d54430eec2406ae` |
| `ffuser.bin` | `119272e1544282e34c239633cf4e438ed84845bf3780d0bbf06a9649a4ebbbf2` |

(`ffuser.bin` without `--marker`:
`e58133d6c32bb22a56386181ea6ffd7c50a0893ff5fad83b2c06d301eb72c57d`.)

`python3 test_x100_card.py` reassembles `ffboot.S` and `flashmirror.S` with
clang/ld.lld/llvm-objcopy and checks they match the bytes the builder uses.

## Booting

- Card: SDHC, 32 GB or smaller, FAT32 (the 2011 ROM does not read SDXC).
  Write-protect is not needed.
- Hold **Fn + command-lever press** while switching on. Loading the 49 MB
  `ffuser.bin` takes about a minute with the screen dark; then the camera
  starts normally.

## Boot ROM behaviour

- `ffboot.bin` is loaded raw at address 0 and entered at offset 0. The
  exception vectors at 0 are live inside the image.
- File API: open `0x80001a74` (r0 = name), read `0x80001b38`
  `(dest, len <= 0x8000, &u16 count)`, both return 0 on success.

## Loader (`ffboot.S`)

1. Mask IRQs before anything else.
2. Copy the loader to SRAM `0xfff00800`, then invalidate the I-cache
   (`mcr p15,0,r0,c7,c5,0`) before jumping to the copy.
3. Keep the ROM's stack pointer. Setting `sp = 0xfff01ff8` makes ROM `open()`
   data-abort (PC `0x80001690`, DFAR `0xfff01fdc`).
4. Do not read `0xfff00000` (no `*(*(fs)) + 0x20 == size` check).
5. Load all of `ffuser.bin` to `0x40000000` in `0x8000` chunks, checking each
   returned count.
6. Invalidate the I-cache again and enter the pre-start routine at `0x2c800`,
   which ends by entering the firmware at **`0x20000`**, not 0. At ROM time
   address 0 still holds `ffboot.bin`; the firmware's reset handler is at
   `0x20000` (the reset vector word at image offset `0x20`), and `0x20000`
   aliases `0x40020000`.

The loader also carries green-lamp error reporting (blink codes are listed at
the top of `ffboot.S`). It is not needed to boot and is kept so the bytes are
the ones that booted the camera.

## Flash mirror (`flashmirror.S`)

FujiMod appends the firmware's installed data to `ffuser.bin` (file offset
`0xed5900`, `0x2048268` bytes) and reads it at runtime through a reader at
`0x2000` that calls the ROM file API. On the X100 that cannot work:

- Stage 1 zeroes `0x1800`-`0x3fff` at reset and uses it for stacks.
- Once the stock firmware runs, ROM `open()` does not return.

What works is serving the data from RAM:

- **Pre-start** (`0x2c800`, in padding of the RAM image): copy
  `0x40ed5900` to `0x4b000000`, pad with `0xff` to `0x204c000` bytes, store a
  32-bit word sum per 16 KiB page at `0x4affc000`, then jump to `0x20000`.
- **Read hook**: replace the body of the app's flash-read function at
  `0x7aef10` (r0 = first page, r1 = page count, r2 = dest; 16 KiB pages;
  returns 0) with a copy from `0x4b000000 + (page << 14)`. It checks the page
  range and each page's sum first, and blinks `1 1` / `1 2` on the lamp if
  either is wrong.

RAM at `0x40000000` is at least 256 MB. The firmware did not touch
`0x4affc000`-`0x4d04c000` in testing (the per-page sums never tripped), and
the mirror stays valid while the camera runs.

FujiMod's stage-1 edits (`0x20a98`, `0x20b30`, `0x20da4` to `mov r0, #0`)
are kept as they are.

## Firmware layout notes

- ARMv7-R with MPU, two cores (core id: `mrc p14,0,r1,c2,c0,0` == `0x4003`).
- Stage 1 at `0x20000`. It moves the TCM, sets up the MPU and caches, then
  jumps to stage 2.
- Stage 2 header at `0x40000`, entry `0x40020`.
- App header at `0x770000`, entry callback `0x770020`.
- Status lamp GPIO block at `0xfff893c0` (high 16 bits mask, low 16 bits
  value).
