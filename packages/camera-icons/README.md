# Camera icons

The SVGs in `svg/` are the menu artwork. They use a 45×30 LCD grid and a
40×30 overlay cell. The rounded plate covers 44×30 LCD pixels. Motifs are
knocked out of the plate with even-odd fill, so both selected and unselected
menus can use a single palette color.

Use recognizable photographic shapes, broad silhouettes, and cutouts about
two pixels wide. Keep lettering for established camera abbreviations. Check
finished art at 1× in both menu palettes.

- The film canister means **film simulation**. Use it by itself for Film
  Simulation, or pair it with the pencil for Film Editor.
- The closed eye means **hidden**. Keep the noun on the left and place the
  eye on the right. Hide Films and Hide Features share that exact eye.
- The camera is the subject for camera features. The wrench denotes tools.

Reusable motifs live in `motifs/`. For compositions, author one even-odd
path per motif using the absolute SVG commands M, L, H, V, Q, C and Z.
The generator places the same contours into each plate. Draw standalone
plates as a single even-odd path in `svg/`.

Run `node packages/camera-icons/generate.ts` after changing a motif or
placement. Use `--check` to compare the SVGs with a fresh generation.
