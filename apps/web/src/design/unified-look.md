# One look for the playback demo and the custom settings editor

The playback demo (`src/features/playback/`) and the custom settings editor
(`src/docs/design/custom-settings-editor/`) become one prototype: playback is
home, and RAW CONVERSION on a frame opens the editor on that frame. This is
the look and the parts they share. Neither prototype is the precedent; where
they differ, the choice below takes the better of the two.

## Themes

- **EMBOSSED**: raised row plates, after the X100VI's menus: dark gray plates
  between black lines, a lighter plate on the focused row. The playback
  screens are redrawn with these plates.
- **BLACK**: flat, pure black, hairline dividers. The playback demo's Fuji
  dark. It also serves where high contrast is wanted, with a thicker focus
  ring; there is no separate high contrast theme.
- **GLASS**: one definition, from the two prototypes' Glass themes.

No theme is named after the stock menus.

## Type

The playback demo's condensed face, everywhere on the camera screen.
Full-width menus, sheets and dialogs use its sizes: 25 px text on 57 px rows.
The editor's half-width column keeps a smaller tier.

## Focus

- A plain text menu row: a lighter plate and the accent stripe at its left.
- A control, a thumbnail, or anything the stripe does not suit: a ring.
- Everywhere in the custom settings editor: a ring. Its slider and strip rows
  have no room for the stripe.

## Colors

- The accent follows the mode and is the owner's to set, as FUJIMOD SET-UP
  already offers a REC, a SET-UP and a PLAY color.
- Amber marks something edited and nothing else.
- One color for the check mark on the choice in effect.
- Pick is green and reject is red, as in the playback demo.

## Parts

| Part                   | Shared design                                                                                                                                                                         |
| ---------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Title bar              | The playback demo's bar: wide-spaced capitals, a page counter at the right. A sheet adds the editor's back arrow.                                                                     |
| Menu row               | Label at the left, value and chevron at the right. In a narrow column, the editor's label-over-value rows, two to a line.                                                             |
| Section header         | The playback demo's band. A section that collapses adds the editor's icon and arrow.                                                                                                  |
| List of choices        | The playback demo's panel: title, counter, footer legend. Each choice can carry artwork, and the screen previews the choice under the cursor, as in the editor.                       |
| Sheet                  | Full height from the right while the page under it shrinks back, as the editor's does; the playback demo's footer legend.                                                             |
| Dialog                 | A yes or no question uses the camera's layout: title bar in the accent color, a light message plate, buttons. A menu of actions uses the playback demo's rows, with its red warnings. |
| Key legend             | A footer bar inside menus, sheets and dialogs; chips at the corner over a picture. One keycap: filled, as the X100VI draws its BACK key.                                              |
| Text over the picture  | One treatment per theme, not a choice of four.                                                                                                                                        |
| Badge                  | One outlined badge for a group and for a custom settings slot.                                                                                                                        |
| Tab rail               | One rail, for the playback library and for the editor's sections.                                                                                                                     |
| Slider                 | One track. A continuous value has a round thumb; a stepped value has a block thumb and a stop at each step. The tape dial stays an option.                                            |
| Stepped value in a row | Rating stars and the choice strip both stay; they do different jobs.                                                                                                                  |
| Segmented choice       | The playback demo's: the chosen segment is a light pill.                                                                                                                              |
| Thumbnail              | A white frame on the focused one, as both draw it.                                                                                                                                    |
| Histogram              | One drawing, on the info page and behind the tone curve.                                                                                                                              |
| Compare                | Two frames side by side, and one frame split A and B, both stay; they share labels and legend.                                                                                        |

The parts only one prototype has carry over and take the shared type, colors
and focus: from playback, the toast, zoom with its navigator, the calendar,
movie controls, the thumbnail grid and the pick and reject marks; from the
editor, the tape dial, tone curve, color wheel and mix, WB shift grid, text
keyboard, number pad and QR code.

## Flow

- RAW CONVERSION on a frame opens the editor on that frame; the editor has no
  frame strip of its own.
- CREATE JPEG returns to playback on the new frame.
- Loading a frame's recipe and saving it to C1 to C7 go through the editor's
  custom settings rows.
- One panel of camera controls beside the screen.
- One page, with the theme switch.

## Order of work

1. The three themes and the typeface in the design library.
2. The shared parts, built once in the design library.
3. Each screen of both prototypes moves onto the shared parts.
4. The flow between playback and the editor.
5. One page replaces the separate ones.
