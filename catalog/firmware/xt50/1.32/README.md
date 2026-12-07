# X-T50 1.32 experimental loader start

This profile starts the unmodified update at the loader's reconstructed EL1
handoff, completes the stock first-run setup screens, navigates the shooting
menu, and saves a full-size JPEG of the synthetic scene to an emulated SD card
in P/S/A/M with manual focus. Stock shutdown writes settings that survive a fresh VM start when
flash, the retained power-controller header and RTC are restored together.
It remains an experimental bring-up profile and does not establish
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
| Memory | Both reference manifests cover the still arena through `0x80000000`; X-T5 also declares higher capture/playback regions | X-T50 table `0x1a33010` confirms the same four channels; PLAY exercises channel 3 |
| Preview source | The [shared scene input](../../../../crates/emulator-imaging/README.md) supports `XT5_SCENE=bars` | Verified below; the default gray source is not itself a display failure |
| Battery and optics | Reference bodies declare a fuel gauge; X-T5 declares lens-mount and stabilizer wiring | Gauge, lens and stabilizer interfaces now exercised below; physical calibration remains unmeasured |
| Processing completion | Shared completion blocks and the DV720 register aperture already exist; [PR #1062](https://github.com/justjake/fujimod/pull/1062) fixes lost GIC pulses | Reuse its interrupt fix; DV720 job execution remains unmodeled |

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
assumptions. Initial shooting startup needs RAM through `0x80000000`: buffer-layout routine
`0x30d26ac` declares a 20 MiB arena at `0x7ec00000`, which shooting
initialization clears at `0x3160150`. The earlier `0x68000000` bound covered
the Linux/shared arenas in `0x3172d7c` but omitted this buffer. Installed
capacity is unmeasured. The memory table at `0x1a33010`, used by
`0x14a1038`, `0x14a13ac` and `0x14a1638`, declares four 1 GiB channels at
`0`, `0x40000000`, `0x80000000` and `0x1c0000000`. The profile now also maps
channels 2/3 following the X-T5 reference. P/S/A/M playback initializes its
SQLite heap at `0x1d4001000`; without channel 3 the first heap-header write
at `0x64e5234` fails at `0x1d4001004`. Channel 3's first 16 KiB granule stays
reserved for the declared bus drain, as in the reference profile.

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
windows and can overrun during a long window. Portable snapshots now include
the M4 companion-device domain. A successful export alone does not qualify
restoring a complete firmware session; check resumed execution separately.

The run report and stop reason determine the progress reached. In particular,
`counts_as_boot: true` means the run is eligible as strict evidence, not that
startup reached REC. Shooting-screen, saved capture and cold-start persistence
evidence are recorded below.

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
so this override is not part of the default profile.

The implementation now reuses the interrupt commit from
[PR #1062](https://github.com/justjake/fujimod/pull/1062),
`2f13bcaf103f40455cfe0950be1dc7f2c170aaaa`, without its unrelated X-M5 frame
timing change. The existing host `pulse_irq` contract latches a completion
until acknowledgement even on a level-configured line. The fix implements
that contract in GICv3 and makes the completion device use it. Its GIC and
device regression tests are included unchanged. A fresh 22-second X-T50
input run now completes 196 jobs at `0xffd28000` without the level/reset
override; the remaining `aiproc` wait still prevents the transition. There
are no strict failures or unmodeled accesses. Next work is DV720 job execution,
then menu, capture and shutdown/cold-restart validation.

Further isolated completion experiments identify the next interfaces. The
neural job path at `0x6581234` registers selector `0xae`, which the interrupt
table at `0x1a2b350` maps to GIC 224. Unit 0 submits a descriptor through the
DV720 aperture at `0xffe00000`: `+0x804=1` starts work, and the completion
path waits for `+0x808` to become nonzero. The later DMA inspection below
corrects the initial interpretation of `+0x810`: it points to the embedded
RISC-V program, not the neural command list. A temporary completion-only stand-in advances this wait, but does
not execute neural commands or write their results. It is excluded from the
profile and is not evidence of functional image processing.

With that diagnostic intervention, a shutdown probe reaches the sensor-unit
reset handshake: `0x3235528` writes zero to `0xff948400` through `0x144b7c8`,
then polls bit 0 for **one** through `0x144b800`. The shared model currently
retained the written zero indefinitely at that point. Neither this observation
nor the completion stand-in established successful shutdown. The later P/S/A/M
run below reaches the same handshake without that stand-in; the opt-in reset
model described at the end of this document resolves this specific wait.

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

### Battery-gauge attachment and interrupted I2C transfers

The stock I2C client table at `0x1a29c00` has 24 sixteen-byte rows;
`0x147bdf8` indexes it. Row 8 (`0x1a29c80`) selects seven-bit address
`0x36` on bus 1. Strict execution probes that address at `0xff925000`.
The X-T50 now uses the same bounded fuel-gauge endpoint as the X-T5 and
X100VI: a declared charge sample at registers 4/5 and retained configuration
writes. This is a protocol match, not identification of the installed chip.

Connecting the gauge exposed a real controller omission. At 610054404 guest
ticks the driver wrote `BCR=0x40` to `0xff925004` (return address
`0x147af00`) while a byte was pending. Clearing MSS requests STOP; the model
previously refused every control write during a byte. STOP now cancels the
pending byte, releases the target and lowers the interrupt. A canceled event
cannot modify the target or consume a later transfer. Address, transmit and
receive cancellation are covered by a shared-controller regression test.
The existing X-T50 bus timing remains 1 ms per byte; no other body profile
or timing changes.

A fresh 13-second strict Hypervisor/Unicorn run with the setup actions, SD
card and `XT5_SCENE=bars` reaches the shooting screen with no failure or
unmodeled accesses. The gauge is acknowledged, its register pointer reaches
6 after the two-byte charge read, and the stock driver writes its calibration
registers. This fixes gauge attachment and timeout recovery; it does not
resolve the separate processing-completion waits described above.

### X-mount lens attachment

The X-T50 reuses the X-T5's existing XF18-55 virtual lens and connector model.
The stock lens state machine at `0x14e64a0..0x14e679c` accesses the same
connector pins: detect GPIO 0.11, sense GPIO 10.0/10.1/10.2, supplies GPIO
15.9/15.10, and ready GPIO 14.1 with function 3. The SPI0 transport and ready
interrupt assignments (131/115) come from the reference profile; the X-T50's
actual protocol exchange exercises this connection.

A 13-second strict setup run completes one identification read, one catalog
read and one extended read, transfers 112156 serial frames, and accepts
stock focus and aperture commands. The virtual lens is powered, its focus
target reaches 3082, and its aperture target reaches 18. The LCD displays
the synthetic bars with the stock shooting overlay and battery indicator;
there are no failures or unmodeled accesses. These observations validate
attachment and protocol progress, not optical calibration, autofocus accuracy
or still capture. The lens change is confined to the X-T50 body description.

### AUTO/manual lever

Scanner rows 67/68 at `0x1d4cbc0` read GPIO 15.7 high/low. The key-name
decoder at `0x1252734` identifies their physical codes `0x12b`/`0x12c` as
`KEY_CODE_SR_AUTO`/`KEY_CODE_SR_MANUAL`. The panel now exposes those two
electrical positions through the existing catalog lever. Prepend this action
to the setup script to select P/S/A/M before startup:

```json
{"at_ms": 0, "set": {"control": "AUTO", "position": "manual"}}
```

Position `AUTO` restores scene AUTO. Initial AUTO preserves the earlier
pulled-high input. This switch does not set a firmware mode or event directly.
With P/S/A/M selected, the input sequence advances beyond the earlier
processing wait and reaches the playback heap initialization described above.
After adding the high DRAM channels, a 22-second strict run passes that
initialization, accepts power OFF and displays the stock **SENSOR CLEANING**
screen. It has no failure or unmodeled-access frontier, but shutdown does not
finish: `imgdc` polls `0xff948400` bit 0 at `0x144b81c`, called by
`0x3235560`. The card still has only 11 dirty sectors, so the preceding shutter
input does not establish a saved still. This run disables parallel windows
and overlapping settlement through the existing diagnostic controls;
intermittent native cache-barrier stalls can otherwise prevent setup.

The barrier issue is also recorded in existing upstream work:
[PR #825](https://github.com/justjake/fujimod/pull/825) bounds native multicast
progress, and [PR #1066](https://github.com/justjake/fujimod/pull/1066) records
an X100VI quantum-sensitive barrier. Those CPU changes are not included here.
Reducing this X-T50 Hypervisor run's quantum to 100 instead stalled at the
loader's first implementation-defined system-register access; keep 1000 for
this reproduction. These limits are distinct from strict peripheral refusals.

### Regression checks

The following receipt records revision `b596498` on 2026-12-07; its counts
and startup observations are historical, not validation of later revisions.
That build also starts unmodified X-T5 4.31 and X100VI 1.31 updates to
their language setup screens in strict Hypervisor/Unicorn runs of 3 and 5
guest seconds respectively, with no failures or unmodeled accesses. These
are startup smoke checks, not full capture regressions. Earlier X100VI
attempts encountered the native barrier above, including before any I2C
transaction; an unchanged-controller comparison also failed to reach the
setup screen within 5 seconds.

Affected catalog/resolution, device, I2C, GIC, XP5 IO/board, emulator and boot
suites pass. These include 422 emulator tests (2 ignored), 140 boot tests,
100 XP5-board tests, and the upstream pulse and new STOP-cancellation
regressions. The GPIO-switch test exercises AUTO/manual levels and restores
the initial pose; other bodies retain an empty GPIO-switch list. Catalog
format, TypeScript source policy, Rust format and whitespace checks pass.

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

### Sensor-unit reset and DV720 DMA inspection

The X-T50 body now opts into the sensor unit's reset/ready handshake at
`0xff948400`: write zero, observe not-ready, then ready bit 0 returns after
a declared 1 us. That latency is unmeasured. The reset-only probe initially
left adjacent words unchanged; the finite-operation model below also clears
the unit's own configuration/status on reset. Other bodies
keep the previous plain register behavior. Device tests cover the deadline,
restart/cancel and stale events, checkpoint restoration, and isolation from
a concurrently active trigger channel.

A 23-second P/S/A/M run passes the former `0x3235528` reset wait; `imgdc`
returns to its normal queue at `0x3374834`. SENSOR CLEANING still remains
on screen in this probe, power-off is false, and all eight flash ranges
are identical to the earlier export. Clearing this one handshake does not
by itself establish a complete shutdown or settings persistence.

A separate 15-second AUTO run exposes the first DV720 workload. `+0x810`
is `0x3fe00100`, where the DMA contents are RV32 instructions, beginning
with register initialization. The program initializes its device window
at `0xffe00000` and a software mailbox at `0x3fe05000`; the mailbox holds
command address `0x3fe06590`, length `0x264` eight-byte units, and start=1.
Those RAM locations are observations of this firmware, not hardware
constants suitable for a device model.

An isolated Unicorn 2.1.4 RV32 probe executes 1,282 instructions from that
upload and reaches its initial WFI at program offset `0x3cc`. After an
explicit diagnostic resume, it reaches undocumented instruction `0x00004023`
at offset `0x7d8`, before consuming the job. The adjacent helper at `0x7cc`
contains `0x00005023`; both are followed by FENCE. Their semantics have not
been established. The probe uses zero-filled MMIO and does not model the
interrupt or accelerator, so it is ISA investigation, not boot evidence.
Neither instruction is silently treated as a no-op in the emulator.

The 4,896-byte list contains 47 neural layers. Its register-write packets
match the public [DMP kernel driver's command conversion and submission](https://github.com/DigitalMediaProfessionals/dv-kernel-driver/blob/master/src/command.c):
47 writes each to registers `0x2000`, `0x20`, `0x21` (19 words), and `0x10`,
followed by one write to `0x108`. The first layer takes a 416x416x3 input
and produces 32 channels with a 3x3 convolution; subsequent layers include
depthwise convolution, ReLU6, pooling, and elementwise addition, with FP16
weights. The final layer operates on 13x13x120 data.

Thus the missing implementation includes the embedded processor, its
register protocol, and neural arithmetic/output DMA. A completion pulse
alone cannot establish successful inference. The checked-in profile still
uses the original register aperture, and the completion-only diagnostic
remains excluded.

### Focus selector and stabilizer feedback

The focus selector drives ADC 8 and 9: S is high/low, C low/low, M low/high.
Decoder `0x14f7a04` reads configuration halfwords `0x3834`/`0x3836` (2048)
and hysteresis widths `0x38d0`/`0x38d2` (1024). Samples 0 and 4095 lie
outside the 1536..2560 hysteresis region. A caller-manifest test reaches
the stock MF overlay. The panel now exposes `focus=S`, `focus=C`, and
`focus=M` (also AF-S/AF-C/MF); the initial body input is S instead of
the previously undecoded high/high combination.

The X-T50 companion sends a 41-word position-sensor stream from
`0xfa23975c` to `0xff928044` through DMA request 32. Its send/read/end
operations match the existing X-T5 capture sequencer, and it programs
PWM channels 2, 4, and 0. The X-T50 body now connects that sequencer to
the existing `xt5-stabilizer-stage` model. The stage center, gain, lag,
and 20 us latency are borrowed virtual parameters, not measurements of
the X-T50 mechanism. No other body's wiring or stage parameters change.

### Saved still capture

A 25-second strict Hypervisor A53 / Unicorn M4 run, with P/S/A/M, MF,
`XT5_SCENE=bars`, the stabilizer connection above and a file-backed FAT32
SD card, saves `DCIM/100_FUJI/DSCF0001.JPG`. Independent decoding verifies:

- 1,697,541 bytes, 7728 x 5152 pixels; the picture contains the synthetic bars.
- EXIF Make `FUJIFILM`, Model `X-T50`, DateTime `2026:01:01 00:00:17`.
- SHA-256 `d23d8022533407eeba3aa2c7ca84a4799016c970e2c88fa86d0d6db23c0cf092`.

The card also contains the stock `UPD/X-T50` directory and
`FFDB/FFXFER.DAT`. The run has no strict failure or unmodeled frontier.
This validates the stock capture/file-writing path using the emulator's
existing synthetic imaging/codec models; it does not validate real sensor
RAW development, autofocus or optical calibration. The run took about
630 host seconds; the companion's stabilizer feedback is currently expensive.

Use `camera.sd_card = {"present": true, "image": "PATH_TO_FAT32_IMAGE"}`
with a caller-supplied, writable SDHC image (at least 2 GiB). The existing
CLI writes modified sectors back to this image when the run ends. Preserve
the original if it contains other evidence. After the first-run actions,
hold half-press across the full-press and its release:

```json
[
  {"at_ms": 0, "set": {"control": "AUTO", "position": "manual"}},
  {"at_ms": 0, "set": {"control": "focus", "position": "MF"}},
  {"at_ms": 13000, "press": {"control": "S1", "hold_ms": 2000}},
  {"at_ms": 14000, "press": {"control": "S2", "hold_ms": 300}}
]
```

These actions supplement the setup script; they are not a complete setup
script themselves. Releasing S2 returns to half-press, so S1 must be released
after S2. The original successful long run supplied the MF ADC samples
through a caller manifest; the panel action now supplies the same samples.
Several inputs changed together relative to earlier probes (MF, shutter
release ordering, card backing and stabilizer connection), so this run does
not isolate which of them was necessary for capture.

Power OFF at 20 seconds still leaves SENSOR CLEANING on screen at 25 seconds
in this run, with all eight flash ranges unchanged. Capture success therefore
does not establish settings retention across a fresh boot.

### Sensor cleaning completion and cold-start settings

After reset, dust-reduction start `0x33a261c` configures the unit, clears
`+0x424`, writes start at `+0x404` and returns to the task queue. It installs
callback `0x33a25ec` through logical interrupt `0x81`; table `0x1a2b350`
maps that to INTID 168. Completion `0x33a2500` writes `+0x428` and `+0x424`,
unregisters the interrupt and finishes the cleaning operation. The output
pins are GPIO 11.8/11.9, configured through logical pins `0x6b`/`0x6c`.

The opt-in finite unit model now starts a declared 1 ms operation, latches
completion at `+0x42c`, masks its interrupt through `+0x428`, and acknowledges
it through W1C `+0x424`. Stop/reset cancels pending work. Reset also clears
the unit's configuration, mask and status; other sensor channels are preserved.
Timing and mask/status semantics are inferences from the driver, not physical
measurements. The model represents the completion interface of a virtual
actuator; it does not synthesize the electrical waveform or model dust removal.
Continuous operation is refused. Tests cover completion, masking, acknowledgement,
stop/reset cancellation, invalid starts, deadlines and checkpoint restoration.

In the 23-second `unit-sequence` probe, power OFF at 17 seconds completes
cleaning, disables the display, stops the M4 and reaches the A53's final
power-cut loop at `0x3143f04`. Flash changes by 373,351 bytes in
`0xf6000000..0xf7000000` and 69,206 bytes in `0xf7000000..0xf8000000`.
This probe disconnects the stabilizer sequencer to shorten diagnosis;
the normal profile keeps it connected. The PMIC model does not yet cut VM
power, so the runner still ends at its guest-time limit rather than reporting
`power_off`. That flag is not a reliable test of stock XP5 shutdown completion.

A fresh eight-second VM, with no setup-button actions, restores that 128 MiB
flash image through `camera.flash_image`, the observed power-controller
registers `0x1f..0x22` and RTC, and their reconstructed reset-stage handoff.
It goes directly to the shooting screen with English UI and MF. This is a
fresh CPU boot, not checkpoint resume or a generated settings intervention.
The `bLanguage` byte at `0x282a656` (setter `0x12d8570`, backup offset
`0x49e`) is 1 after shutdown and remains 1 in the separate cold-start AF-S
probe, matching the English selection made during setup.
A controlled repeat with the normal stabilizer feedback connected and the
same fresh virtual SD card also reaches the shooting screen in eight seconds
and retains that language byte. No setup-button actions are replayed.
The saved header is `[0, 0, 14, 48182]` as four little-endian halfwords;
the earlier pre-shutdown header was `[0, 0, 15, 47926]`.

For a caller-managed restart, export all eight flash ranges as described
above, retain the power header and clock from the power-controller endpoint,
and supply the header at handoff `0x18e28` with validity at `0x18e24`, following
reset routine `0x3d30`. The profile begins after that routine, so this handoff
must be reconstructed along with the device inputs. Restoring flash alone
does not reproduce retained power state. Automatic XP5 power cycling and
state-file management are not implemented by these changes.

A repeat with stabilizer feedback and the previously captured file-backed
card retains that language byte but stops during flash loading at
`0x15851e0`, polling a completion bitmap for `0xf`, with parallel windows and
overlapping settlement disabled. Repeating with the default scheduler and
a copy of the same card completes an eight-second strict cold boot to the
shooting screen: the bitmap is `0xf`, the language byte remains 1, and the
saved JPEG's size and SHA-256 are unchanged. Thus the retained flash/header
and saved-card combination does work; the diagnostic scheduling overrides
are not a generally reliable workaround for native startup stalls.

The public X100VI [PR #1066](https://github.com/justjake/fujimod/pull/1066)
also supplies a PAF completion fix for MENU/Q/PLAY. A local opt-in trial on
X-T50 did not resolve MENU: its PAF registers remained untouched in both
MF and AF-S. That trial is excluded; its similar symptom does not establish
the same cause. The later closed-flash comparison below establishes menu
entry without the PAF trial.

### SD card-detect contact

Scanner row 2 at `0x1d4cc10` identifies `KEY_CODE_CARD_DET` (physical key
`0x08`). Its type-2 GPIO selector is `0x000b000c`, with asserted level zero.
The scanner at `0x14f7fe4..0x14f7ff8` compares that level with the GPIO read;
helper `0x1474f18` uses the selector's high halfword as the port and low
halfword as the pin. This establishes GPIO 11.12 active low.

The body now connects that contact to `sd-host-0` through `hardware.card_slots`.
Previously the host reported a present card while the scanner's detect pad
remained high. With the same fresh virtual card, port 11's external input
changes from `0xffef` to `0xefef`. The existing SD host assembly supplies this
level from the caller's card-presence input; no firmware state drives it.

The catalog-to-host regression now checks X-T50 as well as X-E5, and the
existing contact test covers present/absent media and active-low polarity.
Both tests pass, together with the catalog slot validation, canonical catalog
format, TypeScript source policy and Rust formatting checks. Clippy with
`-D warnings` currently stops on five existing lints in unchanged
`catalog-bulk`, `catalog-controls` and `emulator-devices` code.

This contact correction alone did not resolve shooting-menu entry. A strict
eight-second Hypervisor/Unicorn cold boot restores the saved flash/header/RTC,
keeps the normal stabilizer and default scheduler, selects P/S/A/M and MF at
time zero, and presses MENU for 500 ms at both 4000 and 6500 ms. It reaches
the shooting screen without failures or unmodeled accesses, but neither press
opens the menu. At the end, current UI `0x28d96a8` is REC (`3`), pending UI
`0x28d96b4` is zero, and menu node `0x2530aa8` and active flag `0x25326b0`
are zero. These are observations, not inputs to the device model.
An otherwise identical first attempt stalled at the known native startup
barrier `0x15b9374`, before releasing the M4; it supplies no menu evidence.

### Closed-flash input and shooting-menu entry

Scanner row 69 at `0x1d4d688` identifies `KEY_CODE_FLASH_POPUP` (physical key
`0x4e`). Its type-2 GPIO selector is `0x000d0005`, asserted high. The previous
pulled-high default therefore reported a raised built-in flash. The body now
declares that contact and supplies GPIO 13.5 low for a closed flash at startup.
This is an external switch input, not a firmware-mode override.

A six-second comparison keeps the retained flash/header/RTC, fresh SD card,
normal stabilizer, P/S/A/M and MF inputs, and the 500 ms MENU press at 4000 ms.
Adding only a time-zero GPIO 13.5-low action opens the stock **IMAGE QUALITY
SETTING** menu. Scanner row 69 becomes inactive; menu active `0x25326b0`
becomes 1 and menu node `0x2530aa8` becomes `0x1972040`. Current UI remains
REC (`3`): opening this shooting menu does not change it to SETUP_REC.
The run is strict, ends at six guest seconds, and has no failure or unmodeled
access. The closed-flash input removes the menu blocker in this scenario;
raised-flash operation and the flash charging path remain unqualified.

The [shooting-menu actions](../../../../examples/xt50/shooting-menu.actions.json)
exercise MENU, focus-stick down and BACK after a retained-settings cold start.
Use the saved flash/header/RTC recipe above, a fresh present SD card and
`picture: "bars"`, with `--actions examples/xt50/shooting-menu.actions.json
--seconds 10 --wall-seconds 720 --quantum 1000`. The body supplies the closed
flash by default, so this script needs no GPIO override or firmware write.

A final ten-second strict run with the rebuilt body and that script displays
the Image Quality menu, moves the highlight from IMAGE SIZE to IMAGE QUALITY,
and returns to the shooting overlay after BACK at 7500 ms. It ends at the
guest-time limit with no failure or unmodeled access. Current UI is REC (`3`),
pending UI and menu active are zero, cursor is 1, and the English language byte
remains 1. The menu node stays cached at `0x1972040` after exit, so a nonzero
node alone does not establish an open menu. GPIO scanner rows confirm a
present card and closed flash. This verifies menu entry, one cursor movement
and return to shooting; it does not qualify every menu item or setting write.

### Fresh setup and the REC system-mode word

A fourteen-second strict boot also reaches the shooting overlay from fresh
storage. Use the stock update, a fresh present SD card, `picture: "bars"`,
the Hypervisor engine, interactive execution and quantum 1000. Prepend the
time-zero AUTO `manual` and focus `MF` positions from the shooting-menu
actions to the [setup actions](../../../../examples/xt50/setup.actions.json).
This run supplies no retained flash image or handoff header.

At fourteen guest seconds, current UI `0x028d96a8` and the 32-bit system-mode
word `0x029ad140` both read `3`. Pending UI `0x028d96b4` and menu active
`0x025326b0` read `0`. The final LCD publication is nonblack, 960-by-640,
sequence 183, and shows the shooting overlay. The run has no failure, discovery callee stubs
or unmodeled system operation; every status sample has empty frontier and
unmodeled lists. These are emulator observations, not physical-camera reads.

The stock getter at `0x015e5810` loads the system-mode word. Its twelve bytes
have SHA-256
`71cbf9063a19f311b70d522d3902431ef84a3aeeeb0d2738e1f20a98b079fa88`.
REC validation for this fresh setup path therefore expects system mode `3`.

A second fresh boot adds MENU at 14500 ms (500 ms hold), focus-stick down at
17000 ms (100 ms), and BACK at 18000 ms (100 ms), then ends at nineteen guest
seconds. Saved LCD frames show IMAGE SIZE selected, then IMAGE QUALITY,
then the shooting overlay. System mode and current UI remain `3`; pending
UI and menu active are `0`, and the cursor is `1`. Failure, frontier and
unmodeled-operation lists are empty. Both stock identity checks match:

- `0x015840a8`, 36 bytes: SHA-256
  `a10d520501f6679b3979c786c7808491d5583ff68d3f3ff90651bf49eb8d8645`.
- `0x0314f398`, 180 bytes: SHA-256
  `4e3b8783cc2fcdaec72a28adb604409af1ccd18f4c3ad945d250cb7502c4c5a3`.

This confirms physical menu input after fresh setup as well as the retained
settings path above. USB remote-menu control remains unqualified.

### Diagnostic artifact size and export cost

The retained 128 MiB flash image previously expanded into a 2,795,291,230-byte
`board-state.json`. Native board artifacts now put large buffers in an adjacent
binary file, with path/offset/length/encoding references in the JSON. The format
and selective reader API are documented in the
[emulator README](../../../../crates/emulator/README.md#diagnostic-board-artifacts).
This changes diagnostic output, not device checkpoints or guest execution.

A four-second strict cold boot using the retained flash/header/RTC, captured
SD card, normal stabilizer feedback and default scheduler reaches the shooting
screen without setup actions. This run uses the explicit camera input
`"picture": "bars"`. Its artifact sizes are:

- `board-state.json`: 9,823,309 bytes.
- Referenced binary file: 136,681,360 bytes.
- Combined size: 146,504,669 bytes, about 95% smaller than the earlier JSON.

All 32,768 exported flash pages compare byte for byte with the supplied 128 MiB
image. Exported RGBA bytes match the final PNG; the language byte remains 1,
and the saved JPEG retains the size and SHA-256 above. The artifact includes
all 20 companion-domain devices and has no remaining large inline scalar
buffers or strict failure. The guest stops at its requested time limit.

Measured time from the runner's end marker to the first post-mortem dump is
0.47 seconds. That includes output/card finalization as well as artifact
export; it is not an isolated serialization benchmark. Total wall time is
153.94 seconds for four guest seconds. Removing the large JSON allocation
does not resolve the runtime cost of emulation.

The following receipt records revision `a3bc9a8` on 2026-12-07; its counts
and failures are historical, not results for later revisions.
The affected boot, CLI, device, display and storage suites pass 368 tests;
the emulator core passes 424 tests with two ignored and the existing A53/M4
quiescence assertion failing in both ordinary and single-test-thread suite
runs. Its earlier baseline failures are recorded above. Final-build stock
X-T5 4.31 and X100VI 1.31 startup checks reach their language screens in three
and five guest seconds respectively, with no strict failures or frontier.
Those checks validate startup and diagnostic export, not capture on those bodies.

### Movie audio input

The X-T50 run declares synthetic silence at 48 kHz for both XP5 audio serial
interfaces. This enables the shared serial-audio and DMA models when the stock
DRIVE menu enters its Movie selection. Without an audio input, the default
reset-only interface refuses the format-register read at `0xff91c00c`.
The sample rate is an explicit model input, not a measured X-T50 clock rate.
This configuration alone does not qualify Movie standby, recording or audio
on a physical camera.
