# Playback and custom settings editor

The demo at `/features/playback/` browses a sample card. **EDIT** in the
frame drawer or **Q** on a photo opens the editor on that frame.
`PlaybackDemo.tsx` connects the playback engine to the editor through
`editor-bridge.ts`, which converts photo and recipe state and writes the
edited variants back into the demo library.

## Shared drawings

`src/design/kit/terms.ts` defines the menu, setting, action, fact,
question, places, picture and legend data. The renderers under
`src/design/kit/` draw these terms. `src/design/themes.ts` defines the theme
tables for playback and the editor, including focus, rails, surfaces and
type. The design kit gallery at `/docs/design/kit/` displays the components
and theme variants. See the [interface guidelines](HIG.md) for the design rules.

Playback views in `src/features/playback/views/` are components the playback
engine mounts from its screen model. The custom settings and playback
prototypes share the editor in `src/features/playback/editor/unified-editor.tsx`.

## Editing

The frame editor can crop a photo, adjust its recipe, compare looks and create
numbered variants. Leaving the editor synchronizes those variants with the
sample library. The custom settings editor also runs in a live-view prototype
at `/docs/design/custom-settings-editor/`, where it edits custom setting slots.

The playback demo includes camera and desk layouts. The desk layout uses
`src/features/playback/desk/` for collection browsing and the adjacent picture
and editor panes.
