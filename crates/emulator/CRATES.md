# Emulator crate layout

Cargo recompiles every crate downstream of a change. The goal is that an edit to
one device model rebuilds that model's crate and the final crates that link it:
under a second for the model's unit tests and two to three seconds for the
release Python extension, with emulation no slower than before.

## Crate graph

From the bottom of the graph to the top:

1. `fujimod-emulator-cpu` and its backends.
2. `fujimod-emulator-devices`, the device interface. It holds the `Device`
   trait, bus, `Cx`/`Host`, graph, checkpoint, fingerprint, record, signals,
   work, map, math and the test host. It also holds everything that crosses a
   model boundary:
   - the capability traits sessions and bindings call on devices
     (`capability`);
   - handles that models share with each other and with sessions (pins and
     pads, pulse outputs, card contacts, encoder inputs, lens bridge registers,
     the lens focus, aperture and focus-axis position, the EXR II interrupt
     outputs and their routes, HDMI sinks, XP5 pins and panel clocks, scanout
     frames);
   - the NAND and SD card media that plans, sessions and controllers exchange.

   It contains no device implementation. Two crates sit in the same layer:
   `fujimod-emulator-storage` (host-side FAT services over card media) and the
   image interface `fujimod-emulator-imaging`: scene,
   sensor and image frames and their pixels, the handles and option and spec
   types plans name, image layout, statistics frames, exposure and optics
   declarations, film and packed color, and the EXR II ISP interface. Its
   types are concrete with private fields, except the sensor images and
   exposures an image frame carries, which are `SensorImage` and
   `SensorExposure` trait objects; `SensorDecoders` decodes their checkpoints
   and RAF files. The implementation is two model crates:
   `fujimod-emulator-image-formation` (exposure sampling, optical projection,
   radiometric rendering) and `fujimod-emulator-image-processing` (analysis
   laws, RAW development, resampling, separable filters, RAF reading, the
   scene's optical blur, the clocked frame source and the ISP parameter
   bank). The EXR II ISP input crate registers the frame source and parameter
   bank constructors and the sensor decoders.
   `fujimod-emulator-exr2-resources` holds the EXR II device wires, media and
   inputs, and the image part behind its `ImageResources` trait;
   `fujimod-emulator-exr2-images` implements the image part: the image wires
   (frame period, image grid, exposure, ISP parameters, memory outputs,
   streams, output channels, phase edges) and the image, statistics and
   sensor inputs, and installs the preparation that builds a run's image
   inputs. Only the models that read images, the EXR II board and the
   bindings that inspect image inputs name it, so an image interface edit
   does not rebuild the resources, the plan, the session, preparation, the
   boot crate or the models that name no image type.

3. Plan crates: each family's checked board description and construction
   interface, such as `fujimod-emulator-exr2-plan`. A plan carries each model's
   options as JSON for the model crate to decode, so an option change in a
   model crate never rebuilds the plan. Its `construction` module holds the
   build context, the wiring helpers and the registry of constructors by plan
   model kind. A plan depends on the device interface and the EXR II
   resources, not on the image interface.
4. Model crates, one per subsystem and about 4,000 lines or fewer, for
   example `fujimod-emulator-exr2-i2c`, `-exr2-display`, `-exr2-gpu`,
   `-parts-lens`. A model crate depends on the interface, its family's plan
   and, only to share behavior, on another model crate. Each family model
   crate's `construct::register(&mut Constructors)` adds the constructors of
   its models; a shared part is wired by the family crate that attaches it
   (the EXR II serial crate wires the lens unit, for example).
5. Board crates: validation, wiring, resources and DMA consolidation.
   `fujimod-emulator-preparation` sits with them: it builds a run's declared
   inputs (NAND media from persistent inputs and settings layouts, cards and
   card files, and through the image part's installed preparation its
   images, statistics and sensors) into the plan's resources, so a settings
   edit rebuilds neither the storage interface nor the emulator. They
   construct nodes through the constructor registry and depend on the interface
   and plan crates only.
