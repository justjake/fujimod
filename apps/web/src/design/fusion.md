# Fusing the playback demo and the custom settings editor

The playback demo (`src/features/playback/`) and the custom settings editor
(`src/docs/design/custom-settings-editor/`) become one prototype: playback is
home, and EDIT on a frame opens the editor on that frame. Both
follow the [interface guidelines](HIG.md); this is how the one kit under them
is built and the order the work goes in. Neither prototype is the precedent;
where they differ, the choice below takes the better of the two.

## The first drawing of each part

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
  picture. A tap on either half of a pair's keycap presses that half's key.
- A menu has three rooms: the camera's full screen, a column beside a
  picture, and a pane of a tablet or desktop window, the densest, which a
  pointer reaches.
- On an iPad or a desktop, a Collection, a Picture and its Editors are panes
  side by side; on the camera they are one screen at a time.

Themes share a drawing until one needs its own. The table above is the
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

## Editing

Editing is a lasting property of a shot, as in Lightroom and Apple Photos, not
a one-shot conversion. EDIT on a frame (in Q and the playback menu) opens the
editor on it.

- **Saved as it changes.** There is no create, cancel or save step for the
  edit itself. BACK and PLAY leave at any time and lose nothing; coming back
  resumes the edit with its undo history and a return to as shot.
- **Never replace a file the camera wrote.** The camera's JPEG is the version
  AS SHOT and is never touched. The first edit of a RAW, with or without the
  camera's JPEG, writes a new JPEG: the unsaved version, with the edited
  mark. It follows the edit, rendered when the owner pauses or leaves, and
  is the only file the editor rewrites.
- **SAVE keeps a version.** SAVE freezes the unsaved version as a permanent
  JPEG and the owner stays in the editor. The next change starts a new
  unsaved version, so one RAW can have a color version and a black and white
  one. Saving again never replaces an earlier saved version.
- **JPEG-only frames** can be edited with what needs no RAW (crop and simple
  tone); the result is a new JPEG.
- **Crop** is part of the edit: a shape (AS SHOT, FREE or a ratio), rotate
  90°, mirror and straighten. On the picture it is a
  frame with handles over a dimmed outside: touch drags corners, edges and
  the frame; the pad moves it, the rear dial scales it and the front dial
  straightens. Every thumbnail shows its version's crop and shape.
- **Recipes travel.** Loading a slot C1 to C7, saving to one, and copying a
  version's edit to other frames are actions on the edit. Copying to a burst
  gives each frame its own unsaved version to check; frames that already have
  unsaved edits are asked about, skipping them by default.
- **Compare** a version with AS SHOT or with another version, with
  playback's compare.
- **Output** (file type, size, quality, color space) is how saved JPEGs are
  written.

The editor is the custom settings editor, opened on the shot. Its column runs
down the left of the picture, one scroll of sections that fold open and
closed in place; the rail beside it jumps to a section and shows where the
focus is.

- **THIS FRAME** heads the column, where RAW CONVERSION heads stock's: the
  frame's row (its file number and the version being edited; OK opens UNDO,
  REDO, BACK TO AS SHOT, COPY EDIT TO GROUP and EDIT FROM a saved version),
  SAVE AS, REVERT TO AS SHOT, then how saved JPEGs are written (file type,
  size, quality, color space, LMO).
- **The version being edited is named.** A change to AS SHOT or to a saved
  version starts the next version: the frame's row reads V2 and the save
  row SAVE AS V2. SAVE AS keeps it and reads SAVED AS V2; the next change
  starts V3. The numbers say what a change does without further copy.
- **REVERT TO AS SHOT** returns the edit to the shot as taken, as stock's
  REFLECT SHOOTING COND. does; it can be undone. A shot's first version is
  AS SHOT everywhere.
- **CUSTOM SETTINGS** lists the camera's custom settings, C1 to C7, by name;
  an empty slot is dim. Focusing one shows it on the picture, at the frame's
  own EXPOSURE; OK asks APPLY C3? and applies its film and recipe, leaving
  EXPOSURE and the crop. Nothing here changes a custom setting except
  **SAVE TO C…**, which chooses a slot and asks before saving the frame's
  film and recipe in it (red when it replaces one). **COPY FROM FRAME…**
  lists the other frames with their films and copies one's film and recipe;
  **COPY FROM 100-0412** then repeats it with one press.
