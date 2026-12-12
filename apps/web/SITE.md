# Website structure

The website introduces Fujimod, hands out the SD card files and documents
features in the manual. This document also defines the editing rules for
the homepage reels.

## Home page (`/`)

In this order:

1. The personal note uses the 0.2.0 release date and the generated credits
   data. “Everyone” shows contributors and links to `/credits`.
2. One player cycles through three selectable feature reels. The group
   descriptions link into the manual and show the feature hover cards.
   The player pauses out of view and starts on a still when the viewer
   prefers reduced motion. Each group has a direct link (`#reel-shooting`,
   `#reel-looks`, `#reel-controls`).

   The inline video drives the edit. Each reel plays an excerpt identified
   by the recording's chapter cues. A tap starts playback directly. The
   captions and progress bar sit below the LCD. Use the recorded camera
   interface for every menu, control and setting. Keep the entire LCD in
   frame. Any magnification must happen in camera playback.

   Keep the parent row, the choice and its confirmation in order. Cut
   preparation and processing time. Hold the result long enough to read it.

   - Shooting tools opens SHAPE & ASPECT, selects 65:24 and shows the
     landscape in live view and playback.
   - Image looks and recipes shows HALATION off, changes STRENGTH and SIZE,
     then shows the saved photo. Both shots use the same X70 streetlamp
     RAW and CineStill 800T.
   - Controls and system assigns ASPECT RATIO to the exposure compensation
     dial, then turns it to change the framing in live view. The inset
     follows the recorded dial positions. Its X70 top plate is a monochrome
     render with redrawn markings from [CAMERA ( Fujifilm X70 )](https://sketchfab.com/3d-models/camera-fujifilm-x70-5fd32c3c004f4fe4aecaaab8e2b89783)
     by [McCLOUD2101](https://sketchfab.com/McCLOUD2101), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).

3. Two columns: the release notes on the left, a small SD card on the right
   with a checkbox per camera, a Recipes checkbox with a recipe list, and the
   download button. The SD card states that Fujimod lives on the SD card; it
   does not list the card's files. On narrow screens the SD card comes first.
   The release notes link to all releases and the manual's menu index.
4. The emulator, with **Launch Fujimod**.
5. The camera table, with progress from the catalog and outlines on released
   bodies.

## Manual (`/docs/manual/`)

The manual home page is an outline of chapters and their pages, without
videos. A page covers one area of the camera, like a page of Fujifilm's own
manual, and may span several menu rows and several mods. Menu rows are
anchors on their page; options never get their own URL.

Chapters follow the order of Fujifilm's manuals, with every setting that
changes how pictures look in one chapter, followed by the chapter on
organizing them:

1. Getting Started
2. Taking Photographs
3. Image Quality
4. Custom Settings (EDIT/SAVE CUSTOM SETTING, CUSTOM SETTINGS BKT,
   DISPOSABLE)
5. Movies
6. Controls and Display
7. System & Storage (updates, BOOT SETUP, backups, SD card, system changes)

The manual reads chapter order, page definitions and menu rows from
`src/docs/manual.generated.json`. Each
feature page opens with a short introduction, then a section per menu row.

A page says each fact once. The page's menu path appears once under its
title, and its cameras once at the top; a section shows cameras only when they
differ ("X70 only"). The page's own row is not a section: its summary and
options join the introduction, and its summary is left out when the page has
an introduction. Sections are titled by the row name alone, with rows inside a
row nested beneath it. A section shows a path only for a route outside the
page's menu ("Also in SET-UP › SCREEN SET-UP"). Choices without descriptions
are one inline list ("ON · OFF").

The menu index (`/docs/manual/menus/`) lists every menu row Fujimod adds or
changes, in camera menu order, using the same rows and order as the home
page outline. Each row is a link to its place on the manual page that covers
it. One mapping from menu paths to manual pages drives both the index and
the chapters, and every shown row maps to a page.

### Photo comparisons

A section whose recordings kept photographs shows them between the section's
title (with its summary) and its options. The photographs sit side by side in
one row with a narrow gap, from the text column's left edge to the window's
right edge. Each photograph is captioned with its settings as the camera shows
them, and the default setting is always among them, so readers see what they
get without changing anything.

With the pointer over a photograph, every photograph shows its 1:1 pixels at
the same point, following the pointer, and a black one-pixel cross replaces
the pointer at that point on every photograph. Leaving the row returns to the
whole photographs. On touch screens a tap zooms, dragging follows the finger,
and another tap returns.

## Other pages

- `/safety`: the risks of custom firmware and how Fujimod mitigates them.
- `/credits`: GitHub Contributors (from the generated credits data), Testing & Feedback,
  Recipe Authors (each author with their recipes, linked to each recipe's
  source), Photographs (a row of each photographer's scene photographs;
  a photograph opens in a lightbox) and Open Source (generated from a CycloneDX SBOM of everything the
  camera image, website and emulator ship, with each license's full text and
  a link to the source at the shipped version).
- `/releases`: release notes from the built release data, refreshed from
  `/releases/list` in the browser.

The personal note and the safety text are written in the website itself.

Text pages (`/safety`, `/credits`, release notes) share one layout with an
outline of their headings beside the text. The manual and the SDK docs share
one docs layout with the chapter sidebar.
