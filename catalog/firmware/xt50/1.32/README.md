# X-T50 1.32 experimental loader start

This profile starts the unmodified update at the loader's reconstructed EL1
handoff and reaches the stock first-run language setup screen. It is a
bring-up profile, not a validated REC boot or support for installing FujiMod
on a camera. No camera flash or boot-ROM capture was used.

The required update is `FWUP0033.DAT`, 110561484 bytes, SHA-256
`2c360848736985531db407c8597911f1b701b4a854dc3b9b949ccc9f7b274212`.
The emulator checks this identity and each mapped section's digest. Firmware
bytes are supplied by the caller and are not included in the repository.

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
assumptions. The initial DRAM extent follows the application's memory-map
routine at `0x3172d7c`; installed capacity is unmeasured.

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

The verified update decodes into the declared mappings and all section hashes
match. Catalog and catalog-resolution tests pass (83 tests), as do the Unicorn
backend tests (374 tests). The macOS build fix was exercised with
`hw.cachelinesize` denied by the host sandbox and a clean pinned Unicorn tree.
The TypeScript policy check could not resolve its configurations because this
checkout has no installed `node_modules/typescript`; no TypeScript source changed.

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

The first-run UI establishes stock startup through display initialization.
There is still no shooting-screen observation, validated REC capture, or
validated physical-control mapping. Setup completion and REC remain follow-up
work; physical installation remains outside this experiment.
