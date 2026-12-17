# Working in Fujimod

Always spell the brand **Fujimod**, with a lowercase m. Preserve exact case
for existing identifiers, protocol constants and recorded evidence.

Use TypeScript for all maintained browser, worker, Node, build and test source
(`.ts`, `.mts`, `.cts`, `.tsx`). Do not add JavaScript source files or executable
inline HTML scripts. Generate browser/wasm-bindgen JavaScript only in ignored
build directories. Keep types in the implementation rather than handwritten
`.d.ts` facades for untyped code.

Every TypeScript configuration must explicitly disable `allowJs`, including
inherited effective settings. Never pass `--allowJs` to tooling. Check source,
scripts and tests without `@ts-nocheck`, `@ts-ignore`, blanket `any` or weakened
compiler checks. Run `pnpm run check:typescript-policy` and the affected type
checks and tests before committing. The policy check runs in CI.

Checked-in generated files carry `.generated` before their extension
(`control-ids.generated.json`). Never edit them by hand: change their inputs or
generator and regenerate. Their checks fail when the checked-in copy differs
from a fresh generation. Never mix generated and hand-authored content in one
file: a generator writes whole files, and hand-authored facts live in separate
files that generators only read.

Never put binary data larger than 128 bytes in JSON, whether as base64, hex or
number arrays. Write it to a separate binary file and reference that file by path from the JSON.

## Emulation

Emulator devices, scheduling and CPU backends follow
[program-independent emulation](crates/emulator/PROGRAM_INDEPENDENCE.md). They
consume only register accesses, modeled peers, external inputs, virtual time and
DMA, never PCs, firmware addresses, recognized code or software state. A CPU
fast-forward is allowed only for a loop proven from the instructions being
executed, with a regression test against execution without it.

## Configuration

Library code takes every input from its caller: a run definition, a camera
description, a constructor option or an API call. It never reads environment
variables. An environment variable is a hidden, process-wide input: it escapes
run definitions, checkpoints and review, and two cameras in one process cannot
differ in it. Add an explicit option instead, settable when the camera is
created and, where it can change, through the runtime API.

Only a command-line program (`src/bin/`, a crate's `src/main.rs`) may read the
environment, and even there prefer a flag. Cargo build scripts (`build.rs`) read
what Cargo sets. `crates/crate-graph/tests/environment.rs` enforces this: the
reads that remain are listed in `crates/crate-graph/environment.json`, a new one
fails, and the list only shrinks. Never add an entry.

## Checkouts and commits

Work on a topic branch and open a pull request against `main`; nothing is
committed to `main` directly. Push after every commit so no work stays only on
one machine, and rebase onto the pull request's base often with
`mise run rebase` (`-- --base BRANCH` where `gh` cannot look the base up). In a checkout several agents share,
commit with `mise run commit -- -m "Describe the change" PATHS...`
(`scripts/git/commit.py`) rather than staging by hand.

A pull request that changes anything visible includes screenshots of the
changed screens in its description. Publish them with
`mise run pr-screenshots -- --pr NUMBER IMAGE...` and paste the Markdown it
prints; update them when the visible change does.

GitHub Actions workflows run only on `workflow_dispatch`, started by a person.
Do not add `push`, `pull_request`, `schedule` or other automatic triggers.
