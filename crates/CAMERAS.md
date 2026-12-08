# Opening a camera

Agreed design, 2026-11-25.

## Shared camera description

A person or an agent opens an emulated camera by naming a firmware and how it
starts. The catalog supplies hardware and startup facts. The desktop app, the MCP
camera module, the `fujimod-emulator` CLI and Python accept a shared camera
description.

Two layers do this. The emulator layer knows cameras: firmware, internal
flash, SD card and the controls held at power-on. The FujiMod layer above it
knows FujiMod: its SD card, its SD card boot and its autostart.

## Emulator layer

Opening a camera takes:

- **Firmware**: the stock update and the boot ROM, as files or bytes. Each is
  hashed once and must match the catalog's entry for the firmware.
- **Internal flash**: stock, or a saved flash image.
- **SD card**: name and bytes pairs, or none. Options: present or absent,
  write protection, the host's data-transfer time and a declared FAT
  geometry (sector count, label, partition start, sectors per cluster).
- **Power-on combination**: none, or the name of a combination in the body's
  controls document (`sd`, `firmware_update`, `service`). The catalog says
  which controls each holds and when the boot ROM has sampled them; the
  emulator holds and releases them through the session's contact driver.
  Callers never name pins.

Options: execution policy (`interactive` or `exact`), engine, language,
clock, a checkpoint to restore, whether to use the boot cache, and where to
stop: at REC or first-start setup, or before the first instruction with the
combination held (a later call releases it and connects the controls the
loaded firmware expects).

An opened camera can power off and on again keeping its internal flash and
SD card, optionally with a combination held or another SD card inserted. A
stock start can instead place a caller-verified image at address zero and
start the first core at the native loader.

The emulator reads only the inputs it is given; the boot cache is optional.
The FujiMod layer also owns the downloaded SD cards and autostart flash it
stores under the state directory.

A failed open names how far the boot got: boot ROM, firmware loaded, REC.

## FujiMod layer

A small crate above the emulator turns FujiMod presets into emulator inputs:

| Preset       | Internal flash                                  | SD card                        | Combination |
| ------------ | ----------------------------------------------- | ------------------------------ | ----------- |
| Stock        | Stock                                           | None, or files the caller adds | None        |
| SD card boot | Stock                                           | The FujiMod SD card            | `sd`        |
| Autostart    | Stock with the internal-flash stage 1 installed | The FujiMod SD card            | None        |

- The FujiMod SD card is a folder or files the caller gives, or the
  published release SD card for the firmware. A release SD card is
  downloaded once into the state directory, and every file's SHA-256 is
  checked on download and before reuse. The startup files derived from the
  stock update are built from it, as `fujimod-sd-card sd-boot-v2-sd-card`
  builds them.
- Autostart flash is made once per firmware and SD card the way an owner
  makes it: an SD card boot, then FUJIMOD SET-UP > BOOT SETUP > AUTOMATIC,
  the installer backs the internal data up to the SD card and rewrites the
  stage-1 blocks, and the camera powers off. The resulting flash is kept in
  the state directory; later opens start from it with nothing held. The
  installer run uses stock-style menus, which expose the mod's pages to
  presses.
- After an SD card boot or autostart reaches REC, the layer confirms FujiMod
  is in RAM and that the release was confirmed. A failure names the stage:
  boot ROM, SD loader, FujiMod applied, REC, release confirmed.

The MCP camera module, the CLI, the desktop app and the Python binding call
this layer. Anything that wants a camera without FujiMod calls the emulator
layer directly.

## Files

### Firmware library (read-only)

Callers may name a firmware by id instead of passing files. The library is the
directory named by `FUJIMOD_FIRMWARE_LIBRARY`, or the current directory when
it is unset. It holds source records at `firmware/<model>/<version>/firmware.json`:

```json
{
  "id": "xe3-132",
  "source": {
    "path": "firmware/x-e3/1.32/original/FWUP0014.DAT",
    "size": 107104384,
    "sha256": "..."
  },
  "boot_rom": {
    "content": { "size": 65536, "sha256": "..." },
    "source": {
      "path": "firmware/x-processor-pro/boot-rom/rom-fff00000.bin.zst",
      "size": 13152,
      "sha256": "...",
      "compression": "zstd",
      "original": { "size": 65536, "sha256": "..." }
    }
  }
}
```

- Paths are relative to the library root.
- A `source` with `"compression": "zstd"` names the stored file; `original`
  names the decoded bytes. Both identities are checked.
- A boot ROM capture may be longer than the ROM. The ROM is the capture's
  first `content.size` bytes, and `content.sha256` identifies it.
- Opening a firmware reads the record whose `id` matches. Its update must
  match the catalog's update hash. The boot ROM is any record's `boot_rom`
  whose `content.sha256` is the hash the catalog names for that firmware, so
  bodies that share a ROM keep one copy.
- Files are read and checked once, then decoded in memory. The library is
  never written.

The emulator reads zstd-compressed update and boot ROM files wherever it takes
them, including explicit `--update` and `--boot-rom` paths, by their zstd
magic number.

### State directory

FujiMod stores managed camera state in one state directory,
named by `FUJIMOD_STATE_DIR`, or `/tmp/fujimod` when unset:

