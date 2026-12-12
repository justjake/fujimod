# Camera icons

The [SDK gallery](https://fujimod.com/docs/sdk/icons/) shows each finished
SVG at camera size and enlarged, in both menu palettes.

## Menu plates

Draw in LCD pixels. A 40 × 30 overlay cell occupies a 45 × 30 grid. The
rounded plate fills 44 × 30 pixels, with one pixel of spacing on the right.
Cut the subject out of the plate with an even-odd fill. Keep strokes and
gaps about two pixels wide. Use lettering only for familiar abbreviations.

Keep the subject at full size. Place the modifier over its lower-right
corner and clear the ink behind it. Leave the distinctive parts visible.
For example, every film plate keeps the spindle, end caps and
perforations. A tall pencil covers more of the leader than a closed eye.

| Subject | Modifier | Result |
| --- | --- | --- |
| Film canister | Closed eye | Hide Films |
| Camera | Closed eye | Hide Features |
| Film canister | Pencil | Film Editor |
| Film canister | Four tiles | Film Icons |
| Camera | Wrench | FujiMod |
| Mountains or sun | Split disk | Shadow Hue or Highlight Hue |

Each reusable drawing in `motifs/` uses paths in the same coordinate system.
The `subject` stays fixed. For a compound icon, replace the `corner` with the
modifier's `mark`. Use an `under-<modifier>` contour to follow its outline
where the edge of the subject would otherwise show through. Keep the
outlines disjoint so the even-odd fill preserves the intended silhouette.

Declare combinations in `generate.ts`. Run `node packages/camera-icons/generate.ts`
from the project root after editing motifs. Use `--check` to verify the
finished SVGs. Draw independent plates as one even-odd path in `svg/`.

## Controls

Draw controls on a 24 × 24 grid in `controls/`. Use white fills or strokes
on transparent backgrounds. Adjust the silhouette for the smaller size.
The film roll keeps two perforations along the top edge instead of three.
Keep filenames stable because they identify the controls.