6. `fujimod-emulator`: execution and scheduling. It depends on the CPU and
   device interface crates only. `fujimod-emulator-session` sits above it: a
   session holds a board with its EXR II resources, inputs, media, history and
   checkpoints, and reaches devices through capability traits and image inputs
   through `ImageResources`, never through concrete model or image types.
   `fujimod-emulator-boot` sits above both: it prepares runs from the reference
   catalog and run configurations, assembles the CPU graph and the X70 plan,
   and opens sessions.
7. Binding libraries (the Python binding crates, the JavaScript bindings)
   over the emulator and the interface. The Python bindings are one crate per
   area, each depending only on what it binds: `fujimod-python-base` (the
   errors, values, discovery and call snapshots, the XP4 backend hook the
   emulator bindings share, and the board session hook the remote bindings
   borrow a Python board's session through), `-catalog` (the reference catalog and corpus),
   `-service` (App80 service definitions, registered in the catalog module),
   `-usb` (USB sessions, tracing, workflows and firmware files), `-app80` (App80
   mailboxes and service commands, registered in the USB module), `-usb-base`
   (the USB exceptions and error conversion, and the session hooks through
   which the App80 and remote bindings lease or run operations on a USB
   session without depending on the USB bindings), `-recording`, `-remote` and
   `-emulator` (boards, run configurations, input assets and settings
   headers). Binding functions that call one family's model code live in that
   family's binding crate (`fujimod-python-graphics` for the graphics data
   path, EXR II GPU and scanout, `-xp4` for XP4 sessions, `-host-image` for
   host image algorithms), which sits with the final crates and registers its
   functions on the module the final crate builds.
8. Final crates of a few lines each: the Python module (`_native`), the CLI
   and worker binaries, and the JavaScript module. Each links everything,
   registers constructors, board builders and family bindings, then starts.
   `fujimod_emulator_models::register()` registers every model crate's
   constructors, so final crates make one call for them.

With this graph, a model edit rebuilds the model crate, the models
registration crate and the final crates. An interface edit rebuilds
everything, so the interface holds declarations and small shared handles, not
behavior that changes often.

## Rules

- Below the final layer, only model crates depend on model crates.
- Emulation speed does not rely on LTO. Small functions called across crates
  on hot paths (bus access, `WordMap`, `Cx`/`Host`, interrupt lines, handle
  accessors) are `#[inline]` or generic. Every step compares host
  instructions retired for the X70 boot and the stock button scenario before
  and after; an increase is fixed before the step lands.
- Tests stay with the code they test. Tests that need models from several
  crates live in the board crate, or in a test crate above the models. Test
  support shared by several model crates goes in the interface's test host or,
  when it installs process-wide state such as a global allocator, in a
  test-only crate (`fujimod-emulator-exr2-isp-testing`).
- Every crate depends on `fujimod-workspace-hack` (`cargo hakari manage-deps`).
- No re-exports, aliases or shims are left for old paths; callers change in the
  same step.
- `crates/crate-graph` checks these layers in the workspace tests: every crate
  has a layer in its `layers.json`, only model and final crates depend on model
  crates, a model crate has at most 4,000 lines outside its tests, the
  interface implements no device, and a library sets `test = false` exactly
  when it has no unit tests, so `cargo test --workspace` links no empty test
  harness and skips no test. The tests also reject exception entries that have become unnecessary.
- An interface edit rebuilds every crate above it, about 100 units: rebuilding
  all workspace tests then takes 18 to 20 seconds on a 10-core machine. A model
  edit rebuilds 6 or 7 crates (about 7 seconds), and either edit republishes
  the Python extension in 2 to 7 seconds. Merging crates to shorten the
  interface case would slow these, so the interface keeps only what several
  models share.

## Capabilities

