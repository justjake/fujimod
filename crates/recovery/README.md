# SD card startup and recovery

`fujimod-recovery` constructs SD startup files from an official update supplied
by the caller. It checks the complete DAT identity, decoded source hashes,
initialized mappings, BSS, expected old words, header policy, and file names.
Full recovery archives include the official DAT unchanged at the updater's
required card-root name.

## Starting from an SD card

Switch the camera OFF, then remove and reinsert the battery before switching it
on with the model's SD boot buttons held. Follow the body's USB connection
instructions too. Hold the buttons only while turning the power switch on;
once the switch is in the ON position, release them.

High-performance modes can leave a camera asleep after the OFF
switch is used. Resuming from that state can skip SD card boot. This has been
observed on the X70 with HIGH PERFORMANCE enabled; removing and reinserting
the battery forces a full startup.

## Scope and card contract

SD boot has two purposes: recover a camera after a bad firmware flash by
booting the card and flashing new firmware, and dual-boot another operating
system that loads and saves settings normally.

A full-system card holds its processor's startup files and initialized OS image. The OS image
is everything the firmware update installs, unpacked with overlays applied.
The first stage loads it into RAM and runs it. Wherever the stock firmware
would read bytes the update installed into internal storage, it reads them
from the OS image instead. Per-camera storage (settings, calibration) stays in
internal storage and works normally. Startup never reads the update DAT on the
card, so that DAT can be any firmware the updater flashes.

File names follow the Fujifilm service manuals' SD_BOOT packages:

| Processor               | Files                                                    | Roles                                                                                  |
| ----------------------- | -------------------------------------------------------- | -------------------------------------------------------------------------------------- |
| EXR, EXR Pro            | `ffsys.bin`, `ffboot.bin`, `ffuser.bin`                  | ROM settings header; small loader (the ROM reads only 16 bits of its length); OS image |
| EXR II, X-Processor Pro | `ffsys.bin`, `ffboot.bin`                                | ROM settings header; OS image                                                          |
| X-Processor 4           | `ffinit.bin`, `ffboot.bin`, and `ffdata.bin` when needed | ROM-run first stage, OS image, and optional separately read firmware data              |
| X-Processor 5           | `marble_init.bin`, `ffboot.bin`                          | ROM-run first stage that sets up DRAM; OS image                                        |

Booting with zeroed or scrambled internal storage is out of scope.

The processor selects the packaging mechanism. EXR II uses the stock NAND
header fragments with SD power hold and a preloaded RAM image. XP4 uses raw
FFINIT with the update's DDR setup and relocated tables, the Topaz filesystem
ABI, and a cold preloaded RAM image. Reset mode remains cold; three checked
comparisons select the preloaded table, images, and worker bypass.

XP4 removes redundant application/overlay scratch transfers and resource
reloads. Fixed outputs start at their runtime destinations. Early defaults use
transient staging that is wiped once after configuration initialization; the
stock storage-default selector is then restored. Selectable language/font
banks, fallback slices and subsequent defaults requests read bounded ranges
from the separate `ffdata.bin` through the native asynchronous filesystem SDK.
Each request uses one serialized open/seek/read/close transaction and checks
its actual byte count. SDK initialization and SD0 routing must match; short
reads, errors and unavailable offsets fail. Fixed outputs cannot be used as
copy sources for other destinations. No persistent data-bank RAM backing or
late boot-ROM controller access is installed. Settings, calibration and the
updater's independent DAT reads retain their own drivers.

EXR and EXR Pro use EXR's 512-byte `ffsys.bin` header and a small
`ffboot.bin`. That SD loader copies itself to SRAM and uses the ROM's u16 read
ABI to load `ffuser.bin` in chunks, checking file length, actual counts and
CRC32 before entering the stock RAM image. The extra file avoids the ROM's
16-bit truncation of the initial boot-file length. Updater code proofs are
checked against `ffuser.bin`. The runtime indexed reader opens this same file
and reads the firmware namespace appended after its initialized RAM image.

EXR II's preloaded section-5 read keeps only its status, so the card replaces
the call with success after checking the section selector, callback-free call
and 16 KiB or 128 KiB block geometry. A recipe can also name startup reads the
card serves itself, each checked against its code, table row and update bytes:
flash-loader service reads (the message bank and font) whose bytes the card
places at their RAM destinations, service reloads of sections the image already
holds, and the configuration-defaults fallback, which copies the update's
defaults appended after the image. The flash-loader reads
always load the recipe's bank and font, so the card's interface uses that
language. The stock indexed reader and per-camera storage calls retain their
original code.

