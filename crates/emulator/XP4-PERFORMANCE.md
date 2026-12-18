# XP4 emulation speed (X-T4)

Notes from profiling the X-T4 2.12 firmware on both CPU backends: where the
time goes, what the speed changes do, how they were checked, and what is left.
Times are from an arm64 Mac unless marked. Written in December 2026.

## Measuring

Workloads:

- **700M boot**: power on and run 700 million emulated instructions, through
  the firmware's start-up.
- **Post-boot scenarios** from a booted snapshot: idle, menu, playback, an
  AF-S half press, and a manual-focus capture.
- **RAW conversion**: the in-camera RAW CONVERSION of a real RAF.

Compare CPU time, not wall time, and alternate the two builds (A, B, A, B, …)
for at least three rounds. Other load on the machine moves wall time by tens
of percent; only interleaved medians mean anything.

Rosetta 2 runs an x86-64 build correctly but is no benchmark: it retranslates
every page the JIT writes. Compare x86-64 changes with host-neutral counts
instead (blocks translated, native runs, single steps, cache flushes).

## The exactness gate

A speed change must leave emulated behaviour bit-identical on both backends.
Each change was checked with:

1. All four cores' registers every 5M instructions through the 700M boot (140
   rows): identical between Unicorn, Dynarmic and main.
2. Core 1's instruction points between 46.8M and 46.9M instructions (18,940
   hits): identical.
3. The scenario tests: same pass/fail, byte-identical screens.
4. FPSCR and FPEXC on every row of (1). This caught an x86-64-only IXC leak
   (#963).
5. RAW conversion: byte-identical converted JPEG.
6. Crate tests, including the board tests built with `--features dynarmic`
   as CI runs them.

## Where the time went

A profile of the 700M boot on Dynarmic, before these changes (main-thread
samples):

| Function                                 | Samples |
| ---------------------------------------- | ------: |
| `dynarmic_run` (guest code, compiles)    |  ~3,260 |
| `dynarmic_step` (single steps)           |  ~1,670 |
| `complete_mmio`                          |    ~860 |
| `wake_dependents`                        |     582 |
| `observe_instruction`                    |    450+ |
| `refresh_deadlines`                      |     401 |
| `changed_deadlines` (one `Vec` per call) |    ~250 |

- Most single steps came from the board's all-memory store hook while an
  exclusive reservation is live. It forced A32 single steps.
- Countdown timers expired millions of times per boot with an interrupt pulse
  that changed nothing, and each expiry woke and re-planned every device
  deadline.
- The firmware flips FPEXC.EN on task switches and interrupts (4,000–7,000
  times per core per boot). The VFP enable bit was part of Dynarmic's
  translation context, so 17% of compiles were the same block compiled again.
- On Unicorn: 53% guest code, 13% translation, 24% slow-path loads and stores
  (mostly MMIO), 6% TLB fills. The A7 store hook was removed and re-added
  around each framework reservation (785k times per boot), and each change
  made later page-flag misses rescan the hook list (2–4% of the Unicorn boot).

## The changes

First: #921 (X-T4 on Dynarmic, exact against Unicorn), #933 (cheaper PC
witnesses and deadline bookkeeping), #943 (Unicorn store hook parked instead
of deleted).

Then, all landed on main by 1 December 2026 (some through landing pull
requests that replayed them onto main):

