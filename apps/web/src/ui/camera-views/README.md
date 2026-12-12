# Camera illustrations

Each row in `front.ts` defines one body. Its width, height, depth and lens axis are in millimeters. Widths and heights follow Fujifilm specifications. Positions, dial engravings and profiles are illustrations estimated from reference views. Use these for identification, not mechanical measurements.

The origin is the upper left of each elevation. For the top and rear, the lens center is measured from the opposite end of the body. Left and right follow the photographer's perspective. Side outlines use the same plate setbacks as the top. Use the same SVG span for all drawings in a comparison to keep the scale constant.

Wrap each physical control in `part(id, artwork, optionalOutline)`. Use the body's `controls.json` IDs and target an individual action where its position matters, such as `command_control.press` or `selector.up`. Reuse connector IDs such as `hdmi` and `usb`. A part can appear in several views. A grouped parent ID selects all its actions. Keep SVG markup confined to these drawing functions. Labels and other external text belong in the UI.

`drawings('X70')` returns the available views. `CameraIllustration` renders a drawing with a list of highlighted IDs. `CameraBootChord` reads the same physical control record as the installer. `chordViews` rejects partial matches so an incomplete diagram cannot contradict the printed instructions.

From `apps/web`, run these commands after changing the art.

```sh
node scripts/camera-illustrations/generate.ts
pnpm exec vp test run tests/camera-illustrations.test.ts tests/camera-views.test.ts
```

Run `node scripts/camera-illustrations/export.ts` to export the drawings and available boot combinations to `build/camera-illustrations/`. Only the generated homepage thumbnails belong in Git.