X-T1 5.52 cards light the green status LED at entry to the SD-loaded image,
before the stock loader starts. Checked GPIO defaults and endpoint-call hooks
keep it enabled until stock system initialization reports completion in the
normal or update mode. The marker then turns green off and releases control
to the stock LED driver. ROM loading precedes this marker.

XP4 recovery cards (`Recipe::build`) contain `ffinit.bin`, one full RAM image
in `ffboot.bin` and the update file. This is the layout that has booted X-S10,
X100V and X-Pro3 cameras from the card. The stock loader's GPIO table holds the
green lamp on, so it lights once `ffboot.bin` has loaded and the loader starts.
Switch ON while holding DISP/BACK, then release it once the switch is in the ON
position; the update screen appears when the updater starts.

X-T1 5.52 also supplies the loader's footer header from the verified update
embedded in the SD image. Only the footer checker's read call is redirected;
the original magic validation still rejects a damaged header. The builder
verifies the original checker, read target, logical offset and exact 32-byte
update header before installing the source-compiled reader. NAND initialization,
bad-block mapping and per-camera storage retain their stock behavior.

X-Processor Pro uses Agate's 2 KiB DDR configuration as `ffsys.bin` and the
resident RAM image as `ffboot.bin`. The locator follows the update's single
or initial/trained DDR-copy helper to choose the header. Three checked
comparisons select the stock preloaded table, header and image paths while
retaining cold reset mode. Three complete checked MAIN/raw caller contracts
use an 80-byte compiled preload helper that keeps the stock gates and cache
publication. It replaces the original raw-section-1 loader body in its existing
executable storage; the MAIN/raw-section-2 calls point there. No additional RAM
reservation is needed.
Stock callers retain BSS handling. Raw images include the complete allocation
padding that the original rounded block transfers would write. Demand resources
and per-camera data use
the stock NOR reader and its locks/controller initialization. Program and erase
paths retain their stock code. This design recovers executable modifications;
it depends on the installed demand resources matching the selected firmware.

The X-Processor Pro `sd-boot-v1-startup` command uses the recipe's initial
DDR header by default. Use
`fujimod-sd-card sd-boot-v1-startup FIRMWARE DAT NEW_DIRECTORY --dram-header alternate`
to explicitly select the alternate header from an update with a checked
dual-header copy helper. The packager validates both headers and checks the
initial header against the recipe before selecting the alternate for
`ffsys.bin`. This option changes only offline construction of that file.

No runtime ROM file I/O, custom SD/FAT implementation, appended update namespace,
or second source mirror is installed. The stock boot ROM loads the resident
image before entry. Both families use rooted section tables and checked source
mappings; unrecognized table or update-device layouts refuse.

XP5 emits raw `marble_init.bin` with the update's setup at byte zero. Its
entry loader preserves registers and stack, applies the checked header carried
on the card, and restores the setup entry. Device bases, flash pins, SD
routing/power/clock operations, and status-lamp fields are catalog inputs with
checked source spans. The loader makes no ROM calls.

Startup and recovery use this same entry loader, then load FAT32 `ffboot.bin`
after stock DDR setup and check its exact length and CRC32 before continuing
stock startup. Stock setup retains internal-storage reads that are deferred
for a later decision: X100VI prefix/register tables at `0xf0011e00`,
`0xf0012090`, `0xf00124e0/24f0` and DDR tables near
`0xf001c8ec..0xf001cf7c`; serial-storage parameters (X100VI `0xf0027100`, X-M5 `0xf0017040`); PHY IMEM/DMEM at
`0xf0080000+0x10000` and `0xf0090000+0x10000` or
`0xf00a0000+0x6120` and `0xf00a6120+0x10000`; the DDR layout
marker at `0xf7fffffc` and retained-state ranges at `0xf7ce0000` and
`0xf7fe0000`; and the reset-image DMA copy from `0xf0040000` (X100VI
`0x14000` bytes, X-M5 `0x19000` bytes). Missing device or
setup facts produce specific construction refusals. `Recipe::build_stage_one`
uses the same loader with internal-flash initialization, read-timing sampling,
and the original internal-flash continuation; it produces only
`marble_init.bin`.

`availability(firmware_id)` returns `can_build`, the exact missing facts, output
file names, and the catalog's SD-boot and firmware-update button combinations.
A recovery build requires complete facts, including version-independent
acceptance by the stock updater. Located stock getters and producers supply the
SD-running firmware's own public version; the stock comparison accepts equality,
so the paired official DAT needs no version change. The recipe pins those
code spans and verifies them against the constructed RAM image. `Recipe::build_startup` constructs boot files
separately for execution and transfer tests.

