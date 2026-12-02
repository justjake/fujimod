# X-T50 1.32 experimental loader start

This profile starts the unmodified update at the loader's reconstructed EL1
handoff, completes the stock first-run setup screens, and reaches the shooting
screen with a synthetic preview. It remains an experimental bring-up profile;
capture and settings persistence are not validated, and it does not establish
support for installing FujiMod on a camera. No camera flash or boot-ROM capture
was used.

The required update is `FWUP0033.DAT`, 110561484 bytes, SHA-256
`2c360848736985531db407c8597911f1b701b4a854dc3b9b949ccc9f7b274212`.
The emulator checks this identity and each mapped section's digest. Firmware
bytes are supplied by the caller and are not included in the repository.

## Reference profiles

Start further bring-up from the existing [X-T5 body](../../../bodies/xt5/body.json)
and [X100VI body](../../../bodies/x100vi/body.json), checking their shared XP5
models and tests before tracing a new X-T50 stall. Use X-T5 as the main board
reference; X100VI provides another sensor, display, and power reference.
Their [X-T5 manifest](../../xt5/4.31/xp5-boot/manifest.toml) and
[X100VI manifest](../../x100vi/1.31/xp5-boot/manifest.toml) also record why
particular memory regions are needed. Confirm X-T50-specific pin assignments,
memory extents, and reset inputs before adding them to this body.

| Area | Existing starting point | X-T50 follow-up |
| --- | --- | --- |
| Sensor power | Both reference bodies declare GPIO 4.4 output feedback | Now reused and verified through stock shooting startup |
| Sensor and receiver | All three select the shared X-Trans 5 HR part and XP5 receiver models | Keep shared register behavior; check differences at the actual failing interface |
| Memory | Both reference manifests cover the still arena through `0x80000000`; X-T5 also declares higher capture/playback regions | The low arena is confirmed; higher regions need X-T50 evidence |
| Preview source | The [shared scene input](../../../../crates/emulator-imaging/README.md) supports `XT5_SCENE=bars` | Verified below; the default gray source is not itself a display failure |
| Battery and optics | Reference bodies declare a fuel gauge; X-T5 declares lens-mount and stabilizer wiring | Compare these omissions with X-T50 accesses before inventing new models or changing shared defaults |
| Processing completion | Shared completion blocks and the DV720 register aperture already exist | Resolve the remaining handshake limitations; do not substitute task flags or older firmware patches |

## Startup evidence

All addresses below are from this exact update. DAT offsets address the original
file; raw data is XOR-decoded with `0xff`. Compressed streams use method 4.

| Fact | Evidence |
| --- | --- |
| Loader at `0x81000`, length `0x1e2c0`, entry `0x99190` | Raw section header at DAT `0xc02bc`; section-0 descriptor at DAT `0x64030c` |
| Application at `0x11c1000`, initialized length `0xbb6000`, entry `0x15c97c8` | Decoded header of stream at DAT `0x9c02bc`, checked against the section-6 descriptor |
| Recording application at `0x2c2d000`, length `0x1561000` | Decoded header of stream at DAT `0x11002bc` |
| EL1 entry `0x991ec` | Loader `0x991c0..0x991e8` programs ELR_EL3 and SPSR_EL3, then executes ERET |
| `x19=core`, `x20=application entry`, `x21=0x18cd0` | Reset `0x2318..0x232c` and loader `0x99190..0x991b4` |
| `VBAR_EL1=0x9a800` | Loader `0x991a0..0x991b4` |
| Descriptor tables at `0x40000` and `0x40800` | Reset `0x27b4..0x2814` copies `0x800` bytes from DAT `0x6402bc` and `0x1202bc` |
| Hardware-information size `0x5ec` | Loader `0x9c308` copies the reset buffer to `0xeeeb0` |
| Boot setup at `0xff800000`, length `0x12000` | Update envelope and setup; SHA-256 `96a39ff275db2d8593d23ee5a97b613da84ab8ed9bd98c5aa43d34e6cee71a9d` |

Only the initialized portion of section 6 is mapped. Its decoded stream also
contains nonresident data. The UI overlay stream is verified separately and
left for stock flash loading. The raw loader supplies the application's low
helper routines, including `0x9ed88` and `0x9eda0`.

## Virtual board assumptions

The reset stage normally constructs the hardware-information buffer from real
devices. This handoff reconstructs the normal power-switch path: released GPIO
samples, empty boot traces, startup word `4`, empty user-profile headers, and
untrained flash parameters. Zero initialization supplies unspecified fields.
These are virtual inputs, not readings captured from an X-T50.