| PR               | What it does                                                                                                                                                                                 | Helps                   |
| ---------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------- |
| #931             | Keeps A7 cores in native Dynarmic batches while a reservation is live; steps run tails; fill loops beside watches                                                                            | Dynarmic                |
| #936             | Keeps inline pages across lazy VFP switches; skips IR verification in release builds                                                                                                         | Dynarmic                |
| #977             | Takes the VFP enable bit out of the translation context                                                                                                                                      | Dynarmic                |
| #967             | Finds the next block faster (dispatch cache)                                                                                                                                                 | Dynarmic, arm64 and x64 |
| #973             | Hashes arm64 block tables and per-page code bookkeeping                                                                                                                                      | Dynarmic arm64          |
| #980             | Same for x64                                                                                                                                                                                 | Dynarmic x64            |
| #952             | Ports the arm64-only fast paths to x64: get/set elimination, translation contexts, prefix ticks after a memory abort, inline store checks, fast dispatch, inline LDM/STM checks, loop proofs | Dynarmic x64            |
| #956             | Timed and projected word reads on x64                                                                                                                                                        | Dynarmic x64            |
| #963             | Runs x64 block lookups under the host MXCSR (fixes an FPSCR.IXC leak)                                                                                                                        | Dynarmic x64            |
| #950             | Rebuilds Dynarmic sources the embedder patch stops changing                                                                                                                                  | builds                  |
| #932             | Skips countdown expiries whose interrupt pulse changes nothing (the largest single gain)                                                                                                     | both                    |
| #945, #953, #959 | Reuse device deadlines until an input that can change them changes; declare the inputs of the sensor chain, GPIO and countdowns                                                              | both                    |
| #961             | Completes quiet A7 SEVs and CBAR reads inside the engine                                                                                                                                     | both                    |
| #968             | Keeps the instruction budget when a slice resumes in place                                                                                                                                   | both                    |
| #938             | Reuses the LCDC image when a rotated buffer holds the same rows                                                                                                                              | both                    |
| #970             | Faster DMP vector-renderer stroke coverage and pixmap copies                                                                                                                                 | both                    |
| #976             | Pins Unicorn with page hook matches cached across watched-state changes                                                                                                                      | Unicorn                 |

The [Dynarmic fork](https://github.com/openfugaku/dynarmic/tree/fujimod)
now contains the backend changes. Update the pinned submodule in
`crates/emulator-cpu-dynarmic/vendor/dynarmic` to pick up changes to the JIT.

## Results

All of these changes together against main (#921, #933 and #943 included), CPU
time, medians of three interleaved rounds. These were measured before #973,
#976, #977 and #980 were added.

|                     | Dynarmic            | Unicorn              |
| ------------------- | ------------------- | -------------------- |
| 700M boot           | 21.4 → 6.8 s (3.1×) | 25.5 → 13.4 s (1.9×) |
| Post-boot scenarios | 50.9 → 9.4 s (5.4×) | 73.3 → 26.3 s (2.8×) |
| RAW conversion test | 398 → 49 s (8.1×)   | 316 → 95 s (3.3×)    |

Against #921 alone (before #933 and #943), Dynarmic's RAW conversion went from
707 s to 49 s.

Later additions, each measured on its own base (host instructions retired in
the 700M boot unless noted):

- #973: −6.9% on arm64 Dynarmic (user time −5.7%).
- #977: −2.4%, also −2.4% across the post-boot scenarios.
- #967: Dynarmic's C++ block lookups miss 5.3% of the time instead of 47.9%.
- #980: 36% fewer table compares per lookup on x64.
- #976: −2.5% on Unicorn.
- #970: the DMP renderer's share of the menu fell from 6.0% to 2.7% of the
  emulation thread.

## x86-64 hosts

Most of the gain is in board code and Dynarmic-crate Rust, so it carries over
to any host and to Unicorn. Measured on Unicorn, the backend-neutral yardstick,
about 60% of the boot speed-up and 80% of the RAW-conversion speed-up came from
board-level work.

Before #952, x64 Dynarmic took exact but slow paths:

- Get/set elimination was off under FujiMod's config.
- There were no translation contexts, so every MMU control change flushed the
  whole code cache.
- Each memory instruction ended a block.
- Reservation-time and code-page stores evicted inline pages.
- Timed and projected device reads became an abort plus a replay (#956).

With the x64 ports, the same boot under Rosetta, host-neutral counts:

|                       | before | after |
| --------------------- | -----: | ----: |
| Native runs           |  50.4M | 14.5M |
| Single steps          |  56.7M | 10.3M |
| A32 blocks translated |  20.5M | 0.17M |

That matches arm64's translation count. Wall time under Rosetta went from
2,624 s to 124 s. That number is only a hint; real timings need a real x86-64
machine.

The x86-64 gate ran Dynarmic only: Unicorn crashes under Rosetta. Registers,
FPSCR and FPEXC matched the arm64 builds over all 140 rows.

## Left

- On Unicorn the board still installs and removes (parks) the A7 store hook
  around framework reservations, about 785k switches per boot. Every
  exact-looking way to avoid them changes which stores advance the exclusive
  monitor's write epoch, which checkpoints save. Removing them is a decision
  about that state, not a pure speed-up.
- The remaining Dynarmic time is mostly JIT compiles of new code, guest code
  itself and MMIO completion. Further board-side work (incremental MMIO
  deadlines, more quiet-deadline skips) helps every backend and host.
- Validate the x64 ports on a real x86-64 machine with the gate above, and time
  them there.
