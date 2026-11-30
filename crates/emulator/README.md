# Native emulator

`fujimod-emulator` runs catalog hardware models with caller-selected firmware
and inputs. The catalog boot command currently supports **X70 / x70-110**. It
runs the real boot ROM, NAND loader and firmware with strict native device
models. Unsupported hardware stops execution and remains visible in the JSON
report.

## Build on Linux or macOS

Install the platform's C/C++ development tools (the Xcode Command Line Tools
on macOS) and initialize the repository's submodules. From the repository root,
run `mise install`, then build with your own Fujifilm X-T5 4.31 update
(`FWUP0030.DAT`):

```sh
mise run emulator-build /path/to/FWUP0030.DAT
```

You can also set `FUJIMOD_PGO_TRAINING_UPDATE` and run `mise run emulator-build`.
The task builds an instrumented executable, runs two Interactive boots with
Dynarmic on the Cortex-M4, and merges the Rust profiles with the toolchain's
`llvm-profdata`. Native Linux builds using GCC also train the Unicorn C
archive on the same boots. Apple Silicon uses Hypervisor for the A53s and signs
the training and optimized executables with the Hypervisor entitlement. Other
hosts use Unicorn. If the automatic Hypervisor training cannot complete two boots,
the task builds and signs the ThinLTO executable. Pass `--training-engine
hypervisor` to require HVF-trained PGO or `--training-engine unicorn` to use
Unicorn for training on Apple Silicon.
The optimized executable is `target/release-emulator/fujimod-emulator` (under
`CARGO_TARGET_DIR` if set). The update is read locally for training. The finished
executable can boot any supported camera with its own inputs.

For quick development rebuilds, use
`cargo build --locked --release -p fujimod-emulator-cli --features dynarmic`.

## Boot a camera

```sh
target/release-emulator/fujimod-emulator boot --screenshot /path/to/lcd.png --camera '{
  "body": "x70",
  "firmware": "1.10",
  "firmware_files": {"update": "/path/to/FPUPDATE.DAT", "boot_rom": "/path/to/bootrom.bin"}
}'
```

The body and firmware select the firmware's run configuration, which supplies
the execution policy and scene inputs; its processor decides the startup path
(`crates/emulator-camera/README.md`). `--camera` may also be a file path or
`-` for standard input, and `--actions` a list of timed inputs. Unsupported start entries or physical inputs are
refused during preparation.

Firmware and ROM
size and SHA-256 must match the selected catalog entry. Supplying your own
16 KiB boot ROM dump is required; the command never fetches one. Binary input
paths may be absolute or relative to the current directory.

The default NAND contains the selected update and erased settings space.
The RTC starts at 2000-01-01 and the external image is fixed gray. These are
declared inputs, not camera calibration. First-start language/date pages are
accepted through calibrated MENU/OK ADC presses on the guest timeline. The
report distinguishes normal REC (`system_mode` 1) and first-start REC (3).
It includes pending-operation state and never counts a discovery run as a boot.

Optional persistent inputs:

- `--nand IMAGE`: a committed NAND JSON image exported by the emulator, or a
  complete 128 MiB main-area image (without OOB/spare bytes) whose firmware prefix
  matches the selected update.
  The committed format verifies geometry and firmware base identity.
- `--settings MCU.BIN`: the 16-byte MCU persistent packet, including marker
  byte `0xaa` at offset 14 and an eight-bit zero sum. User settings stored in
  NAND belong in the NAND image.
- `--instruction-limit COUNT`: a positive instruction budget, default two billion.
- `--execution-policy interactive|exact`: execution accounting policy, default
  `interactive`; choose `exact` to stop at instruction boundaries.

The command prints a JSON report and exits 0 at REC, 2 at an instruction limit
or execution frontier, and 1 for invalid inputs or screenshot errors. A requested
PNG captures the currently composed LCD without advancing the guest. Input
files are read only; firmware-written settings remain in the session's medium.

Rust embedding uses `fujimod_emulator_boot::{Options, open, to_rec, screenshot}`;
set `Options.configuration_id` and `Options.overlays` to select the run.
`open` returns an unexecuted `fujimod_emulator_session::Session`; its `board` owns execution and
its other methods supply external inputs and passive observations. `to_rec`
returns a stopped report while retaining the session for inspection. No Python
runtime is required. The Python package exposes the same construction through
`fujimod.emulator.Board.from_inputs`.

## Trace application-startup hardware accesses

Use a bounded MMIO trace to identify the guest instruction that issued each
access. On X-S10, the power controller uses the SPI1 data register:

```sh
fujimod-emulator boot --camera xs10.json --seconds 8 \
  --bus-trace spi1.json --bus-range 0xfff33008:4 --firmware-images images
```