`xt50-emulated-nor` presents JEDEC `0x20bb20`, 64 KiB erase blocks and 256-byte
pages. The X-T50 reset table at `0x13928` and application table at `0x1d4be28`
support this device; geometry is at `0x1d4bdb8`. The installed chip has not been
identified. The firmware also supports other IDs. The flash handoff's `0x10b`
is the reset fallback at `0xa514`.

The four reset stack tops are `0x202c0`, `0x272c0`, `0x2e2c0`, and `0x352c0`.
Stock loader code immediately replaces them. Reset establishes CPACR_EL1 and
the interrupt group enables. PSTATE's D/A masks and inherited SCTLR_EL1 remain
assumptions. The DRAM mapping ends at `0x80000000`: buffer-layout routine
`0x30d26ac` declares a 20 MiB arena at `0x7ec00000`, which shooting
initialization clears at `0x3160150`. The earlier `0x68000000` bound covered
the Linux/shared arenas in `0x3172d7c` but omitted this buffer. Installed
capacity is unmeasured.

The barrier routine at `0x15b92d4` performs discarded reads through loader
helper `0x9ed88`, bracketed by barriers. Flag bits 1, 2, and 3 select
`0x68000000`, `0x80000000`, and `0x1c0000000`. They are declared as A53 bus-drain
endpoints. Strict execution first reached the `0x68000000` read at approximately
34 ms of guest time. They do not extend the declared RAM region.

The body uses the existing X-Trans CMOS 5 HR sensor model, a nominal thermistor
input, a valid virtual clock, and empty SD sockets. Its synthetic scene runs at
approximately 30 frames per second; I2C byte timing is a virtual 1 ms assumption.
Reset's GPIO table at `0xfcb8` establishes port 12's `0x0580` output latch.
GPIO 11.4 is held low for an empty hot shoe, following the presence check at
`0x15061a0`. The SPI8 power path at `0x14c80b0` polls status after each byte;
its client row at `0x1a28918` selects GPIO 15.15 active high. Further peripheral wiring,
settings, display, and readiness observations must be established by execution.
Strict mode remains enabled; discovery runs do not establish a successful boot.

The stock M4 program is loaded and released by the A53 firmware itself. Its
routine `0xb6f4` selects GPIO 11.5 active low. Startup at `0x106b8` sends the BIS
configuration sequence and reads revision nibbles with commands `0xa1/0xa2`.
The existing bounded BIS model implements that protocol. Routine `0xb780`
selects GPIO 11.3 active low; startup at `0x107ce` writes `0x05` to register
`0x12`, polls its reset bit, then programs the LSM6DS-compatible gyro interface.
Exact silicon identities remain unknown. Zero revision, sample, temperature,
and motion values are declared virtual inputs.

The SPI4 peer is described by its 16-bit command/register protocol, without a
chip identity. Client row `0x1a28558` selects GPIO 12.7 active low; routine
`0x1579e9c` sends command/data word pairs with bit 15 marking a read. The existing
serial-command endpoint retains writes and supplies only its modeled behavior.

Both panel command paths use SPI5. LCD open `0x15284b4` selects client 4 at
`0x1a285b8`: GPIO 12.8 active low, mode 0, eight bits. Writer `0x152856c` sends
`register << 1` and data. EVF open `0x1529ee4` selects client 12 at `0x1a28738`:
GPIO 12.10 active low, mode 2, eight bits; writer `0x1529dc0` sends the register
and data. The declared command endpoints cover those writes. The separate
16-bit EVF read path at `0x152b728` is unsupported and must fail if reached.
SPI3 external-flash transfers require an accessory-presence sample on GPIO
11.4; no endpoint is installed for the empty hot shoe.

## Reproduce

On Apple Silicon, build the native emulator and sign it with the repository's
Hypervisor entitlement. The A53 cores use Hypervisor; the M4 uses Unicorn.

```sh
cargo build --locked --release -p fujimod-emulator-cli --no-default-features
codesign --sign - --force --entitlements crates/emulator-cli/entitlements.plist \
  target/release/fujimod-emulator
target/release/fujimod-emulator boot \
  --camera '{"body":"xt50","firmware":"1.32","engine":"hypervisor","execution_policy":"interactive","firmware_files":{"update":"/path/to/FWUP0033.DAT"}}' \
  --seconds 10 --wall-seconds 120 --status-every 0.01 --quantum 1000 \
  --output /tmp/xt50-132-boot
```

Other hosts can select `engine: "unicorn"`; the all-Unicorn run is substantially
slower during RAM initialization. Host time limits are checked between guest
windows and can overrun during a long window. Portable snapshots currently
cannot save the M4 device domain.