The interface's `capability` module declares what sessions do with devices:
`AnalogInputs`, `SerialStatus`, `TouchPanel`, `HdmiOutput`, `UsbPort`,
`NandStore`, `CardSlot` and `ScanoutSource`. `Device` has a default accessor
pair per capability (`card_slot()`, `card_slot_mut()`, ...) returning `None`;
a model that offers the capability returns itself. The board's
`inspect_capability`, `edit_capability` and `capability_input` find a node's
capability, and `device_save` reads any device's diagnostic state. Sessions use capabilities. Tests and final crates can use
`inspect_device::<T>`. `FrameSource` configures the clocked frame source's period and
statistics cadence (`StatisticsCadence`, beside it in `capability`). A session
reads RAF input through the sensor decoders the constructor registry holds.

## Board code outside the emulator crate

- XP4 boards live in `fujimod-emulator-xp4-board`, and their Python bindings
  in `fujimod-python-xp4`; the emulator bindings reach an XP4 session through
  `Xp4Backend` in `fujimod-python-base`, whose factory the `_native` module
  registers.
- XP5 boot lives in `fujimod-emulator-xp5-board`: `boot::open` returns the
  engine session with the `session::Inputs` that drive its keys and GPIO
  pins, so the engine session holds no XP5 state.
- These two board crates sit above the emulator, since they open sessions on
  it. Their device assembly still names models. The XP5 resources hold model
  types (mailbox pins and channel, flash storage, display configuration and
  its pixel order) and some kinds are assembled in groups (imaging, general
  DMA, clock banks); the XP4 session drives its ADC, GPIO and USB models by
  type. Each needs those handles in the interface, registered group
  assemblers and capabilities before its assembly can move to a registry.
- X70 boot policy (`boot/x70.rs`) stays only if it names plan and interface
  types alone; otherwise it moves to the EXR II board crate.
- The GIC is a model in `fujimod-emulator-ip-arm` that the A-profile runner
  reaches through `gic::InterruptController` in the interface; board builders
  construct it. The processor parts the runners drive directly live beside
  them: the generic timer and Cortex-A53 implementation registers in
  `board::aprofile`, the ARMv7-M NVIC in `architecture::mprofile`. The
  emulator depends on no model crate.

## Recorded rebuild costs

Wall seconds after one edit: the release Python extension
(`scripts/python_extension.py`), and the edited crate's unit tests
(`cargo test -p` with `--no-run`). "Before step 2" was measured on a loaded
machine. "Before steps 6 and 8" precedes the binding split of step 6 and the
image split of step 8: the catalog and image rows were measured in the same
checkout as the next column, at load average 5–11, and the other rows
repeat the measurements before them (load average 4–8). "Before step 9"
precedes the catalog split, when every catalog row was one crate edit.
"Before step 12" repeats the "now" column of step 11, measured at load average
4.7–5.7, and "Before step 13" the "now" column of step 12, measured at load
average 3.1–5.4, "Before step 14" the "now" column of step 13, measured
at load average 5.0–5.7, and "Before step 16" the "now" column of step 14,
measured at load average 3.5–4.6. The "now" columns were measured after
step 16 at load average 4.1–4.9, the lowest available, two edits per row; a
catalog row edits the file named, otherwise the crate's `lib.rs`. Other
builds ran throughout, so a row varies by up to 1 s between measurements;
four unit-test rows that caught a load spike repeat the run before, at load
average 4.9–8.0.

After step 17, the four requested release-extension rows were each measured
with two edits using `touch <file> && cargo build --release --locked
--manifest-path bindings/python/module/Cargo.toml --lib --timings`. The load
figures below are the one-minute load average immediately before each build;
times are the two samples in seconds. The catalog and plan source boundaries
were not changed in step 17.