JavaScript uses `sdCardTools.availability(firmwareId)` and
`sdCardTools.build(firmwareId, datBytes)`. Call `card.takeFiles()` to obtain file
objects with `name`, `size`, and `bytes: Uint8Array`. Free the file objects and
card after copying their contents to downloads or an archive. Construction has
no filesystem, USB, camera, or network access.

The native CLI exposes `list`, `build FIRMWARE DAT NEW_DIRECTORY`, and
`sd-boot-v1-startup FIRMWARE DAT NEW_DIRECTORY`, and `sd-boot-v1-stage-one FIRMWARE DAT NEW_DIRECTORY`.
For an XP5 transport check, `sd-boot-v1-read-check FIRMWARE DAT NEW_DIRECTORY` builds
the same card image as `sd-boot-v1-startup` but makes its first stage stop after the
complete `ffboot.bin` read and CRC32 match. The status lamp starts green, changes to
orange when the card entry prelude hands off to stock setup, and turns steady
red after the read and CRC32 match. It does not release the other cores or
execute the loaded image, so red identifies successful card transport
independently of image handoff. If the lamp remains green or orange, inspect
the earlier prelude, initial card mount, stock setup and card-read stages.
`sd-boot-v1-card-init-check FIRMWARE DAT NEW_DIRECTORY` stops with a steady red lamp
after the initial card mount, before stock setup. `sd-boot-v1-setup-check FIRMWARE DAT
NEW_DIRECTORY` stops with steady red after stock setup returns, before the
second card initialization and `ffboot.bin` read. Orange without red in the
setup check does not distinguish the first card mount from stock setup.
Neither diagnostic executes the loaded image.
`sd-boot-v1-card-error-check FIRMWARE DAT NEW_DIRECTORY` also stops after the initial
card mount. It shows steady red on success, or repeatedly blinks the red lamp
for the failed step: two blinks for board setup, four for card initialization,
and five for the FAT32 mount. Host setup gives six blinks for invalid
arguments, seven for a clock timeout, or eight for a handshake timeout. A
single blink means the first-stage request or card configuration was rejected
before setup.
For XP5 `sd-boot-v1-startup`, `sd-boot-v1-card-init-check`, `sd-boot-v1-card-error-check`,
`sd-boot-v1-setup-check`, `sd-boot-v1-read-check` and `sd-boot-v1-card-read-check`,
`--prepare-installed-flash` runs the
checked installed-flash controller initialization and timing scan before
continuing stock setup. It changes only that entry-source choice; the SD image
and its CRC remain the same. Use it when the stock setup needs that installed
flash state, and keep its dependency on readable installed flash explicit.

`rescue-baseline FIRMWARE DAT NEW_DIRECTORY` reconstructs the original XP4 cold
pair before firmware-reader redirection. `Recipe::build_rescue_baseline` exposes
the same construction for regression comparisons.

`sd-boot-v1-sd-card-startup FIRMWARE DAT STORAGE_IMAGE NEW_DIRECTORY` accepts an explicit
unit storage image for recipes with retained setup data. It checks the storage
size and complete update pages, carries the retained cache in SRAM, and appends
the storage namespace to the OS file. It defaults to zero success hold. The
optional runtime binding initializes the card and serves checked descriptor
reads from that namespace; it uses the card’s retained training data and
does not initialize the serial NOR controller.

A recipe that carries a card-resident setup (X100VI 1.31) also builds a full-image startup on the
default card loader, with the installed flash attached and no unit storage image:
`sd-boot-v1-startup FIRMWARE DAT NEW_DIRECTORY --prepare-installed-flash` (and the diagnostic checks
with the same option) writes `marble_init.bin`, `ffboot.bin` and the unchanged update, which the
camera never reads at startup and which belongs in no card directory. The prelude sets up and scans
the installed flash as stage one does, and the card-resident setup tables, namespace and unit cache
are not used. The image keeps the preloaded selector and takes the recipe's `internal_flash_ram_edits`
(each old word checked, covered by the CRC the loader checks); `--ram-patches` adds checked changes
on top. This loader holds and gates no core while it reads; after the CRC matches it wakes the parked
cores 1 to 3 with Group 0 SGI 0, the cores whose interrupt frames the card-resident setup names and
which must be three redistributors one `0x20000` stride apart. The same file set is built without the
unit storage image by `sd-boot-v1-ram-startup`, whose loader instead holds and gates the cores and
can continue from the installed flash after a failed load.