The run report and stop reason determine the progress reached. In particular,
`counts_as_boot: true` means the run is eligible as strict evidence, not that
startup reached REC. No successful shooting-screen observation is declared.

## Validation

### Controls, setup, and the shooting-mode boundary

The 1.32 scanner table at `0x1d4cbc0` has 95 records of 40 bytes. Its
physical-key codes agree with the key-name decoder near `0x1252500`. ADC
samples are cached at `0x21744e0`; the factory configuration supplies the
accepted bands. The body now declares these independent contacts:

| Wire | Controls and samples (12-bit ADC) |
| --- | --- |
| ADC 1 | Playback 3408, DRIVE/Delete 2842, Q 2213 |
| ADC 2 | MENU/OK 2213, BACK 3408, AE-L 2842, focus-stick push 394 |
| ADC 14 | Focus stick up 1604, down 3408, left 2842, right 2213 |

ADC 1 is read by callback `0x14f7870`; ADC 2 by `0x14f76a4`. The four
direction rows read ADC 14 directly. Releases restore the body's sample
4095. Combined contacts on one ladder, diagonals, and unlocated dials are
not declared. Shutter scanner rows 15/16 read GPIO 0.0/0.1 active low
through `0x14f80f4` and `0x1474f18`. Power callback `0x14f6e88` reads the
inverted bit 10 of power-controller register 0; the panel exposes ON/OFF.

Use the camera JSON from the command above, adding
`"sd_card":{"present":true,"files":{}}`, and run with:

```sh
--actions examples/xt50/setup.actions.json \
--seconds 12 --wall-seconds 120 --output /tmp/xt50-setup
```

The script selects English, accepts GMT+0, changes the year to 2026, and
accepts the application introduction and standard power-off temperature.
The physical inputs advance the stock UI. This first exposed an unmapped
write at `0x7ec00000`; the corrected RAM extent removes that failure.

Before sensor-power feedback was declared, a 25-second strict run with a
formatted virtual SD card, followed by MENU, BACK, playback, half-press and
full-press, reached a blank enabled LCD with both OSD and picture layers
disabled. It had no failure or unmodeled-access frontier, but no shooting-screen
observation. The sensor accepted 849 configuration writes; the receiver
remained unarmed and produced zero frames.
The SD card initialized, read about 4 MiB and had 11 dirty sectors; those
writes do not establish a captured image. No live view, shooting menu, or
successful shutter capture was demonstrated in that run.

### Sensor-power feedback and shooting startup

GPIO 4.4 senses its own sensor-power output latch. The stock pin table at
`0x1c37140` maps logical pin 1 to `0x40004`; both the output accessor
`0x16209c0` and input accessor `0x1620a5c` use that row. The power-state check
at `0x33ba034` reads it before `0x33760cc` chooses cold initialization or
mode switching. A high input with a low output incorrectly selects mode
switching: the receiver driver remains uninitialized (`0x5289a10 == 0`),
register writes are skipped, and image initialization waits forever for
event bit `0x20` at `0x33c8564` (the following trace label is `TS_END`).

The body now declares output-to-input feedback on GPIO 4.4 using the existing
GPIO model. No shared device or CPU behavior changed. This is a board-wiring
inference from the stock accessors and initialization sequence, not a measured
electrical characteristic. Firmware addresses above are debugging evidence;
the feedback consumes only the GPIO output latch.

With this connection, a 12-second strict Hypervisor A53 / Unicorn M4 run
using the setup script and virtual SD card reaches the 960x640 shooting
screen. Receiver 0 initializes and produces 124 frames; the LCD has both
OSD and picture enabled. There are no failures, unmodeled accesses, patches,
or discovery interventions. With no explicit scene input the preview is flat
gray, the shared model's default source. Repeating the same 12-second run with
`XT5_SCENE=bars` renders the existing color-bar source under the stock shooting
overlay, without an emulator change. This validates the synthetic preview
route, not sensor/image-processing fidelity or a saved still.

Follow-up runs of 22 and 23 seconds exercise menu, playback, shutter, and
power-off inputs. They do not yet establish a shooting-menu response, capture,
or completed shutdown. A later wait in `saclac` at `0x32e5850` needs event bit
`0x1000`; its request goes through the `subjdc` task, which is waiting for bit
`0x2` at `0x345536c`. The completion block at `0xffd28000` has finished one
request, but its pulsed interrupt is not retained by the level-configured GIC
INTID 220. Exported flash still matches the earlier stalled setup image.

