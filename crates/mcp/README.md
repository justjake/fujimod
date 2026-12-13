# fujimod-mcp

An MCP server for experimenting on emulated cameras. Cameras stay running
between tool calls, so an agent boots once, checkpoints, and runs many
experiments from that point. Server structure: [../MCP.md](../MCP.md).

```sh
cargo build --release -p fujimod-mcp
target/release/fujimod-mcp [--modules camera] [--output DIR]
```

The server speaks MCP over standard input and output. `--output` receives
large results such as profiles; it defaults to a directory under the
system temporary directory. Register it with an MCP client as a stdio
server, for example in a project `.mcp.json`:

```json
{
  "mcpServers": {
    "fujimod": { "command": "target/release/fujimod-mcp" }
  }
}
```

The UI paint uses a host GPU through wgpu. On a machine without one,
install a software Vulkan driver (Mesa's lavapipe).

## Camera module

`camera_open` takes an optional `name` and `camera`, the shared camera
description: a catalog `body`, optionally its `firmware`, and a boot. The
firmware update, boot ROM and reference camera sections come from its source
record under
`FUJIMOD_FIRMWARE_LIBRARY`, or the current directory when it is unset. Check `opened.stage` and
`opened.rec_unobserved` in the reply. A camera without REC observations
may start before its first instruction. A matching boot cache or an explicit
checkpoint file can restore a previously running session. `boot_cache: false` boots
from scratch and saves nothing. On ARM64 and x86-64 macOS and Linux, exact
EXR II, XP4, and X-Processor Pro boots use Dynarmic by default. The open report
includes the selected CPU backend. Named checkpoints reopen with their saved
backend.

To SD boot an X70 1.10 from its current release card:

```json
{
  "camera": {
    "body": "x70",
    "firmware": "1.10",
    "boot": "sd-card",
    "execution_policy": "interactive"
  }
}
```

Give `sd_card` to boot a FujiMod tree from a directory instead:

```json
{
  "camera": {
    "body": "x70",
    "boot": "sd-card",
    "sd_card": { "directory": "path/to/sd-card" },
    "execution_policy": "interactive"
  }
}
```

For autostart, let the card's installer write internal flash once:

```json
{
  "camera": { "body": "x70", "boot": "autostart", "execution_policy": "interactive" }
}
```

The builder holds the body's SD boot controls from power-on and releases
them at REC; an autostart holds nothing and starts from the kept flash.
The first autostart open boots the card, chooses AUTOMATIC on its FUJIMOD
SET-UP BOOT SETUP page, and keeps the stage-1 blocks the card's installer
wrote.
It downloads a release card once into the state directory and checks every
file's SHA-256 before booting. A `stock` boot takes no `sd_card`, or uses
its files as extra files on the otherwise empty card. `execution_policy`
defaults to `exact`.

| Tool                                                                                           | Does                                                                                                                                                       |
| ---------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `camera_open`, `camera_list`, `camera_close`                                                   | Open, list and close cameras                                                                                                                               |
| `camera_checkpoint`, `camera_restore`                                                          | Save and return to named checkpoints, optionally files                                                                                                     |
| `camera_run`                                                                                   | Advance guest seconds, or until REC                                                                                                                        |
| `camera_controls`                                                                              | List ids, stages, positions, turn_control ids and unavailable controls                                                                                     |
| `camera_press`                                                                                 | Press and release, hold a button or shutter stage, or release a held control                                                                               |
| `camera_turn`                                                                                  | Turn by signed detents using turn_control                                                                                                                  |
| `camera_touch`                                                                                 | Press, drag or release at logical screen coordinates                                                                                                       |
| `camera_set`                                                                                   | Move a dial, switch, ring or lever to a named position                                                                                                     |
| `camera_set_picture`                                                                           | Change the picture, its brightness (`ev`) or its focus from the next frame on (the camera description's `picture` forms), then settle                      |
| `camera_screen`, `camera_state`                                                                | Screen and state without advancing time                                                                                                                    |
| `camera_read_memory`                                                                           | Physical memory as a hex dump or file                                                                                                                      |
| `camera_profile_start`, `camera_profile_collect`, `camera_profile_show`, `camera_profile_diff` | Instructions executed per basic block, and what changed between two runs                                                                                   |

`camera_show` opens a desktop window and runs that camera live between calls.
Otherwise the camera waits for the next call.

Every camera runs on its own thread; calls to different cameras proceed in
parallel. Open cameras with `execution_policy` `exact` when their runs will
be compared, so a restored checkpoint replays the same way.

Use `camera_controls` to find the exact control ids for the open session.
For a shutter with a `half` stage, call `camera_press` with
`{"camera":"camera-1","control":"shutter_button","action":"hold","stage":"half"}`.
Read `camera_state` or advance guest time with `camera_run`. To let go, call
`camera_press` with
`{"camera":"camera-1","control":"shutter_button","action":"release"}`.
A default `press` includes release. Holds, releases and touch phases default
to zero extra settling time. Presses, turns and positions default to 500 ms, except
for switching off, which allows 2500 ms for firmware shutdown.

On a camera with a supply switch, use `camera_set` with
`{"camera":"camera-1","control":"power_switch","position":"OFF"}`.
The switch position changes immediately. Check `powered_off` for actual
supply loss. Use `settle_ms: 0` to observe shutdown with `camera_run`.
While off, CPU counts stay fixed and there is no screen. Set the switch to
`ON` and use `camera_run` with `until_rec: true` on cameras that report REC.
A named checkpoint taken before shutdown can still be restored after wake.

The [input contract](../emulator-session/INPUTS.md) distinguishes delivery
from the camera's response. Read `input.confirmation` (or `set.confirmation`)
for `scanner`, `timed`, `device` or null for an unchanged pose. A pulse
also reports its release evidence. Check `positions` and `input_queue` for
the current state, including after a checkpoint restore. Use a separate
observation for a menu change, focus result or capture.

To find the code that handles a key: checkpoint, profile an idle run of the
same length as the press, restore, profile the press, and diff the two.