A recipe whose body does not boot the preloaded reset stage names a **stock-selector startup**
(`xp5.stock_selector`, `xp5::StockSelector`), and `sd-boot-v1-startup` and `Recipe::build_startup`
then build that one (X-T5 4.31). The installed flash stays attached and the image keeps the
update's own selector word (1), so the stock reset stage loads its section table and sections
from the flash as on a flash boot. The loader is the default card loader; the prelude sets up
and scans the installed flash as in stage one, and the card start's setup tables are not put in
SRAM. The loader keeps the card host as the boot ROM left it after reading the loader from this
card: none of the recipe's board operations run. They are the stock driver's bring-up of a slot it
finds unconfigured, and on a body with a UHS-II slot they also enable the slot's UHS-II interface,
which the stock driver turns off again before its first command on the UHS-I host and the loader
does not. A recipe's `transfer_clock_divider` replaces the loader's SD clock divider 1 for the card
read (the packager changes the one `mov w1, #0x101` of the loader's clock control write and refuses
a loader without exactly that write). The loader holds, gates and wakes no core. Under selector 1 the reset stage's
secondary-core entry returns at once and the core goes on into the stage's own work, so the stage
wakes the parked cores itself when it is ready; a wake at the hand-off (what the internal-flash
build below does for the preloaded selector) ran them beside core 0 too early in the emulator.
The packager first checks the image against the stock reset image as for every startup, then
zeroes the recipe's `cleared` extents (whole words after the reset stage, inside the image,
overlapping neither each other nor an edit), applies its `ram_edits` (each old word checked, none
on the selector) and puts the stock selector back; the CRC the loader checks covers the result.
For X-T5 4.31 the one edit sends the reset stage's decode of section 4 to scratch DRAM, so the
card's copy of section 4 stays and runs; the cleared extents are the erased tail of the reset
stage's flash region, the controller payload cache and the overlays; and the divider is 4, the
stock driver's step for a default-speed card. The `ffboot.bin` this builds is byte for byte the
image that booted an X-T5 body from an SD card (SHA-256 `4aa12ffc...85cb7aa1`). That card's loader
was hand-made: it ran no board operations, read at divider 4, set up the flash at entry and woke no
core. An earlier build of this startup, which ran the recipe's board operations and read at
divider 1, left an X-T5 body black with the same image; which of the two it was is not separated.
The `marble_init.bin` this builder writes has run in the emulator only. On a GFX100 II 2.50 body,
`sd-boot-v1-startup gfx100ii-250` builds the same stock-selector startup (one edit at `0x31ec`,
divider 4, controller payload cache and overlays cleared; unpatched `marble_init.bin`
`c9f917e6...4271541b`, `ffboot.bin` `4c067665...37699df1`), and cards built from this recipe
(including with `--ram-patches`) started the camera from its SD card slot (slot 2) while leaving
internal flash stock.

The X100VI 1.31 recipe names a stock-selector startup beside its card-resident setup. `sd-boot-v1-startup
x100vi-131` builds it without a unit storage image; with `--prepare-installed-flash` it builds the
flash-attached startup as before, and `sd-boot-v1-sd-card-startup` keeps the card-resident setup. Its
reset stage decodes section 6 in a shared routine as on the GFX100RF 1.14 (edit at `0x2dbc`), and
the running firmware decodes section 7 itself on core 1 about 0.5 s after the hand-off (`0x156a7b8`,
edit at `0x156a834`) and section 8 (overlays) at `0x156a9a8` (edit at `0x156aaac`, sole caller
`0x15adad8`): all three go to scratch DRAM so the SD card's copies, and any `--ram-overlay` edit in
them, stay. Only the controller payload cache is cleared; the reset stage has no erased tail. The
loader keeps its own divider 1. Keeping the 1.31 overlays in RAM prevents a cross-version post-shot
Playback hang on factory X100VI 1.32 bodies where internal 1.32 overlays otherwise jump into
`+4`-shifted section-7 targets. A pure stock `sd-boot-v1-startup x100vi-131 --speed-loader
--speed-options lz4,hs,sdma` SD card (`marble_init.bin` `ff2c85fd...35bac136`, `ffboot.bin`
`288ff29d...d1099108`) booted a physical X100VI 1.32 body to live view and passed post-shot Playback
(both after save completion and immediately during active save, including Settings -> Playback) without
hanging.

