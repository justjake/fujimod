# fujimod-emulator-imaging

The image layer: scene frames, optics, exposure, radiometry, analysis, film and
the EXR II ISP interface.

## Host scene: the camera's picture

The XP5 board does not model the sensor readout or the develop blocks. A host
picture goes into the live-view output (MOVDC) and into every JPEG encode, so
live view and still captures show it; the XP4 still read-out and the sensor
statistics see it too. Each board has its own picture (`frame::HostScene`):

- **At creation:** the camera description's `picture` field names it, in the
  forms below (`none` for the flat stand-in), like the description's other
  options. Every front door that opens a camera from a description takes it:
  `fujimod-emulator boot` and `open` (`--camera`), the MCP server and Python's
  `Board.open_camera`.
- **While the camera runs:** `Session::set_scene_picture` changes it from the
  next frame, statistics sample or encode on. Every front end exposes it:
  Python `Board.set_scene_picture(picture)` or `Board.set_scene_picture(bmp=bytes)`,
  the MCP tool `camera_set_picture`, the `picture` action of an action list,
  the remote client's `set_scene_picture`, and the JavaScript `setScenePicture`.
- **Default:** a camera whose description names no picture shows the flat
  stand-in. No environment variable supplies a picture.

Two more scene options go with the picture, set and changed the same ways:

- **Brightness** (`picture_ev`, stops relative to the sensor model's
  reference, within ±30; default 0): a picture holds relative levels only, so
  a scene meant to be as bright or as dim as a real one (a RAF's own scene, at
  the brightness the camera metered) declares it here. The sensor read-out and
  the metering statistics see the picture's linear levels times `2^ev`.
- **Focus** (`picture_focus`, `N` lens units or `N%` of the lens travel;
  default in focus everywhere): the lens position at which the picture is
  sharp. Live view and the focus statistics blur it and split its
  phase-detect views in proportion to the defocus (`focus` module).

At creation they are the description's `picture_ev` and `picture_focus`, or
`fujimod-emulator --picture-ev` and `--picture-focus`. While the camera runs:
`Session::set_scene_stops` and `Session::set_scene_focus` (or
`Session::change_scene`), Python `Board.set_scene_ev` and
`Board.set_scene_focus`, the MCP tool `camera_set_picture`'s `ev` and `focus`,
the `picture_ev` and `picture_focus` actions, the remote client's
`change_scene`, and the JavaScript `setSceneEv` and `setSceneFocus`.
`XT5_FOCUS_BLUR` and `XT5_FOCUS_PHASE`, the lens model's blur and phase
constants, stay host settings.

An unreadable BMP refuses the open, or refuses the change and keeps the picture
shown. The picture is a host input: it is not part of checkpoints or the wiring
hash, and a snapshot loads into a camera showing any picture. A picture the
description names is part of the boot cache's key.

| Value                           | Scene                                                                                                      |
| ------------------------------- | ---------------------------------------------------------------------------------------------------------- |
| `bars`                          | Colour bars with a moving marker                                                                           |
| `PATH.bmp`                      | An uncompressed 24- or 32-bit BMP                                                                          |
| `video:avf:N[@WxH[@FPS]]`       | AVFoundation video device `N`: webcam, OBS Virtual Camera, iPhone Continuity Camera, or `Capture screen N` |
| `video:PATH_OR_URL[@WxH[@FPS]]` | A video file (looped, paced in real time) or a stream URL                                                  |
| `video:lavfi:GRAPH[@WxH[@FPS]]` | An ffmpeg lavfi source, for example `testsrc2=size=640x480:rate=30`                                        |
| `fifo:PATH@WxH`                 | Raw `rgb24` frames (`W*H*3` bytes each, top row first) from any producer                                   |

List the AVFoundation devices with:

```sh
ffmpeg -f avfoundation -list_devices true -i ""
```

`video:` runs `ffmpeg` as a child process (`XT5_FFMPEG` if set, otherwise
`ffmpeg` on `PATH`, then `/opt/homebrew/bin/ffmpeg` and
`/usr/local/bin/ffmpeg`). ffmpeg scales the input to cover `W x H` keeping its
aspect ratio, crops the centre, and writes raw RGB frames into a pipe. The
default is `1080x720` (3:2, like the X-T5 sensor) at 30 fps. Devices open
with `-framerate FPS -pixel_format nv12`; pick an `@FPS` the device offers.
The terminal that starts the emulator needs macOS camera (or screen
recording) permission.

A background thread keeps only the newest complete frame; the emulator never
waits for it. Each live-view frame and each JPEG encode takes the newest frame
at that moment and scales it bilinearly to the programmed size, so a still is
a snapshot of the feed (the main image and its thumbnails are separate encodes
and can come from adjacent frames). Until the first frame arrives, or when
ffmpeg fails before one, the scene shows colour bars and the reason is logged
once. ffmpeg messages appear on standard error prefixed with
`scene picture ffmpeg:`.

Examples, with `fe` the X-T5 launcher
(`fujimod-emulator boot --camera '{"body": "xt5", "firmware": "4.31"}'`, the firmware from the
library):

```sh
fe() { fujimod-emulator boot --camera "{\"body\": \"xt5\", \"firmware\": \"4.31\", \"picture\": \"$1\"}" "${@:2}"; }
# MacBook camera (device 1)
fe video:avf:1@1080x720@30 --output run-cam --seconds 30
# A video file, looped
fe "video:$HOME/clips/street.mp4@1080x720" --output run-clip --seconds 30
# Any producer through a FIFO
mkfifo /tmp/xt5.rgb
ffmpeg -re -f lavfi -i testsrc2=size=640x480:rate=30 -vf scale=1080:720 \
  -pix_fmt rgb24 -f rawvideo - > /tmp/xt5.rgb &
fe fifo:/tmp/xt5.rgb@1080x720 --output run-fifo --seconds 30
```

Check a source without the emulator (prints the frame count and writes the
still the JPEG shortcut would encode as a PPM):

```sh
cargo run -p fujimod-emulator-imaging --example scene_probe -- \
  'video:lavfi:testsrc2=size=640x480:rate=30@320x240' 3 /tmp/scene.ppm
```

The ffmpeg path test runs with
`cargo test -p fujimod-emulator-imaging -- --ignored ffmpeg_lavfi`.