- **CROP** is the second section: a strip of shapes under the aspect ratio
  icon (AS SHOT, FREE, then the aspect ratio mod's ratios in its order,
  widest first: 17:6, 65:24, 2.35:1, 16:9, 3:2, 4:3, 5:4, 7:6, 1:1; a tall
  crop is a wide one turned); FRAMING GUIDELINE, a strip of pictograms of
  the framing guideline mod's guides in its order (NONE, GRID 9, GRID 24,
  HD FRAMING, GOLDEN RATIO, the four GOLDEN SPIRAL corners, DYNAMIC
  SYMMETRY), drawn with the mod's geometry over the crop's rectangle as it
  is seen, the caption naming the chosen guide; a row of POSITION and SIZE;
  the angle (a compact row: the angle icon, the film dials' labeled tape
  without its title line, the value; ±45° in half degrees); one row of icon
  buttons (rotate left, mirror, rotate right); and last RESET CROP, which
  undoes all of them but the guide, which is the editor's, not the shot's. While a CROP row has the focus, the picture beside the column
  is the whole photo with the crop's rectangle and guide.
- **POSITION** and **SIZE** each fill the screen with the whole photo and
  the rectangle. In POSITION the pad moves the crop; in SIZE ▲▼ set its
  height and ◀▶ its width (a fixed shape scales with either). In both, the
  rear dial sizes it, or sets its width when the shape is FREE; the front
  dial straightens it, or sets its height when the shape is FREE. OK
  switches between moving and resizing. BACK returns to
  the column. The legend names each key.
- **EXPOSURE**, stock's PUSH/PULL PROCESSING, leads LIGHT. DYNAMIC RANGE and
  D RANGE PRIORITY stay: the X100VI's RAW CONVERSION lists both.
- **CUSTOM SETTINGS, the film and the recipe's settings** are as in the
  custom settings editor: the film's tools open in place under the film
  simulation, a list previews the choice under its cursor on the picture,
  the caption over the picture names the setting in focus, and the legend at
  the picture's corner says what OK does. Q compares A | B.

## Versions

A shot's versions are its JPEGs: AS SHOT if the camera wrote one, each saved
version, and the unsaved one while there is an edit in progress.

- **Rating and pick belong to the shot**, shared by its versions.
- **The library shows a shot's newest saved version**, with a version count.
  Fn chooses another as the cover, as it chooses a group's key frame.
- **Single view** shows the cover; the title names the version
  (100-0378 · V3 OF 8). VERSIONS in THIS FRAME shows the others.
- **The versions view** is the stack view, titled with the shot. Q on a
  version: edit from this version, make it the cover, compare, show its
  recipe, erase it.
- **In a burst** the levels never nest on screen: the library shows the
  burst as one stack, the burst's stack view shows its frames (each with its
  cover version and version count), and VERSIONS on a frame shows its
  versions.
- **Scope** is VERSION, FRAME or GROUP, and every action names it. Fn turns
  the drawer between them. Erasing a frame asks about its saved versions, keeping them by default.
- **RECENT EDITS**, a place beside ALL and PICKS, lists every saved version
  across all shots and bursts, by when it was edited, newest first.

How a version is named on the SD card, so other devices and the stock
playback see an ordinary photo while the editor knows its RAW, is still to be
found.

## Larger displays

A DISPLAY switch beside the theme chooses CAMERA, one screen at a time with
the camera's keys, or PHONE, TABLET or DESKTOP, a window of that device used
by touch, pointer and keyboard. Each follows the theme switch like CAMERA
does. A device opens across the browser window with the switch above it: at
the window's own size when the window is that kind of device, otherwise at
the device's own window shrunk to fit, so any device can be reviewed from a
phone.

Larger displays compose the camera's screens; they are not a second, reflowed
design. The window's size class decides how many panes show, and each pane's
contents flex to the room it has:

| Size class      | Panes                                        |
| --------------- | -------------------------------------------- |
| CAMERA          | One screen, the camera back beneath it       |
| PHONE           | The photo, the Collection beneath            |
| TABLET, DESKTOP | Places, grid or photo or calendar, inspector |

- **One model, many views.** The library (frames, versions, picks, ratings,
  protect, crops, sessions, sorting, selection) is one store. Each screen
  keeps only its view of it: the frame, scroll, zoom and focus.
- **One focus.** One pane has the keys at a time; a direction past a pane's
  edge moves focus to its neighbor through the focus system. Every key means
  what it means on the camera.
- **Flex inside a pane.** The picture and the grid fill their pane; the tools
  column keeps its width and scrolls; text and controls keep the camera's
  proportions, enlarged.
- **The editor at desk size comes first.** The editor fills the window: the
  rail and tools column at the left, the picture filling the rest, developed
  at the pane's own resolution. Its picture overlays (the caption, legend,
  crop frame and compare split) sit in the picture pane. Its sheets slide in
  over the tools column and leave the picture in view; only on the camera's
  screen, where the column floats over the photo, do they cover the photo
  and push the editor back. EDIT from playback opens it there. The Collection and the panes beside it follow.
