# Native emulator

`fujimod-emulator` runs catalog hardware models with caller-selected firmware
and inputs. Native camera startup supports EXR II, X-Processor Pro, XP4, and
XP5. Unsupported hardware stops execution and remains visible in the JSON
report.

[XP4-PERFORMANCE.md](XP4-PERFORMANCE.md) has notes on X-T4 emulation speed: profiles,
the speed changes, and the gate used to keep both CPU backends exact.

## Build on Linux or macOS

Install the platform's C/C++ development tools (the Xcode Command Line Tools
on macOS), initialize the recursive submodules, and run `mise install` from
the repository root.

```sh
mise run emulator-build
```

The CLI and `uv run --locked python scripts/python_extension.py` use Cargo's
incremental release profile for development builds. The CLI is installed at
`target/release-emulator/fujimod-emulator`, under `CARGO_TARGET_DIR` when set.

Run `mise run emulator-build -- --pgo` or add `--pgo` to the Python command
for ThinLTO with the shared profile from `crates/emulator/profiles/<host>.tar.zst`.
Git LFS supplies bundles for macOS arm64 and Linux arm64. An optimized build
fetches its bundle if the checkout has only a pointer. If that fetch fails,
the build warns and uses the incremental release profile. A missing or
incompatible bundle also uses the incremental release profile, including on
Linux x86-64. Each build invokes Cargo once and needs no training firmware.

## Refresh a profile

On a machine with the training firmware, run the explicit training command.
Place the candidate in a scratch directory and record its printed SHA-256
before updating the checked-in bundle.

```sh
mise run emulator-pgo-train -- /path/to/training-fleet.json /path/to/candidates
```

The fleet JSON array must cover every native startup family. Each entry's
`camera` field names a camera JSON file relative to the fleet manifest. Name
the firmware inputs in each camera file. Its input paths resolve from that
camera file's directory.

| Startup family          | Additional entry fields              | Pass check                                                                                |
| ----------------------- | ------------------------------------ | ----------------------------------------------------------------------------------------- |
| EXR II                  | None                                 | A fresh catalog camera open reaches REC.                                                  |
| X-Processor Pro and XP4 | `instructions` and `shooting_frames` | The application run reaches its instruction limit and produces a verified shooting frame. |
| XP5                     | `seconds` and `shooting_frames`      | The run reaches its guest-time limit and produces a verified shooting frame.              |

Use a positive integer for each budget. Where a shooting-frame check is
required, `shooting_frames` is an array of SHA-256 hashes of the decoded RGBA
pixels, with one hash per approved screenshot. Verify the shooting screen in a
normal run before adding its hash. To compute it from an exported frame, run
this command from the repository root.

```sh
uv run --locked python -c 'import hashlib, sys; from PIL import Image; print(hashlib.sha256(Image.open(sys.argv[1]).convert("RGBA").tobytes()).hexdigest())' frame.png
```

Use the same firmware, scene and startup inputs in training that produced
the verified frame. Firmware and ROM files stay local. Training requires
two passing boots per camera through each frontend. On Apple Silicon, XP5
uses HVF for the A53s and training signs the CLI and a scratch copy of the
Python interpreter with the Hypervisor entitlement. Linux uses Unicorn for
the A53s. Pass
`--training-engine unicorn` to select Unicorn A53s on Apple Silicon.

The task merges the accepted Rust profiles with `llvm-profdata merge --sparse`
and compresses the host bundle with Zstandard. Linux training requires GCC
to collect Unicorn's C counters, which are used by compatible GCC builds. The
compilers can reuse counters from functions whose control flow still matches
after source changes. Training replaces the candidate only after the entire
fleet passes.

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
([Opening an emulated camera](../emulator-camera/README.md)). `--camera` may also be a file path or
`-` for standard input, and `--actions` a list of timed inputs. Unsupported start entries or physical inputs are
refused during preparation.

The update and any required boot ROM must match the selected catalog entry.
Without `firmware_files`, the CLI reads them from the firmware library. In a
camera file, relative input paths resolve from that file's directory. With
inline JSON or standard input, they resolve from the current directory.

The default NAND contains the selected update and erased settings space.
The RTC starts at 2000-01-01 and the external image is fixed gray. These are
declared inputs, not camera calibration. First-start language/date pages are
accepted through calibrated MENU/OK ADC presses on the guest timeline. The
report distinguishes normal REC (`system_mode` 1) and first-start REC (3).
It includes pending-operation state and never counts a discovery run as a boot.

Optional persistent inputs and execution policy:

- The [camera description](../emulator-camera/README.md#the-camera-description)
  accepts `nand_image` for a committed NAND JSON image exported by the emulator,
  or a complete 128 MiB main-area image (without OOB/spare bytes) whose firmware
  prefix matches the selected update. The committed format verifies geometry
  and firmware base identity.
- The EXR II Rust boot input can supply the 16-byte MCU persistent packet,
  including marker byte `0xaa` at offset 14 and an eight-bit zero sum. User
  settings stored in NAND belong in the NAND image.
- `--instruction-limit COUNT`: a positive instruction budget. The EXR II
  boot path defaults to two billion instructions.
- The camera description's `execution_policy` selects `interactive` or
  `exact`; choose `exact` to stop at instruction boundaries.

The command prints a JSON report and exits 0 at REC, 2 at an instruction limit
or execution frontier, and 1 for invalid inputs or screenshot errors. A requested
PNG captures the currently composed LCD without advancing the guest. Input
files are read only; firmware-written settings remain in the session's medium.

The `run_report` in the native CLI receipt records time spent in the board
scheduler, guest time, wall time per guest second, and instruction counts and
rates for each core. The first presented frame and the observed shooting screen
each have a guest and wall timestamp. A milestone is null until the runner
observes it. A camera without a REC observer can still report its first frame.

The report ranks devices by estimated service time. It counts mapped accesses
serviced by the board or its device workers and times one in every 1,024 on
each path. Reads completed inside a CPU engine incur no board service.
Set `FUJIMOD_DEVICE_COSTS=0` before opening a board to disable device sampling
for overhead comparisons. `FUJIMOD_ACCESS_HISTOGRAM` remains opt-in for
per-register detail.

Rust embedding passes a resolved run and startup inputs to
`fujimod_emulator_boot::open`. It returns a `Camera` holding a
`fujimod_emulator_session::Session`. The board owns execution, and the session
supplies inputs and passive observations. `to_rec` advances a mutable session
and returns the stopped report. No Python runtime is required. The Python
package exposes the same construction through `fujimod.emulator.Board.from_inputs`.

## Generic SDHC embedding

`fujimod_emulator_ip::sdhci::host::SdHost` takes `Options` and `Wiring { card, contacts, irq }`; `SdHost::new_polled` accepts an unconnected interrupt output. Register base, protocol, transfer and clock ticks, RCA, and RAM extent are caller inputs. `Card` bounds sector access and dirty storage; the host bounds DMA and PIO transfers and supports multi-block data CRC faults through `inject_data_fault`.

`Options.initialization_fault` is a typed `InitializationFault` policy, defaulting to `None` when omitted from constructor JSON. `RejectCmd8` makes a valid CMD8 finish after `transfer_ticks` with Command Timeout Error (`0x32` bit 0) and Error Interrupt (`0x30` bit 15), without Command Complete or a new response. Error status and signal enables control the routed IRQ. W1C clears the latched statuses; resetting the controller or retrying CMD8 does not remove the policy. Checkpoints retain pending command timing and reject a receiving host with a different policy. Diagnostic state and fingerprints include the policy.

Physical contacts remain independent: clone `fujimod_emulator_devices::parts::card_contacts::Contacts` for host and board wiring, and use `Contacts::set(present, protected)` to change them. An initialization fault does not change card detect, write protection, or media content. Present State reports presence; protected writes, absent-card commands, and contact changes during a transfer refuse execution. `replace_card` requires an idle host and advances the medium revision. EXR II `Model::SdHost.options` and XP5 SD `controller` options accept `initialization_fault: "reject_cmd8"` without changing their contact or interrupt wiring. Session card presence/protection controls remain separate from this construction-time policy.

## Diagnostic board artifacts

Native CLI runs that write `board-state.json` keep large payloads in adjacent
`board-state-data-NNNNNN.bin` files. The JSON keeps the existing board/device
structure; a large scalar buffer is replaced by a reference:

```json
{"$binary":{"path":"board-state-data-000001.bin","offset":0,"length":4096,"encoding":"u8"}}
```

Offsets and lengths are bytes. `u8` represents a JSON array of integers in
0..255, `utf8` a string, and `cbor` a numeric/boolean/null array, including
nested arrays, with values and dimensions preserved. Long text uses `utf8`
too, so binary data encoded as hex or base64 cannot evade the 128-byte inline
limit. A register array's encoding describes its saved JSON values, not the
hardware's register width. `$binary` is reserved for these references.

The JSON and its referenced files travel together. Payload files are unique
per export, and the JSON is replaced only after the data is written. Existing
payload files are retained so a reader of an earlier export remains valid.
Delete a run directory as a unit when its artifacts are no longer needed.

Rust tools can use `fujimod_emulator_boot::state_artifact::Reader::new(json_path)`
and `Reader::expand(selected_value)` to read only the field under investigation.
`Reader::bytes(reference)` returns its encoded bytes directly. The
`state_artifact::read(json_path)` convenience function expands a complete
artifact and also accepts legacy inline JSON; whole-image expansion can
allocate large arrays and is unnecessary for routine register inspection.
Readers reject invalid references, paths outside the artifact directory, and
out-of-file ranges. These diagnostic files do not replace machine snapshots.

`Board::export_state` takes an explicit binary sink. Devices with large owned
buffers override `Device::export_state` to avoid constructing JSON numbers
first; XP5 flash pages and display pixels use this path. Other models retain
their existing observations through a lossless compaction adapter. Export
does not issue MMIO, advance virtual time, or restore device state.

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
harnesses are refused. Portable CPU encoding depends on the backend and model.
For example, Unicorn encodes Cortex-R5F, Cortex-A7, Cortex-M4 and ArmV8-A state,
and Cortex-M4 export requires a supported processor state.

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
