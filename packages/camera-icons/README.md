# Camera icons

The [SDK gallery](https://fujimod.com/docs/sdk/icons/) shows each finished
SVG at camera size and enlarged, in both menu palettes.

## Menu plates

Draw in LCD pixels. A 40 × 30 overlay cell occupies a 45 × 30 grid. The
rounded plate fills 44 × 30 pixels, with one pixel of spacing on the right.
Cut the subject out of the plate with an even-odd fill. Keep strokes and
gaps about two pixels wide. Use lettering only for familiar abbreviations.

Use a 3 px corner on the plate and the camera body. Keep small mechanical
details crisp. A film rim has a short flat end with a 0.75 px corner.
Perforations, tile edges, sun rays and focus marks have square corners.

Keep the subject at full size. Place the modifier over its lower-right
corner and clear the ink behind it. Leave the distinctive parts visible.
Use the same square cutout for the closed eye on both subjects. Its edges
sit at x = 27 and y = 13.5, leaving two pixels before the lashes and lid.
Keep the cut straight behind a grid, parallel to a pencil and concentric
with a split disk. Avoid following individual lashes or tiles.

Every film plate keeps a solid canister, two projecting rims and a gap
before the film leader. Keep the perforations close enough to read as a
strip. A tall pencil leaves room for two holes across the top, while a
closed eye leaves room for three. Center the lens under the raised finder
and move the camera as one piece when an action needs space.

| Subject          | Modifier   | Result                      |
| ---------------- | ---------- | --------------------------- |
| Film canister    | Closed eye | Hide Films                  |
| Camera           | Closed eye | Hide Features               |
| Film canister    | Pencil     | Film Editor                 |
| Film canister    | Four tiles | Film Icons                  |
| Camera           | Wrench     | FujiMod                     |
| Mountains or sun | Split disk | Shadow Hue or Highlight Hue |

Each reusable drawing in `motifs/` uses paths in the same coordinate system.
The `subject` keeps its proportions. For a compound icon, replace the `corner` with the
modifier's `mark`. Use an `under-<modifier>` contour to clear the mark
where the edge of the subject would otherwise show through. Keep the
outlines disjoint so the even-odd fill preserves the intended silhouette.

Compare the SVG outlines at equal width before judging the rendering at 1×.
Check the intersections at high magnification, then look for gaps that
close up or thin lines that disappear at display size.

Declare combinations in `generate.ts`. Run `node packages/camera-icons/generate.ts`
from the project root after editing motifs. Use `--check` to verify the
finished SVGs. Draw independent plates as one even-odd path in `svg/`.

## Controls

Draw controls on a 24 × 24 grid in `controls/`. Use white fills or strokes
on transparent backgrounds. Adjust the silhouette for the smaller size.
The film roll keeps two perforations along the top edge instead of three.
Keep filenames stable because they identify the controls.