- **TABLET and DESKTOP are the concepts' frame** (`concepts/library.webp`,
  `calendar.webp`, `editor.webp`): a title bar naming the place, its counts and
  the grid's options (STACKED or FLAT, the sort, N PER ROW, SELECT); the places
  at the left (PLAYBACK, the SD CARD's folders with its free space, CUSTOM
  SETTINGS C1 to C7); the grid in the middle, which OK turns into the photo,
  drawn as on the camera, and CALENDAR into a month of day covers; the
  inspector at the right (the frame, its stars, histogram, exposure, RECIPE,
  CAMERA and FILE, and Q · THIS FRAME). Editing,
  the editor takes the middle and the inspector's room; a desktop keeps the
  places beside it. The frame is drawn at the concepts' 1600-pixel width and
  scaled to the window. It adds no drawings of its own: the places, the
  inspector's facts and actions and the day's summary are kit menus in the
  pane room; the title, its switches and the erase question are
  kit pieces; the thumbnails and the month are the camera library's own, so
  a change to how a thumbnail or a day looks shows on the camera and in
  every window.
- **One browser, two arrangements.** The place, sorting, selection and the
  bar's actions are one browser; a phone arranges it as tabs over the
  thumbnails, a tablet or desktop as the frame.
- **No camera keys outside CAMERA.** A phone, tablet or desktop window has
  no legend and no row of the camera's keys; it is used as such a device is.
  The photo takes touch as the camera's screen does: a swipe to the next
  frame, a tap for the details, a double tap or a pinch to zoom. A pointer
  gets arrows at the photo's edges. BACK shows over the photo only while
  there is something to leave: an open group or a drawer; zoom leaves by
  pinching in or a second double tap. LIBRARY in
  the title bar returns from the photo to the thumbnails. A keyboard keeps
  the camera's keys: in the thumbnails the arrows move, ENTER opens, [ ]
  change the grid size, , . step the place, A picks, X rejects, F flattens
  stacks, Q edits and ESC shows the photo; [ out of a single photo returns to
  the thumbnails.
- **PHONE stacks the photo over the Collection.** Its CALENDAR tab shows the
  month in place of the thumbnails; a day with frames opens them, and
  ‹ NOVEMBER over them or the tab returns to the month. On the desktop
  ‹ NOVEMBER sits in the title bar.
- **Places** are ALL, PICKS, RECENT EDITS, the CALENDAR's days and REJECTS,
  then the SD card's folders, each with its count.
- **Sorting:** newest first, oldest first, file number, or rating. Sorted by
  date, frames keep their session headers.
- **Selection:** a click chooses one frame; Shift extends to a range and
  Command or Ctrl adds and removes one; SELECT does the same by touch. The
  bar over the grid acts on the selection and names how many: PICK,
  REJECT, a rating, PROTECT, MOVE TO FOLDER and ERASE.
- **Folders:** NEW FOLDER makes the next folder number (102_FUJI). Moving a
  frame renames its files into that folder; its versions go with it. Erasing
  asks first, as on the camera.

## Playback keys

Each body keeps its own stock playback keys where stock does the job well;
owners' muscle memory comes from their body. Every screen and action is
reachable with the keys every body has: the four directions (a pad or a focus
stick), MENU/OK, DISP/BACK, PLAY and one zoom control (a rear dial, a rocker,
a ring or zoom buttons). Q, a trash button, AE-L/AF-L, Fn and a front dial are
shortcuts for things also in a menu, since many bodies lack one or more of
them.

- **◀▶ step shot to shot**; a burst is one shot. Inside a burst they step
  frame to frame and stop at its first and last frame.
- **▲ goes into a burst:** the first press opens its strip along the
  bottom, the second its grid. **▼ or DISP/BACK steps back out**, grid to
  strip to the shot; in the grid ▼ leaves from the last row.
- **MENU/OK always raises THIS FRAME** (THIS CLIP on a movie), a drawer
  risen from the bottom edge, the photo still in view above it: one row of
  tools, each an icon over its name (PICK, RATING, PROTECT, REJECT, EDIT,
  VERSIONS, RESIZE, RECIPE, SEND, MENU). ◀▶ move along them and OK uses
  one; PICK, REJECT and PROTECT show when they are on, and RATING shows its
  stars. OK on RATING swaps the tools for five stars set with ◀▶ or ▲▼; OK
  or DISP/BACK puts them away. RECIPE loads the frame's settings to C1–C7;
  MENU opens the playback menu. On a burst Fn turns the tools to the whole
  burst. ▲ or DISP/BACK lowers the drawer, which stays up while the front
  dial or control ring changes the picture.
- **DISP/BACK leaves first:** an open burst, zoom and menus. On the shot it
  cycles as the X70's stock does: the photo, the clean photo, the info
  pages (▲▼ turn them), then RATING's stars, after which it returns to the
  photo.
- **The front dial and control ring change the picture**, as on stock.
- **Q edits**, as stock Q opens RAW CONVERSION: it opens the editor on the
  frame. A movie's edits are in THIS CLIP.
- **The zoom control is one axis of scale.** Zooming out steps the
  magnification down to the whole photo, the open burst's grid, then the
  library's grid, its larger grids, and
  the calendar; zooming in returns the same way. Its press zooms to the focus
  point; a double tap zooms where it lands.
- **Erase triages.** A press of the trash key marks reject; holding it opens
  the erase menu.
- **Movies take stock's keys:** ▼ plays and pauses, ▲ stops, ◀▶ change the
  speed while playing and step frames while paused, MENU/OK pauses with the
  volume shown.
- **Bodies whose ▲ carries the trash mark** (X10, X20, XF1, XQ1/2, X-A1/2/3,
  X-A10, X-M1; the X100S marks its command dial's up position) keep ▲ as the
  trash key, and DISP/BACK cycles the display modes, as on their stock. The
  body catalog records which key carries the trash mark.

## Flow

- EDIT on a frame opens the editor on that frame; the editor has no frame
  strip of its own.
- One panel of camera controls beside the screen.
- One page, with the theme switch.

## Joining the playback pull request

FujiMod pull request 1079 joins the editor to the playback demo on its own
and is the base going forward. Once it lands, this editor moves into it one
section at a time, rebuilt into its editor rather than merged: CROP, CUSTOM
SETTINGS (C1–C7, APPLY, SAVE TO C…, COPY FROM FRAME…), THIS FRAME, the
column's folding sections, dividers and rail icons, then the theme tables
and gallery. Each section lands with its tests and a screenshot in the
joined app; this branch's copy of playback and this document then retire.

Where the two differ:

- **Variants** are 1079's versions, and the editor calls them variants:
  saved when the editor is left, editing the shot as taken starts one. The
  section is THIS FRAME AND VARIANTS; its variants row is a strip of the
  shot's variants (◀▶ choose one) with + NEW VARIANT at its right, which OK
  also does. They replace this document's SAVE AS. Variants are numbered,
  and the number only goes up: an erased variant's number is never reused.
  The film's short name follows it where a variant is listed (3 CC, 4 AST).
  File names carry only the number, never the film.
- **▲▼ in playback** are 1079's: ▼ shows the histogram, and ▲▼ start and
  stop a movie.
- **MENU/OK** is this document's: it always raises THIS FRAME, drawn as
  1079 draws it; the front dial turns it to the burst.
- **Looks:** playback keeps 1079's look and themes. Only the editor takes
  this document's look. Playback's screens are still drawn with the kit's
  components: 1079's three themes are theme tables of their own (playback,
  playback fuji, playback glass), and in them the components draw exactly
  as 1079's screens do, checked by comparing screenshots before and after.
- **The guided tour** is 1079's. Its steps follow the keys above, and it
  gains steps for CROP and CUSTOM SETTINGS.
- **Controls:** the camera back under the screen is this document's, the
  body's real rear controls; tapping a key in a legend presses it, as in 1079.

### Playback's screens as components

1079's playback engine builds each screen as HTML and swaps the screen's
view with its own slide and fade transitions, swipe ghosts and touch
handling, which find rows and the shade outside a popup by data attributes.
The engine keeps all of that. Every screen is a component in
`features/playback/views/`: the engine builds the screen's model, plain
data, and mounts the component into the view, unmounting it when the view
leaves. The components keep 1079's markup classes, styles and data
attributes and draw pixel for pixel as its HTML did, checked by comparing
screenshots of the same keys before and after. A popup takes the screen
behind it as markup rendered from that screen's model.

## Order of work

1. Each theme as one table, and the typeface.
2. The terms, their first drawings, and the gallery page.
3. The custom settings editor declares its contents in the terms: the tab
   rail, setting rows, sliders and strips in every theme, then editing and
   versions as described above.
4. Playback's menus: Q, the playback menu, the panel of choices, the erase
   dialogs and the slot list. What each key does stays; the drawing moves to
   the kit.
5. Playback's pictures: single photo, frame strip, library, calendar, compare,
   zoom and movie.
6. One shell and one page; EDIT opens the editor.
7. Larger displays: the editor at desk size (its screen size read from its
   pane instead of fixed at 720 by 480, then the picture developed at the
   pane's resolution, then the DISPLAY switch); then the library as one
   store with per-screen views, the pane shell and focus between panes, the
   Collection beside the Picture, and organization, sorting and file and
   folder management.