The output path must be new. Each transaction includes the guest CPU and PC,
physical address, width, value, virtual tick and acceptance. The trace is saved
if device execution stops with an error, including when an asynchronous SPI
exchange fails after its FIFO write completed. The report includes the stop
error and the number of transactions beyond the limit (65,536 by default).
Use `--bus-trace-limit` to change that limit. Ranges take a start address and
byte length in decimal or hexadecimal, and can be combined with commas.

`--firmware-images` writes the application startup record's verified firmware
images to an empty destination created by the command. The file name is the
hexadecimal load address. To inspect an X-S10 SPI write at `0x5ac20`, load
`00040000.bin` at `0x40000` in an ARM32 disassembler and seek to `0x5ac20`.
These files are decoded from the caller's DAT and should stay local.

## Generic SDHC embedding

`fujimod_emulator_ip::sdhci::host::SdHost` takes `Options` and `Wiring { card, contacts, irq }`; `SdHost::new_polled` accepts an unconnected interrupt output. Register base, protocol, transfer and clock ticks, RCA, and RAM extent are caller inputs. `Card` bounds sector access and dirty storage; the host bounds DMA and PIO transfers and supports multi-block data CRC faults through `inject_data_fault`.

`Options.initialization_fault` is a typed `InitializationFault` policy, defaulting to `None` when omitted from constructor JSON. `RejectCmd8` makes a valid CMD8 finish after `transfer_ticks` with Command Timeout Error (`0x32` bit 0) and Error Interrupt (`0x30` bit 15), without Command Complete or a new response. Error status and signal enables control the routed IRQ. W1C clears the latched statuses; resetting the controller or retrying CMD8 does not remove the policy. Checkpoints retain pending command timing and reject a receiving host with a different policy. Diagnostic state and fingerprints include the policy.

Physical contacts remain independent: clone `fujimod_emulator_devices::parts::card_contacts::Contacts` for host and board wiring, and use `Contacts::set(present, protected)` to change them. An initialization fault does not change card detect, write protection, or media content. Present State reports presence; protected writes, absent-card commands, and contact changes during a transfer refuse execution. `replace_card` requires an idle host and advances the medium revision. EXR II `Model::SdHost.options` and XP5 SD `controller` options accept `initialization_fault: "reject_cmd8"` without changing their contact or interrupt wiring. Session card presence/protection controls remain separate from this construction-time policy.

## Durable snapshots

`session.checkpoint(None)?.export()?` returns a versioned binary archive that can
be written to disk. It contains CPU architecture, RAM, memory decoders, scheduler
phase, pending device operations, shared resources, media and queued inputs.
The receiving session is constructed with the matching graph and attachments:

```rust,ignore
let saved = receiver.import_snapshot(&std::fs::read("snapshot.emusnap")?)?;
receiver.restore(&saved)?;
```

Import validates the complete archive and binds CPU points and exclusive monitors
to the receiving session without changing its running state. Restore explicitly
applies that point. In-memory points still belong to one execution owner; their
exported data can be imported by a fresh matching session. Board-only callers use
`Keyframe::export`, `Board::import_keyframe`, and `Board::restore_keyframe`.
Archives carry schema and content hashes, and reject mismatched clocks, mappings,
device wiring and strict/discovery execution modes. Unserializable execution
harnesses are refused. Portable CPU encoding supports Unicorn Cortex-R5F and
HVF AArch64; other CPU models report unsupported export.

The JavaScript transport additionally embeds exact constructor documents and
their binary inputs, allowing `Camera.fromSnapshot(bytes)` to construct
a fresh session directly. Browser reports include this complete
`snapshot.emusnap`.

## XP5 board and session API

Rust callers can open an XP5 board through
`fujimod_emulator_xp5_board::boot::open`. `OpenOptions` supplies a validated CPU
graph, explicit device windows, interrupt state, A-profile setup, command-dial
encoders, device resources, and initial memory images. The function builds the
same `board::factory::Graph`, strict device bus and `fujimod_emulator_session::Session` used by
the rest of the emulator. `xp5_device_windows` converts the SoC's blocks
and the body's hardware to device windows; callers supply any run-specific device
options and firmware bytes.

For catalog-backed startup facts, `xp5_startup_from_profile` converts a
caller-selected firmware profile and resolved SoC into processor reset state,
GIC initialization, and A-profile timer configuration. It consumes declared
register and hardware facts only; the caller still selects the profile and
provides all firmware memory images.

`xp5_apply_run_scene` maps a resolved application scene's frame timing and
command-image values onto caller-owned XP5 device windows before assembly.

Discovery callers can install explicit AArch64 callee substitutions with
`Board::install_discovery_callee_stubs`. The API rejects strict boards and
reports each requested substitution and its hit count in board state.

Initial memory images must fit declared physical RAM and cannot overlap. The
XP5 open function accepts those bytes without comparing them to a bundled
firmware hash. The caller selects the firmware inputs and loading layout.