`--speed-loader` swaps in the speed build of the default card loader (X-H2 SD boot speed). Its
options stay off unless `--speed-options` names them: `lz4` packs `ffboot.bin` as one LZ4 block per
stretch between the request's zero runs (`FCZ1` header: magic, segment count, block sizes) and the
loader unpacks it from scratch DRAM at `0x30000000` and checks the request's CRC-32 over the
unpacked image; `hs` switches the card to high speed with CMD6 (the emulator does not model CMD6);
`sdma` (only with `lz4`) reads by SDMA after a PIO self-test. `xp5::speed` documents the block and
the format; the packer is a greedy LZ4 encoder without dependencies.

The packager places its loader above the stock stack, and the stock stack has to lie above the
setup that the boot header copies to SRAM: a stack inside the copy is refused. A recipe whose
body's header copies past its stack declares the stack's extent in the copy (`xp5.stock_stack`,
`xp5::StockStack`: offset and size). The packager then requires that extent to be the one the
stock bootstrap loads its stack pointer from (`adr x1, <start>; add x1, x1, #<size>; mov sp, x1`)
and to hold nothing of the setup that the startup runs or changes (the entry word, the bootstrap,
the initializer and delay routines, the bank accessor edits); the loader then starts at the end
of the copy. GFX100RF 1.14 declares one (its header copies 0x20000 bytes and its bootstrap puts
the 0x4000-byte stack at 0x1b600 of them), and so does X-H2 5.33 (0x12000 bytes, the stack at
0x8800). A recipe with card-resident setup cannot declare one.

`sd-boot-v1-ram-startup FIRMWARE DAT NEW_DIRECTORY [--fallback-wait-seconds N]` (XP5) writes only
the two files the boot ROM and the loader read, `marble_init.bin` and `ffboot.bin`, and never the
update. The installed flash stays attached: the prelude initializes and scans it as
`sd-boot-v1-stage-one` does, the card carries only the RAM image, and the card-resident setup
tables, namespace and unit cache are not used, so no unit storage image is involved and none of
the unit's data reaches the output (`StartupOptions::internal_flash` and `Recipe::build_boot_files`
are the library forms). Without that option, a recipe that carries a card-resident setup (X100VI
1.31) refuses to build a startup without a unit storage image. A recipe's
`internal_flash_ram_edits` are applied to the image (and covered by the CRC the loader checks).

This startup uses its own build of the post-DDR loader,
`assets/sd-boot-v1-xp5-internal-flash-loader.generated.{bin,json}`: the same C sources as the
card-resident loader, compiled with `-DXP5_INTERNAL_FLASH` by the pinned Arm GCC 9.2.1. The
default `sd-boot-v1-xp5-loader.generated.*` is unchanged. The internal-flash build keeps what
the card-resident one does while it loads: the cores the boot ROM parks in WFI are held (their
SGI enables masked), RAM 0 holds a gate stub that sends any stray arrival to the bootstrap's
wait, and the first 16 bytes of the image (the reset entry) are kept back until the CRC has
passed. RAM 0's first 16 bytes are written as single-copy-atomic 32-bit stores (`b .` first, the
entry's final word last), which relies on the other cores being held. Only after the CRC does it write the entry, publish the image and wake
the cores with SGI0 (after a `dsb sy`), which the image's preloaded reset stage expects to be awake.

The loader reads its binding from `setup_sd_internal_flash`, which the packager fills after
checking the empty template (`bind_internal_flash` in `src/xp5.rs`): the parked cores' interrupt
frames, taken from the recipe's card-resident setup, and the fallback. The frames must lie in the
redistributor window `0xfa000000..0xfb000000`, be the second page of a `0x20000`-aligned
redistributor, follow each other at that stride and avoid the flash aperture and the flash
controller's page (a write to either is a flash command). The card-resident setup's frames
(`card_boot.rs`) are held to the window, alignment and stride clauses, which also keep them out of
the aperture. The loader repeats the window, alignment and stride check (`-104`) before it touches
a frame and then compares one byte of each redistributor's `GICR_TYPER` (Aff0 of the affinity)
with its core number (`-105`), which is a check of one byte. A recipe with no card-resident setup
has no frames to name, so the internal-flash startup refuses it.