| Edit                                                    | Before step 17 (s; load) | After step 17 (s; load) |
| ------------------------------------------------------- | ------------------------ | ----------------------- |
| USB core (`crates/usb/src/lib.rs`)                      | 3.16, 2.97; 3.37, 3.26   | 2.03, 2.06; 2.89, 3.06  |
| Catalog controls (`crates/catalog-controls/src/lib.rs`) | 3.12, 2.85; 3.26, 3.24   | 3.44, 2.92; 2.75, 3.49  |
| Catalog identity (`crates/catalog-identity/src/lib.rs`) | 3.16, 3.16; 3.24, 4.26   | 3.15, 3.16; 3.49, 4.09  |
| EXR II plan (`crates/emulator-exr2-plan/src/lib.rs`)    | 2.83, 2.66; 4.08, 4.08   | 2.82, 2.82; 3.92, 3.92  |

| Edit                               | Extension before step 2 | Before steps 6 and 8 | Before step 9 | Before step 12 | Before step 13 | Before step 14 | Before step 16 | Extension now | Unit tests now | Target       |
| ---------------------------------- | ----------------------- | -------------------- | ------------- | -------------- | -------------- | -------------- | -------------- | ------------- | -------------- | ------------ |
| EXR II I2C controller              | 23–26                   | 1.4                  | 1.4           | 1.0–1.1        | 1.0            | 0.9–1.0        | 1.0–1.1        | 1.0–1.1       | 0.9            | 2–3; under 1 |
| EXR II ISP image input             | 15–19                   | 1.6                  | 1.4           | 1.0–1.3        | 0.9–1.0        | 0.9–1.0        | 1.0–1.1        | 1.1           | 1.1            | 2–3; under 1 |
| Lens part                          | 23–26                   | 2.0                  | 1.8           | 1.4–1.6        | 1.4            | 1.3–1.5        | 1.7–1.8        | 1.4–1.7       | 0.9            | 2–3; under 1 |
| XP4 I/O                            |                         | 2.0–2.1              | 1.6           | 1.3–1.4        | 1.3            | 1.2–1.3        | 1.2–1.4        | 1.3–1.5       | 0.9            | 2–3; under 1 |
| XP5 I/O                            |                         | not linked           | not linked    | not linked     | not linked     | not linked     | not linked     | not linked    | 0.8            | under 1      |
| Arm interrupt controller           |                         | 3.3–3.5              | 1.5           | 1.2            | 1.1–1.2        | 1.1            | 1.2–1.4        | 1.2–1.4       | 0.8            | 2–3; under 1 |
| Image formation                    |                         | 6.5–7.8              | 2.3–4.6       | 1.5–1.7        | 1.5            | 1.4–1.5        | 1.5–1.6        | 1.5–1.6       | 0.8            | 2–3; under 1 |
| Image processing                   |                         | 6.5–7.8              | 2.1–2.2       | 1.4            | 1.3            | 1.2–1.3        | 1.3–1.4        | 1.3           | 0.8            | 2–3; under 1 |
| Image interface                    | 23–26                   | 6.5–7.8              | 4.7–5.2       | 3.4–3.9        | 3.2–3.7        | 3.1–3.5        | 3.2–3.7        | 2.0–2.3       | 1.0            | 2–3          |
| EXR II plan                        |                         | 12.7–17              | 6.0–7.7       | 2.4–2.5        | 2.2–2.3        | 2.2–2.3        | 2.5            | 2.5–2.7       | 2.8            | 0.9          | 2–3 |
| Boot assembly                      |                         |                      |               | 1.3            | 1.3            | 1.2            | 1.3–1.4        | 1.2–1.3       | 1.5            | 2–3          |
| Run input preparation              |                         |                      |               | 1.9–2.4        | 1.4–1.7        | 1.4–1.5        | 1.5–2.0        | 1.4–1.6       | 0.8            | 2–3          |
| Emulator sessions                  |                         |                      |               |                |                | 1.7–1.9        | 1.8–2.2        | 1.8–1.9       | 1.0            | 2–3          |
| EXR II image part                  |                         |                      |               |                |                |                |                | 1.7–1.9       | 1.2            | 2–3          |
| USB core (`fujimod-usb`)           |                         |                      |               |                | 3.4–5.5        | 3.2–3.3        | 2.8–2.9        | 2.8–2.9       | 2.0–2.1        | 1.1          | 2–3 |
| Run configuration (`lib.rs`)       |                         |                      | 8.1–9.6       | 1.7–1.8        | 1.7            | 1.7            | 1.8            | 1.6–1.8       | 1.0            | 2–3          |
| Run configuration resolution       |                         |                      |               |                |                | 1.4            | 1.4–1.5        | 1.4           | 0.7            | 2–3          |
| Run inputs (`options.rs`)          |                         |                      | 8.1–9.6       | 2.8–3.2        | 2.5–2.9        | 2.1–2.2        | 2.2–2.3        | 2.1–2.3       | 1.0            | 2–3          |
| Reference catalog (`reference.rs`) |                         | 9.7–10.6             | 8.1–9.6       | 3.5–4.4        | 3.2–3.3        | 2.5–2.8        | 2.7–2.9        | 3.0–4.1       | 1.9            | 2–3          |
| Hardware profiles (`profiles.rs`)  |                         |                      | 8.1–9.6       | 3.2            | 3.1–3.2        | 2.5            | 2.6–2.7        | 2.5–2.8       | 1.5            | 2–3          |
| Catalog identity (was in content)  |                         |                      | 8.1–9.6       | 4.5–5.6        | 3.9–5.0        | 3.3–3.5        | 3.1–3.4        | 3.1–3.4       | 3.1–3.2        | 0.6          | 2–3 |
| Catalog assets (was in content)    |                         |                      | 8.1–9.6       | 4.5–5.6        | 1.4            | 1.4            | 1.5            | 1.5–1.8       | 0.7            | 2–3          |
| Catalog camera (was in service)    |                         |                      | 8.1–9.6       | 3.5–3.8        | 3.0            | 3.0            | 2.7–3.2        | 1.6–1.8       | 0.7            | 2–3          |
| Catalog firmware identity          |                         |                      |               |                |                |                |                | 3.2–3.4       | 0.6            | 2–3          |
| Catalog service                    |                         |                      | 8.1–9.6       | 3.5–3.8        | 2.5–2.6        | 2.5            | 2.6–2.7        | 2.6–2.8       | 0.7            | 2–3          |
| Catalog construction               |                         |                      | 8.1–9.6       | 3.9–4.2        | 3.3–3.4        | 2.8–3.0        | 2.9            | 2.8–2.9       | 0.7            | 2–3          |
| Catalog controls (`lib.rs`)        |                         |                      | 8.1–9.6       | 3.7            | 3.6            | 2.8            | 2.9            | 2.9           | 2.9–3.4        | 0.9          | 2–3 |
| Catalog remote                     |                         |                      | 8.1–9.6       | 3.3–3.4        | 3.3            | 2.6            | 2.7–2.9        | 2.6–2.7       | 0.7            | 2–3          |
| Catalog settings                   |                         |                      | 8.1–9.6       | 3.2–3.3        | 3.2–3.3        | 2.6            | 2.7            | 2.6           | 0.7            | 2–3          |
| Catalog bulk                       |                         |                      | 8.1–9.6       | 3.3–3.5        | 3.3–3.4        | 3.1            | 2.7            | 2.5–2.6       | 0.6            | 2–3          |