- `sd-cards/<release>/<firmware>/`: downloaded release SD cards.
- `autostart/<firmware>/<sd-card-key>.flash`: kept autostart flash.
- `boot-cache/`: saved boots.

Everything in it can be made again: a release SD card downloads again and an
autostart installs again.

## EXR II start without a boot ROM

An EXR II camera starting from internal flash runs its 16 KiB boot ROM only
until it jumps to stage 1, and the firmware never reads the ROM again on the
way to REC. The emulator starts there instead, as XP5 starts at its loader
hand-off. Running the ROM stays available to a caller that passes one.

The hand-off is catalog data in `catalog/soc/exr2/rom-handoff.toml`:

- **Device setup:** the ROM's register writes to the clock, reset, DRAM
  controller and DRAM PHY blocks (and the other non-flash blocks it touches),
  in order. Before the first instruction, the board applies them through the
  device graph exactly as the ROM's stores would arrive. The X100T uses a
  different DRAM PHY value at one write. The hand-off retains the NAND
  controller configuration that stage 1 saves and restores.
- **Stage 1:** the bytes the ROM read from flash good blocks 2 and 3, taken
  from the firmware's internal flash image and placed at address 0.
- **CPU:** core 0 at address 0 in supervisor mode (`CPSR 0x1d3`), `SP
  0xfff00f00` and the other registers the ROM leaves; core 1 not released.
  Virtual time and the current processor turn continue from the ROM boundary.

`boot_rom_use` reports `Optional` for an EXR II start from internal flash: the
ROM runs when one is given and the hand-off is used otherwise. An SD boot start
stays `Required`, because the SD card's stage 1 calls routines in the ROM.

A test opens X70 1.10 both ways when a ROM is available and requires the same
device writes after the hand-off and the same REC state. The X70 and X100T
integration tests run without a ROM.

## Boot cache

Each boot that reaches REC is saved as a portable checkpoint keyed by the
firmware files, the resolved configuration, the internal flash, the SD card's
files and options, the combination, the execution policy, the engine and the
builder's version. A saved boot is used only when
it restores into a freshly built session that still reports REC. In the X70
timing comparison, restoring took about 0.4 s and booting took about 1.2 s.

- The cache holds at most 1 GiB, or `FUJIMOD_BOOT_CACHE_MAX` bytes. Saving
  past the limit deletes the least recently used saves first.
- Saves are compressed.
- A save is written to a temporary file and renamed into place. Opening the
  cache deletes leftover temporary files and saves from other builder
  versions.
- Any open can skip the cache: MCP `boot_cache: false`, CLI
  `"boot_cache": false`, the desktop launcher's Boot from scratch.
- Tests of the cache itself use a scratch state directory under `/tmp`.

## Handover cache

A Hypervisor run that starts from the boot ROM, an SD card or setup runs its
EL3 stages on Unicorn and hands the board to Hypervisor once every A53 is at
EL0/EL1 and no exclusive reservation is live. Caching that boundary is opt-in
and currently accepts only Exact execution.

- The CLI enables it with `--handover-cache DIRECTORY`; the explicit directory
  contains `<firmware>/v2-<key>.handover.zst`. `--handover-cache-max BYTES` sets
  a per-firmware eviction budget (4 GiB by default), retaining the newest save
  even when it alone exceeds the budget. Unspecified caching stays off.
- The key hashes the resolved configuration, every named input file, card
  options, board mode, policy, quantum, execution options and camera settings.
  A typed native identity hashes the executable for CLI callers or the loaded
  native extension for Python callers; the two kinds do not share entries.
- Callers supply the complete `PROCESS_SETTINGS` declaration, preserving unset
  values separately from empty strings. The CLI refuses non-Unicode values.
  Some legacy settings are process-cached, so callers must keep their declared
  values consistent with the process lifetime.
- Python callers must explicitly request handover and supply cache options,
  including the process-setting declaration. A cache without handover refuses.
- A save is reused only when it imports into the receiving session and every
  A53 remains at EL0/EL1. An invalid save is discarded and the EL3 stages run
  again. Eviction removes the least recently used saves when the bound is met.
- The same absolute wall deadline covers the EL3 stages and continuation; guest
  time and instruction budgets remain measured from power-on.

## Callers

- MCP `camera_open` takes the camera description (`body`, optionally `firmware`,
  `boot`: `stock`, `sd-card` or `autostart`, cards and options; see
  [emulator-camera](emulator-camera/README.md)). `camera_set` moves a dial,
  switch, ring or lever to a catalog position and returns once the firmware
  observes the new pose.
- The desktop launcher lists the library's cameras and opens Stock, SD card
  or Autostart; `--endpoint` still connects to a session another host serves.
- The CLI `open --camera CAMERA [--gui]` takes the same description as a
  file, standard input or inline JSON.
- The Python binding's `Board.open_camera` takes the same description as
  keyword arguments; a power-on hold, a RAM image or a flash image opens the emulator
  layer.
- The website supplies a prepared runtime graph, firmware bytes and boot media
  to its [Wasm worker](../apps/web/src/engine/WASM.md).

## Planned host migration

The website, the desktop app, the MCP camera module, the
`fujimod-emulator` CLI and the Python binding all open cameras the same way,
so a camera boots and behaves the same in each of them.

Hosts that build boards another way move to these layers, one body at a
time.