With `--fallback-wait-seconds N` (at most 86,400) the loader also continues from the installed
flash after a failed load (no file, a length or CRC mismatch, a read error, a card
initialization failure) instead of halting. The packager binds the CRC-32 of the stock reset
image (`reset_copy_size` bytes at the update's reset offset, flash `0x40000` in the X100VI 1.31
update). Before the loader gates RAM 0 it reads that image through the flash aperture with 32-bit
loads, as the prelude's flash scan does, and compares the CRC: a different installed firmware
turns the fallback off for the boot and a failed load halts. Otherwise a failed load waits N
seconds and puts the stock reset image back at RAM 0 (only the 16 bytes saved before the gate when
nothing beyond the held entry was written; else the image from offset 16 on, from the aperture).
The gate stays in RAM 0 while the result is checked: the CRC of the entry about to be written and
RAM `[16, restore_bytes)` must equal the bound one, and only then is the entry written and read
back; a mismatch halts. It then gives the parked cores their interrupt enables back without waking
them (the stock reset stage wakes them itself), publishes `a64_boot_ready = 2` and returns to the
stock bootstrap, whose gate releases to RAM 0. After an aperture-path restore, what FFBOOT wrote
above `restore_bytes` stays in DDR unverified; the stock reset stage reloads it.

On an X100VI 1.31 body (#1115), cards this command builds from the X100VI 1.31 update started
the camera from the SD card. Without the fallback (`marble_init.bin` `30583ff2...50253ed6`,
`ffboot.bin` `9f6da662...06f86139`) the rear lamp stayed green for about 50 s, then the camera
came up as it does from its flash. The same card with `ffboot.bin` renamed stayed green with a
dark screen for more than two minutes, so that body does not restart a halted load, and the
50 s start ran the card's image. With `--fallback-wait-seconds 10` (`marble_init.bin`
`18953c40...01b2dcc5`, the same `ffboot.bin`) the green phase lasted 47 s. The fallback itself,
a failed load restored from the installed flash, has run in the emulator only.

What halts: a bad request or binding (`-100`, `-104`) or frames that are not the cores'
redistributors (`-105`) halt before anything is held or gated, with the DDR untrained; an
unexpected exception level or MMU state (`-101`, `-102`) halts with the cores held and no gate;
every other failure without an armed fallback halts with the cores held and the gate in place; a
restore that does not verify (`-106`) halts with the gate still in place. The loader records the status of the fallback and
the CRCs it measured in the last words of its binding.

