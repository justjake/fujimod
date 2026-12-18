<h1 align="center">
  <img src="docs/openfugaku.svg" alt="OpenFugaku" width="112" height="112"><br>
  Fujimod
</h1>

This repo contains open source tooling that can help developers access camera
internals and work on mods. We’re gathering on the
[FujiHack.org Discord](https://discord.gg/UZXDktvAZP) to collaborate.

If you want to help by testing Fujimod firmware on your camera,
[head to fujimod.com](https://fujimod.com/). Due to copyright, we can’t distribute
ready-made builds of Fujimod since it’s based on the official firmware. Use the
homepage to build a Fujimod SD card in your browser. For the X70, **Launch
Fujimod** downloads the official firmware and runs it with Fujimod in the
emulator. The firmware file stays on your computer and is never uploaded.

Camera tools, emulation and firmware mods. The browser application lives in
[apps/web](apps/web/README.md), including its body definitions, patch
interpreter, runtime adapter and browser checks. The shared
[emulator UI](packages/emulator-ui/README.md) lives in `packages/emulator-ui/`.

Use `mise install`, then work in `apps/web`:

```sh
pnpm install --frozen-lockfile
cd apps/web
pnpm test
pnpm run dev
```

The root `web-build`, `web-test` and `web-preview` mise tasks run from that
application directory. `web-test` runs both `@fujimod/emulator-ui` tests and the
web app tests through `apps/web`'s `pnpm test`. The Web deploy workflow deploys `main`
to `fujimod.com` nightly when it changed, reusing the deployed emulator runtimes and
media; a maintainer deploys new runtimes by hand
([apps/web/DEPLOYMENT.md](apps/web/DEPLOYMENT.md)). Merging does not deploy.

## Planned

The Fujimod firmware modification itself is not yet open source, but we’re
working on it!

## Rust libraries

Enable `camera-sdk` for [stock Fujifilm camera support](SDK.md) through
`fujimod::camera`. Start there for PC AUTO SAVE, photo geotagging, gallery
browsing, camera control, custom settings, backups and RAW conversion.

The root Cargo workspace contains reusable implementation crates under `crates/`.
The `fujimod` facade exposes components through optional features; enable `usb`
for `fujimod::usb`. The [workflow crate](crates/workflows/README.md), exposed through
`fujimod::workflows`, provides checked uploads and camera workflows. The [USB crate](crates/usb/README.md) provides the initial
asynchronous service/debug protocol implementation.
The [catalog crates](crates/catalog/README.md) load caller-selected firmware
data: the reference catalog through `fujimod::catalog`, and the service
definitions USB uses through `fujimod::catalog_service`.
Enable the `emulator` feature for `fujimod::emulator`; execution, device models
and processor backends live in separate crates under `crates/emulator*`.
The Python package exposes the same execution core through `fujimod.emulator`.
On ARM64 and x86-64 Linux and macOS, `fujimod-emulator boot` and `open` use
Dynarmic by default for exact EXR II, XP4, and X-Processor Pro runs and for
the XP5 Cortex-M4. The XP5 Cortex-A53s use the selected board engine. Pass
`--cpu-backend unicorn` to select Unicorn for the cores that would use Dynarmic.
The native JIT build needs the recursive Git submodules,
CMake, Ninja, and Boost headers. `--no-default-features` builds the CLI with Unicorn.
A named snapshot keeps its saved CPU backend when the launch leaves backend
selection to the emulator.
Every emulator change follows [program-independent emulation](crates/emulator/PROGRAM_INDEPENDENCE.md):
devices, scheduling and the CPU backend never infer what the emulated program
is doing from its code, addresses or state.

External EXR II board composers can consume `fujimod_emulator_exr2_boot_serial::BootSerialBlocks::devices()` into their device graph. Register each `Some(Mapping)` window and attach each `None` entry as an unmapped event device; the returned devices share one serial state and coordinator.

```sh
mise run rust-test   # cargo nextest run, then the doc tests
cargo clippy --workspace --all-targets --all-features -- -D warnings
```

Cargo links every file directly under a crate's `tests/` into its own test
binary, so a crate keeps its integration tests as modules of one
`tests/integration/` binary. A test that changes process-wide state, such as
an environment variable, goes in a separate binary with the tests that share
that state.

Every member depends on `fujimod-workspace-hack`, which
[cargo-hakari](https://docs.rs/cargo-hakari) generates so that any package
selection builds third-party crates with the same features and reuses one
compiled copy. After adding or changing a dependency, run `mise run rust-hack`
(`mise install` provides `cargo-hakari`);
CI fails when the crate is out of date. `fujimod-unicorn-sys` compiles the
Unicorn C archive with no features, so every feature set, test and binary of
the CPU backend shares one archive per profile.

`cargo nextest run` and `cargo test` build the default debug profile.
Fast optimized development builds (`--release`, `scripts/python_extension.py`,
the emulator worker) share `release`, which rebuilds in seconds: Fujimod
crates at opt-level 2 without LTO, incremental, with dependencies fully
optimized. `--profile release-web` adds ThinLTO for the web emulator and web wheels; it runs about 5% faster and links for about 40 seconds longer. CI builds its tests with `ci`, which differs from the debug profile only in debug info and incremental state.

`mise run emulator-build` uses the incremental release profile on Linux and
macOS. Pass `-- --pgo` for a ThinLTO build with the checked-in host profile.
See [the native emulator build](crates/emulator/README.md#build-on-linux-or-macos)
for profile availability and training.

The core also builds for WebUSB. See the USB crate's
[Wasm checks](crates/usb/README.md#wasm-core-checks) for the JS-runtime tests;
the [JavaScript package](bindings/javascript/README.md) provides typed browser
APIs over the same core. Python in Pyodide uses the
[WebUSB adapter](bindings/python/PYODIDE.md) with that initialized module.

The [Python package](bindings/python/README.md) lives in `bindings/python/`.

Rust owns each browser USB device for the page's lifetime. Local sessions and
remote controllers are both clients of that one nusb owner, with one session
ownership lock. The browser end runs the Rust/Wasm exporter; JavaScript only
routes its network messages. Sharing attaches or detaches peers independently
of the physical connection. See [USB sharing](crates/usb-proxy/SHARING.md).

The JavaScript/Wasm package lives in `bindings/javascript/`. Binding crates are
members of this same workspace. Each directory owns its language package;
implementation crates remain independent of PyO3 and wasm-bindgen. The browser
application stays in `apps/web/` and consumes the JavaScript package as needed.

The [shared binding generator](bindings/generator/README.md) derives service
value wrappers, command/action factories, structured replies and language exports
from Rust declarations. Routine service features need only Rust code; shared
adapters handle execution and language boundaries.

## Continuous integration

See [CI.md](CI.md) for the required checks, local commands, coverage reports and
the distinction between public tests and firmware-dependent rehearsals.

## License

Fujimod is distributed under the GNU General Public License, version 2. See
[LICENSE](LICENSE). The emulator runtime links Unicorn Engine, which is GPLv2
as well; the source and modifications we use are in the
[`openfugaku/unicorn`](https://github.com/openfugaku/unicorn) fork at the commit
recorded as `unicorn_commit` in the runtime's `build.json`.
