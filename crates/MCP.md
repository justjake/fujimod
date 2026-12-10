# FujiMod MCP server

The server keeps emulated cameras open between calls. Usage and the tool list
are in [mcp/README.md](mcp/README.md).

## Crates

- `fujimod-mcp` selects modules and serves the hub over stdio. The executable
  registers the camera module.
- `fujimod-mcp-core` owns `Module`, the `Routed` adapter for rmcp tool
  routers, and `Hub`. The hub requires tool names to start with the module
  name and an underscore, rejects duplicates, and dispatches calls by tool name.
- `fujimod-mcp-camera` owns the named camera table. Each camera has its own
  OS thread and handles calls in order. Ordinarily it waits between calls.
  While a window opened by `camera_show` is attached, it runs live between calls.

## Camera module

`camera_open` takes an optional `name` and the shared
[camera description](emulator-camera/README.md#the-camera-description).
`fujimod-camera` handles the stock, SD card and autostart presets and the
boot cache. See [Opening a camera](CAMERAS.md) for inputs and storage.

Presses and turns use `fujimod-remote`, which waits for input readiness and
confirms key scanner edges. `fujimod-catalog-wiring` resolves the physical
controls and `fujimod-emulator-controls` connects the session's panel and
input confirmation. The camera thread tries to connect the controls at open
and retries when needed after the firmware has loaded its configuration.

`camera_profile_collect` stores a block profile and returns its identifier
with a ranked summary. `camera_profile_show` summarizes a collected profile,
and `camera_profile_diff` compares two collections. Use the exact execution
policy when comparing runs from the same checkpoint.

### Checkpoint files

`camera_checkpoint` keeps a point in the current camera and can also write
a portable snapshot. `camera_restore` restores a named point or imports a
file into the open camera. When `camera_open` receives `camera.snapshot`,
it uses the snapshot's CPU backend and execution policy, opens an unbooted
session from the camera description, then restores the snapshot. The open
needs matching inputs, including the firmware update and boot ROM.

Measured on X70 1.10 with the release `fujimod-emulator` CLI, on a 4-core
cloud machine with Mesa's software Vulkan driver:

- A stock boot to REC (`x70-110-rec`) ran 52 million guest instructions in
  4.2 s of wall time and wrote a 108 MB snapshot.
- A fresh process restored it in 1.4 s at the same instruction count, with a
  byte-identical screen. Through the Python binding, building the unexecuted
  board took 0.65 s and the restore 0.6 s.
- The restored camera accepted a MENU/OK press through `fujimod.remote`
  `Camera.from_board` and redrew the screen.
- A snapshot taken with SD card files attached restored into a board built
  with the same SD card files and continued running.

## Recorded X70 check

An MCP client drove every
implemented tool against X70 1.10:

- A stock camera opened to REC in about 2.6 s of wall time; restoring a
  named checkpoint took 0.3 s, and opening a second camera from its
  checkpoint file 1.2 s.
- `menu_ok_button` opened the shooting menu, confirmed by the firmware's
  key scanner; the control ring turned and pad directions pressed.
- Profiles of the same guest time from one checkpoint, idle and with the
  MENU/OK press, differed by about 15 million instructions and 9,723
  blocks that only ran with the press.
- A camera opened from a checkpoint file adopted the saved camera's
  control wiring and accepted presses.