`sd-boot-v1-startup` accepts `--ram-overlay FILE` for EXR, EXR Pro and XP5. The XP5-only
`sd-boot-v1-ram-startup` also accepts it. The JSON overlay describes bytes to add to the RAM
image before it is packaged, so the loader's length and
CRC checks cover them (`Recipe::build_startup_with_overlay` and `image::Overlay` are the library
forms). It lists `regions` (`name`, `address`, `size`, `file`, `sha256`; each file is a basename in
the description's directory) and `edits` (`address`, `old`, `new`, `what`). A region must lie in
zero bytes outside every initialized section and every BSS extent of the RAM plan, since the stock
startup may clear BSS after the image is loaded. An edit must replace the expected word of
initialized bytes outside the regions. Nothing is written unless every check passes.
On X100VI 1.31 the zero gap `0xdbd748..0xfa1000` of the RAM plan qualifies, and in a 60 s
emulator start from the card only the loader writes it (CPU stores; DMA is not watched). A card
with one region at `0xe20000` and one edit, the `BL` at `0x154e010`, started an X100VI 1.31 body
(`ffboot.bin` `11a2572f...6b1ef04e`, `marble_init.bin` `838fd85b...ed198e04`): the added code
turned the rear lamp orange once the screen was drawn and kept running through stills, menus and
playback (#1115).

`sd-boot-v1-startup` also accepts `--ram-patches FILE` (XP5, not together with `--ram-overlay`;
`Recipe::build_startup_with_ram_patches` and `ram_patch::RamPatches` are the library forms). It
lists `words` (`address`, `old`, `new`) inside the image and `payloads` (`address`, `file`,
`sha256`, and `replaces`, the SHA-256 of the stock bytes a payload inside the image replaces);
each file is relative to the list's directory. A payload past the image's end grows the image
with zeros, payloads end below 1 GiB, and no two changes overlap. The changes are applied before
the loader's length and CRC are taken, and nothing is written unless every check passes.

`sd-boot-v1-startup`, `sd-boot-v1-ram-startup` and `sd-boot-v1-stage-one` accept `--success-hold-seconds N` (default `0`).
After sampling and header operations succeed, a nonzero value holds steady
green using a counted loop before continuing. Each second requests 2,048 units
of 1,000,000 four-NOP iterations, allowing up to two billion iterations per
second; the startup clock can make the hold longer. This early hold calls no
stock code and requires no initialized timer. Zero skips the hold. The library
exposes the same setting through `StartupOptions` and the corresponding `_with_options` methods.

`--success-hold-units N` sets the hold directly in those loop units instead of
seconds (so `--success-hold-seconds S` equals `--success-hold-units` `S * 2048`) and
is mutually exclusive with `--success-hold-seconds`. The units are only a count of
loop passes, not a duration: the processor's speed at this point decides how long
one unit takes. Only the 64-bit hold word of the guest configuration changes.

The XP4 compiled SD loader is `assets/sd-boot-v1-xp4-loader.generated.bin`; its companion
`assets/sd-boot-v1-xp4-loader.generated.json` describes segment offsets, symbols and ARM
relocations. The crate loads these inputs with `include_bytes!` and
`include_str!`. They contain empty camera-data placeholders. Runtime relocation
inserts the supplied update's setup tables and updates absolute references,
transfer size, CRC32, workspace and filesystem calls.

XP4 startup recipes can bind firmware reads to an immutable namespace embedded
in `ffboot.bin`. The supplied update provides those bytes at card construction
time. Startup reads only `ffinit.bin` and `ffboot.bin`; the update DAT on the
card can be replaced or removed independently. The builder checks the original
reader and primary-loader call identities, reserves its code and backing ranges,
and preserves the conditional primary-core initialization call. Out-of-range
reads return errors. Per-unit storage APIs retain their stock behavior.

The XP5 compiled SD loader is `assets/sd-boot-v1-xp5-loader.generated.bin`; its companion
`assets/sd-boot-v1-xp5-loader.generated.json` gives the image size, symbol offsets, the
pre-setup stack bound and the two relocations against stock setup routines. The
build script turns that layout into constants and the crate loads the image with
`include_bytes!`. The image contains empty camera-data placeholders; card
construction needs only the official DAT and the compiled catalog recipes.
Card construction also lists the RAM image's all-zero 64 KiB runs after its
first block in the loader request, at most 16 and the longest first; the
loader fills them instead of reading them, and its CRC32 still covers them.

The EXR compiled SD loader is `assets/sd-boot-v1-exr-loader.generated.bin`; its
companion `assets/sd-boot-v1-exr-loader.generated.json` gives the startup loader and
firmware-reader segments, configuration offsets, symbols, and SRAM/stack
bounds. The crate loads these inputs with `include_bytes!` and `include_str!`.
Card construction fills the empty configuration fields with the ROM file API,
transfer sizes, and CRC32.

`cargo run -p fujimod-recovery --example locate_rom_sd -- exr UPDATE.DAT`
emits freshly located startup plans and header facts from the supplied update.
Use `exrpro` or `xpp` for the other processor families.
For a type-5 X-Processor Pro update with more than one device payload, pass
`--device-selector N` after the update path. The locator reports the selected
payload's offset and size in the original DAT. The startup plan and header
source offsets are relative to that payload.

`fujimod-sd-card sd-boot-v1-startup FIRMWARE UPDATE.DAT NEW_DIRECTORY --device-selector N`
builds SD startup files from a selected type-5 XPP payload. The command
checks the full official update against the catalog, then constructs the SD
startup from that payload alone. It writes only `ffsys.bin` and
`ffboot.bin`. Payload selection does not establish on-camera or updater
compatibility.

## Debug gate card

```sh
fujimod-sd-card sd-boot-v1-debug-gate FIRMWARE DAT NEW_DIRECTORY
```

builds the XP5 SD card startup with stock's configuration byte reader replaced
in RAM, so key `0xF7` reads as 1 and the camera opens its USB debug protocol in
normal mode. Every other key reads the configuration as stock does. Nothing is
written to flash: a start without the card is a stock start. A firmware
declares the reader, the key mapper it calls, the configuration pointer and an
unused RAM region in
[`debug-gates.json`](../../catalog/recovery/debug-gates.json); the build checks
both functions against the update and refuses a firmware that declares nothing.
The reader must be in code the startup loads from the SD card.

Only the X-S20 3.30 declares a gate. Its files have started a camera. Start it
with the USB cable unplugged and connect the cable once the camera is ready:
with the mode dial on Movie and the cable attached at start, the camera froze.

## Green LED card

The recovery page offers separate full system and green LED downloads. The LED
card executes a position-independent terminal GPIO program and holds the status
lamp steady green. It does not start the camera firmware or include an updater
DAT. EXR, EXR Pro, EXR II and X-Processor Pro use their checked SD header and a
small `ffboot.bin`; X-Processor 4 uses only `ffinit.bin`, and X-Processor 5 uses
only `marble_init.bin`.

`green_led::filenames` reports availability independently of updater support.
`green_led::build` verifies the supplied update and referenced source spans
before constructing the GPIO writes. The compiled ARM and AArch64 programs
need no stack, heap, timers, firmware calls or DDR initialization.

For EXR through X-Processor 4, the builder reads the two output descriptors
and the selected ports' stock initialization records. Every selected pin
gets its extended function, split function, control, output latch and direction
configured. Missing records, incomplete field masks and pins configured for
another function reject the build. X-Processor 5 requires its clock, reset,
port gates and complete pad setup.

The catalog cannot provide register-write lists. The builder creates the full
sequence from these checked inputs, so an omitted setup step cannot be
represented by a partial catalog program. Both the CLI and browser use this
same builder.

After completing the device writes, the program enters Wait For Event (WFE)
standby with exceptions masked. The GPIO hardware holds the lamp state while
the CPU sleeps. A wake returns directly to WFE; there is no NOP busy wait.

The offline CLI builds the same LED card with
`cargo run -p fujimod-recovery -- green-led FIRMWARE DAT NEW_DIRECTORY`.
On an X100VI 1.31 body, the card it builds from the X100VI 1.31 update (`marble_init.bin`
`eda28ffb...fb5844b0`) lit the rear lamp steady green with the screen dark when the camera was
switched on with its SD-start hold (#1115).

## Startup indication

Full-system SD cards light the rear LED green at their first executable stage,
using the same checked GPIO descriptors and complete pin setup as the LED card.
EXR and EXR Pro light it before reading `ffuser.bin`; X-Processor 4 lights it
before DDR setup and the `ffboot.bin` read. EXR II and X-Processor Pro light it
at RAM entry, after the ROM finishes reading `ffboot.bin`. X-Processor 5 keeps
its entry indication green while setup and loading continue; its failure
signals remain available.

The ARM entry preserves registers, flags and the incoming stack. The stock
loader's green GPIO latch default stays asserted. Application GPIO setup and
ordinary LED writes then take control without an interrupt, timer or persistent
LED override. Recipes with completion-controlled startup indication retain that
handoff instead. Terminal LED cards continue to hold green without booting the
system.

## EXR II release startup

## XP5 SD boot v2

`sd-boot-v2 FIRMWARE NEW_DIRECTORY` writes `marble_init.bin` for a start that runs the firmware
already installed in the camera and patches it in RAM. It reads no update file: `marble_init.bin`
holds no firmware bytes, and nothing writes internal flash. Stage 3 carries the stock value of
each word it changes (4 bytes each) and no other firmware data. A header flag makes the stub show its
result on the status lamp: three orange blinks when the words are applied, three red blinks when
they are refused. It takes the body's XP5 setup facts from the
recovery recipe and the firmware's `sd-boot-v2.generated.json` from the catalog (addresses, sizes,
stock words and CRC-32 values), and refuses a firmware without both.

Offset zero branches to the loader, which sits above the stock stack and below the boot workspace.
The loader copies the installed header and setup from serial NOR, checks them, runs them, reads
stage 3 from the SD card and redirects the reset stage's section 4 load to a stub that applies
checked word edits. It takes stage 3 from the release store on a FAT32 or exFAT SD card: of the
slot manifests `FUJIMOD/SYSTEM/<folder>/A.JSN` and `B.JSN` for the installed firmware, the higher
generation names `/boot/fujimod.bin` by SHA-256, and the loader reads that file from
`FUJIMOD/SYSTEM/STORE` and checks its digest. If that slot's file is missing, short or differs from
its digest, it tries the other slot. It opens files for reading only, so it keeps no attempt count.
A different installed firmware, no usable stage 3 or any unexpected word leaves a stock start. The
command writes neither the manifests nor stage 3.

The compiled loader is `assets/sd-boot-v2-xp5-loader.generated.bin`; its `.json` companion gives the
offsets the packager binds. This startup has not run on a camera.

`sd-boot-v2-stage1 FIRMWARE DAT NEW_DIRECTORY` builds the board's `ffsys.bin`
and the universal `ffboot.bin`. For a complete startup set, use
`sd-boot-v2-sd-card FIRMWARE DAT FM_EXR2.BIN NEW_DIRECTORY`. Supply
`FM_EXR2.BIN` from the same release as the system files. The JavaScript
`buildSdBootV2SdCard` function takes its bytes as the third argument. The first executable loads stage
1 from NAND with the ROM's routines, then calls stage 2 without a firmware
identity. Stage 2 identifies the installed firmware from the SHA-256 of its
1 KiB NAND section table and selects the release's stage 3 from the card.
Unknown tables resume stock. Add the A/B manifests and their store files to
the resulting card directory before use.