An isolated caller-manifest experiment holds that completion interrupt high
until a write to the block's reset word (`+0`). The driver programs GIC 220
as level-sensitive, unregisters it in its initialization callback
(`0x14b022c`), and resets the block through `0x14b0514`. The experiment lets
`subjdc` pass its initialization wait and produces 269 block completions in
22 seconds. A later `aiproc` wait for bit `0x1` remains, with return addresses
`0x31606f8` and `0x658130c`; shutdown and flash persistence still do not
complete. The reset/acknowledgement law is an unverified hardware hypothesis,
so this override is not part of the default profile. Next work is to establish
that handshake and the neural-processing completion path, then repeat menu,
capture, and shutdown/cold-restart checks.

The earlier stalled runs also investigated persistence. Flash was exported
through eight 16 MiB
`--dump` ranges spanning `0xf0000000..0xf8000000`, concatenated in address
order, and restored through `camera.flash_image`. This restores the medium
before execution, not a CPU snapshot. Flash alone repeats language setup.
The power controller also retains the eight-byte header in registers
`0x1f..0x22` and the RTC. Reset routine `0x3d30` copies that header to the
loader handoff at `0x18e28`, validates byte 6 (`0x36`) and its byte checksum,
and writes validity at `0x18e24`.

A separate cold-start experiment restored the observed power registers,
RTC, and corresponding reset handoff with a caller manifest. It skipped
language/area/date setup, but still used Japanese and repeated the remaining
prompts: the main settings record had not been committed. Moving the power
switch OFF after the blank-screen stall changed its hardware register but
did not complete shutdown or change flash. The sensor-power connection above
resolves the earlier startup wait; full settings persistence remains unverified.

The CLI now accepts XP5 switch-position and HDMI actions (its admission
check previously refused them unconditionally), and XP5 `boot` accepts a
complete 128 MiB `camera.flash_image`, resolved relative to the camera JSON.
The flash image contains proprietary firmware and must stay outside Git.

### Earlier startup validation

The verified update decodes into the declared mappings and all section hashes
match. Catalog and catalog-resolution tests pass (83 tests), as do the Unicorn
backend tests (374 tests). The macOS build fix was exercised with
`hw.cachelinesize` denied by the host sandbox and a clean pinned Unicorn tree.
The TypeScript source policy check passes with the locked workspace dependencies
installed; no TypeScript source changed.

Strict Hypervisor execution reaches the unmodified application, releases the
M4, and executes the companion's peripheral initialization and idle loop.
With the BIS and gyro attachments present, a bounded run reached 288121 M4
instructions and 2481 M4 register callbacks without an unsupported access.
Earlier strict stops identified the missing M4 serial peer and the A53
`0x68000000` drain; those connections are now declared.

An initial extended run stopped on its host-time budget after 605.85 seconds,
at 146000000 guest ticks (146 ms), before display initialization. Timing probes
identified a scheduler problem: SPI/DMA dependency notifications bounced
between the shared bus and the M4 domain until the relay's 10000-pass cap on
many register accesses. Receiving a notification was incorrectly published as
a fresh device change, even when the receiving device had no effect due.

The scheduler implementation comes unchanged from
[upstream PR #1059](https://github.com/justjake/fujimod/pull/1059), commit
`65dc850db81ea808c8006683b41de8970457445a`. It refreshes local deadlines without
echoing quiet notifications across domain links, including deferred dependency
passes. A dependent that advances still publishes its change. The additional
regression test `cyclic_domain_dependencies_settle_and_relay_later_changes`
fails on the original implementation and verifies both settling and subsequent
input changes. It passes alongside the upstream regression. No firmware code,
PCs, software flags, or task structures participate in the scheduler fix.

With PR #1059, a strict Hypervisor cold boot completed ten seconds of guest time
in 26.21 seconds of measured execution time. The first display frame appeared at
354927819 guest ticks (approximately 355 ms), after 2.67 seconds of measured
execution time. The captured 960x640 stock UI shows the first-run language
selection screen. All four A53 cores and the M4 remained released, with no
failure, frontier, unmodeled access, patches, or discovery stubs. The run stopped
normally at its guest-time limit. Native interactive timing varies between runs.

The emulator library suite with PR #1059 reports 422 passing tests, no failures,
and two ignored tests. All four engine-selection integration tests pass.
One existing concurrent test,
`a53_mmio_interrupts_the_running_m4_without_losing_thumb_entries`, fails
intermittently at its quiescence assertion in earlier runs. It failed five of
ten isolated runs with the original bus implementation; it passed in this
suite run and has not been changed.

These earlier runs established stock startup through display initialization.
The setup/control and shooting-screen observations above extend that result;
physical installation remains outside this experiment.
