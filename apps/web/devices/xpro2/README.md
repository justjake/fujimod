# X-Pro2 emulator preview

The local X-Pro2 5.11 profile uses the shared FujiMod web worker, RGB scene
input and camera panel. The panel lists the physical controls from the X-Pro2
catalog. Controls without a matching runtime input are disabled. The stock
preview has working selector directions, MENU/OK and DISP/BACK.

## Run locally

Install the web dependencies and build the JavaScript SDK using the repository
toolchain. Fetch the scene assets through Git LFS. Supply these local inputs:

- The official X-Pro2 5.11 update (`FWUP0008.DAT`).
- A stock XPP session graph with a top-level `graph` property, an RGB
  scene input and its physical contact catalog. The graph must identify
  `xpro2-511` and the stock DAT digest from the firmware versions catalog.
- A compatible XPP graph bundle containing `camera.mjs`, `camera.wasm` and
  `build.json` with `loader_sha256` and `wasm_sha256`. Build the bundle from
  an XPP engine that implements the graph's devices. The current upstream
  EXR II graph constructor is a separate implementation.

From `apps/web`, stage the profile and start Vite:

```sh
node scripts/stage-xpro2-runtime.ts /path/to/runtime /path/to/graph.json /path/to/bundle
FUJIMOD_RUNTIME=/path/to/runtime \
FUJIMOD_DAT=/path/to/FWUP0008.DAT \
FUJIMOD_LOCAL_FIRMWARES='{"xpro2-511":"/path/to/FWUP0008.DAT"}' \
pnpm exec vp dev --host 127.0.0.1
```

Open `/?scenario=camera-rec&firmware=xpro2-511` and confirm the language and
date screens with MENU/OK. Live view displays the shared RGB scene. The
staging command preserves existing catalog entries in the runtime directory.
An optional fourth argument selects a different base catalog.

The graph, runtime bundle and proprietary firmware are supplied by the
operator. This branch carries the web integration and staging tool.