An EXR II model edit recompiles the model crate (0.2–0.3 s),
`fujimod-emulator-models` (0.1 s) and the extension module (0.5 s since step
10, of which the link is 0.4 s; 0.8–1.0 s before, when cargo also stripped the
extension). Before the registry it also recompiled the board crate (0.4–0.5 s;
2.1–2.3 s in all for the I2C controller, 2.6 s for the lens part). A lens part
edit also recompiles the EXR II serial, audio and boot serial crates, which
depend on it. The extension links no XP5 model. An Arm interrupt controller
edit recompiles the XP4 board and its Python bindings with the extension
module; before the GIC trait it also recompiled the emulator and all Python
bindings.

Before step 8 an image formation or processing edit was an image layer edit:
it rebuilt the plan, the emulator, every EXR II model and `fujimod-python`.
It now recompiles the edited crate (0.2–0.3 s; 1.4 s for the first formation
edit), the ISP, codec and sensor models that use it, the host image bindings
and the module. An image interface edit still rebuilds the plan (0.9 s), the
emulator (2.0–2.1 s), the EXR II models in parallel and the emulator bindings
(0.7 s); a plan edit adds the emulator (1.4 s now) and the emulator and remote
bindings.

Before step 9 a catalog edit rebuilt the 20.8K-line catalog (2.6–3.5 s), then
`fujimod-usb` (1.0–1.3 s), `fujimod-python-usb` (2.5–3.2 s) and the remote
bindings on its critical path, beside the plan, every EXR II model and the
emulator. After step 10 a run configuration edit rebuilds the configuration
crate (0.5–0.6 s), the boot crate (0.7–0.9 s), the boot and catalog bindings
(0.1 s and 0.3–0.4 s) and the module (0.5 s). A run input edit adds the
run-inputs crate (0.8 s) before the configuration crate. A reference catalog
or hardware profile edit adds `fujimod-catalog` instead, and a document crate
edit adds that crate (0.1–0.3 s) before it; the remote bindings build beside
the configuration and boot crates. Since step 12 an asset edit rebuilds only
the boot crate, the emulator bindings and the CLI worker beside the module; a
construction edit rebuilds the run inputs, the reference catalog, the image
codecs and the ISP output, not the plan or the other EXR II models; and a
service definition edit rebuilds the App80 crate (0.2 s), the service and
App80 bindings (0.2 s and 1.5–1.8 s) and the module only. A camera definition
edit adds the workflows and the USB bindings (0.7 s) beside the App80
bindings. A
plan edit rebuilds the EXR II models, the boot crate and the bindings that
name the plan, but since step 11 not the emulator or the remote crates. Since
step 13 an image interface edit rebuilds the EXR II resources, the session
crate (0.4 s), the plan, the EXR II models and the boot crate, but not the
emulator, and a reference catalog or hardware profile edit rebuilds the
catalog (1.1 s), the resolution crate (0.1 s), the boot crate (0.7–0.8 s),
the catalog bindings and, since step 14, the module straight after the boot
crate. Since step 14 a USB core edit reaches the App80 bindings through the
App80 crate and `fujimod-python-usb-base`, beside the USB bindings, and a
bulk edit reaches the USB bindings (0.6 s) but not the App80 bindings.

Since step 15 an image interface edit rebuilds 20 crates (6.4–7.5 s of
compilation): the image part, the models that name image types, the EXR II
board, the models registration crate, the host image, graphics and XP4
bindings and the module, but not the resources, the plan, the session,
preparation, the boot crate or the remote and emulator bindings. Since step
16 a camera definition edit rebuilds the workflows and the USB bindings
before the module, not App80.

The rows still above 3 s:

- Reference catalog, at 3.0 s for its second edit: the reference catalog
  (1.2 s), resolution, the boot crate (0.7 s) and the module, one after
  another. Its first edit (4.1 s) ran during a load spike that slowed every
  crate by about a third.
- Catalog identity: identity, controls, remote facts, the reference
  catalog (1.2–1.3 s), resolution, the boot crate (0.8 s) and the module,
  one after another.
- Catalog firmware identity: the service definitions, App80 and the App80
  bindings (1.6–2.1 s), whose generated service values rebuild with App80.
  Firmware identities and identifiers are rarely edited.
