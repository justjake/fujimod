# One look for the playback demo and the custom settings editor

The playback demo (`src/features/playback/`) and the custom settings editor
(`src/docs/design/custom-settings-editor/`) become one prototype: playback is
home, and RAW CONVERSION on a frame opens the editor on that frame. This is
the look they share and how the one kit under both is built. Neither
prototype is the precedent; where they differ, the choice below takes the
better of the two.

## Themes

- **EMBOSSED**: raised row plates, after the X100VI's menus: dark gray plates
  between black lines, a lighter plate on the focused row. The playback
  screens are redrawn with these plates.
- **BLACK**: flat, pure black, hairline dividers. The playback demo's Fuji
  dark.
- **HIGH CONTRAST**: BLACK with a ring added on whatever has the focus, a
  plain text menu row included.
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

## How it is built

One kit serves both prototypes. A screen says what is on it; a theme decides
how that is drawn, and may draw it with a different structure, not only
different colors.

### What a screen says

A screen never names a row, a strip or a dialog. It declares its contents in
these terms:

- **Menu**: a titled list of sections and items.
- **Setting**: a named value the owner changes. It is one of a set of choices
  (each a name, with artwork if it has any), a stepped or continuous range,
  on or off, a text, or a point on a grid. It carries its value, whether that
  differs from the saved one, and whether it can be changed now.
- **Action**: something OK does, and what follows: it opens something, it
  cannot be undone, or it is not available now.
- **Fact**: a name and a value to read, as on a photo's info page.
- **Question**: a title, a message, the answers and which one is safe.
- **Places**: the destinations of a mode, as the playback library's ALL,
  PICKS, CALENDAR and MENU.
- **Collection**: photos in order, with their sessions or days, stacks, marks
  and the one in focus.
- **Picture**: a photo and the facts shown over it, in order of importance.
- **Compare**: two pictures, or one picture two ways.
- **Legend**: what each key does now.
- **Notice**: a line that tells the owner what just happened.
- **Editors** for the values a Setting cannot hold: a curve, a color wheel,
  text entry and number entry.

### What a theme decides

A theme is a table of values (sizes, type, colors, how focus is drawn) and a
drawing for each term above. The drawing can change with the theme and with
the room it has:

- A Setting with choices is a strip of artwork in a narrow column, and a row
  that opens a panel of choices in a full-width menu.
- A stepped range is a slider in one theme and a tape dial in another.
- Places are tabs across the top, a rail at the side, or a filmstrip.
- A Question is the camera's message plate with buttons, or a list of rows.
- A Legend is a footer bar inside a menu and chips at the corner over a
  picture.

Themes share a drawing until one needs its own. The table under Parts is the
drawing each term starts with.

### What the drawings are made of

A few pieces that read only the theme's table: plate, text, icon, ring,
stripe, keycap, track, thumb and frame. No drawing sets a color or a size of
its own.

### What every screen shares

Moving the focus, scrolling to keep it in view, presenting and dismissing
sheets and dialogs with their motion, and showing the Legend.

### A screen

A screen is a module that states four things: what it remembers, what each
key does, what it declares in the terms above, and its Legend. Each view of
playback and each section of the editor is one. A shell holds the stack of
screens, the camera controls, the theme switch and the guided tour.

Both prototypes read one sample SD card: its photos, the custom settings in
C1 to C7 and the library, and its films.

A gallery page shows every term in every theme and in each room it can have.
A screen that needs something the terms cannot say adds a term to the kit; it
does not draw its own.

## Flow

- RAW CONVERSION on a frame opens the editor on that frame; the editor has no
  frame strip of its own.
- CREATE JPEG returns to playback on the new frame.
- Loading a frame's recipe and saving it to C1 to C7 go through the editor's
  custom settings rows.
- One panel of camera controls beside the screen.
- One page, with the theme switch.

## Order of work

1. Each theme as one table, and the typeface.
2. The terms, their first drawings, and the gallery page.
3. The custom settings editor declares its contents in the terms.
4. Playback's menus: Q, the playback menu, the panel of choices, the erase
   dialogs and the slot list. What each key does stays; the drawing moves to
   the kit.
5. Playback's pictures: single photo, frame strip, library, calendar, compare,
   zoom and movie.
6. One shell and one page; RAW CONVERSION opens the editor.
