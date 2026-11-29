export const fluidKitRoot = '/docs/fluid-kit/';
export const fluidKitUpstream = 'https://fluidkit.mogilnikov.dev';

type Example = {
  caseId: string | undefined;
  title: string;
  component: string;
  preview: string;
};

type Section = {
  id: string;
  title: string;
  content?: string;
  examples?: readonly Example[];
};

type Page = {
  slug: string;
  title: string;
  sections: readonly Section[];
  api: readonly { name: string; component: string }[];
};

const example = (
  caseId: string | undefined,
  title: string,
  component: string,
  preview: string,
): Example => ({
  caseId,
  title,
  component,
  preview,
});

export const fluidKitPages: readonly Page[] = [
  {
    slug: 'blur',
    title: 'Liquid Blur',
    sections: [
      {
        id: 'start',
        title: 'Get started',
        content: `
Add \`focal/fluid-kit\` to your library dependencies and include \`Glass.h\`. Declare the contents inside \`FOCAL_FLUID_GLASS\`. Put the artwork in an earlier sibling layer so it shows through.

\`\`\`c
FOCAL_FLUID_GLASS("action", .width = 176, .height = 48,
    .variants.interactive = 1, .dark = 1) {
    FOCAL_FLUID_GLASS_LABEL(.label = "Select");
}
\`\`\`
`,
      },
      {
        id: 'entries',
        title: 'Entries',
        content: `
The Focal port is a C library. Add \`focal/fluid-kit\` to the library's \`libs\` list and include \`Glass.h\`. Include \`FluidKit.h\` for the combined public API, or use the individual headers when a component only needs part of the library. The glass pane and group are declared with \`FOCAL_FLUID_GLASS\` and \`FOCAL_FLUID_GLASS_GROUP\`; neither needs a separate runtime installer.

The upstream web package has optional press and group scripts. Focal handles those behaviors through its component, input, and render lifecycle, so the web package entries and install calls do not apply here.
`,
      },
      {
        id: 'classes',
        title: 'Glass variants',
        content:
          'Set the pane options in `Focal_FluidGlassProps.variants`: `clear`, `tint`, `lens`, `interactive`, `highlight`, `swell`, `stretch`, `opaque`, `flat`, `transparency`, and `depth`. A zero numeric field uses its default; use `opaque` or `flat` for the meaningful zero endpoints. See the [`Glass.h` API](/docs/sdk/focal/components/fluid-glass/#api).',
        examples: [
          example(
            'blur-variants',
            'Clear, tinted, interactive',
            'fluid-glass',
            'tinted-clear-and-plain-glass',
          ),
        ],
      },
      {
        id: 'layers',
        title: 'Layers',
        content:
          'In the SDK preview, Glass blurs and saturates the scene already drawn behind it, then paints the tint, volume shading, rims, and edge. The Backdrop toggle changes only the filter. Wrap the pane in `FOCAL_DROP_SHADOW` to add a drop shadow.',
      },
      {
        id: 'customize',
        title: 'Customize',
        content:
          "Set `transparency` and `depth` in the pane's variants; each defaults to 0.5. Set `opaque` for zero transparency or `flat` for zero depth. Set `width` and `height` to size the pane, or leave either at zero to fit its content. Set `radius` for its corners; zero uses the capsule default. `padding`, `column`, and `gap` arrange the contents.",
      },
      {
        id: 'colors',
        title: 'Colors',
        content:
          'Set `dark` to choose the dark palette. Set `variants.tint` and `variants.tint_color` for a colored fill, and pass `label_color` to `FOCAL_FLUID_GLASS_LABEL` to override the label color.',
      },
      {
        id: 'theming',
        title: 'Theming',
        content:
          'Focal does not read a web `data-theme` attribute or system color scheme. The pane and group take an explicit `dark` value and resolve their material from it. Use `FOCAL_THEME(theme)` to scope the surrounding Focal component tree to the selected theme; keep the glass `dark` value consistent with that theme. Glass label text uses the material contrast color unless `label_color` is supplied.',
      },
      {
        id: 'tailwind',
        title: 'Tailwind & layers',
        content:
          'CSS cascade layers, Tailwind imports, and `@layer liquid-blur` are web setup. Focal draws glass through its native component and renderer APIs, so there is no stylesheet import or CSS layer order to configure.',
      },
      {
        id: 'accessibility',
        title: 'Accessibility',
        content:
          'Set `disabled_glass_effects` on the current theme’s material to disable translucency, glint, volume shading, or backdrop filtering. Set `reduced_motion` on the pane to retain the press highlight while disabling swell and stretch.',
      },
      {
        id: 'press',
        title: 'Press effects',
        content:
          'Set `variants.interactive` to enable highlight, swell, and stretch together. Use `highlight`, `swell`, and `stretch` to enable them individually. Set `stretch` to `FOCAL_FLUID_STRETCH_X` or `FOCAL_FLUID_STRETCH_Y` to constrain it to one axis.',
      },
      {
        id: 'groups',
        title: 'Glass groups',
        content:
          'Glass Group shares the backdrop filter, fill, volume shade, and rim across the merged outline in the SDK preview. The Backdrop switch isolates the filter. The Effects switch compares the full material with an opaque fill. The Blob examples show how the shapes merge.',
        examples: [
          example(
            'blur-dock',
            'Group: split and dock',
            'fluid-glass',
            'two-children-sharing-one-surface',
          ),
          example('blur-drops', 'Group: drops', 'fluid-blob', 'drag-a-drop-into-the-pill'),
          example(undefined, 'Blob merge distance', 'fluid-blob', 'when-blobs-join'),
        ],
      },
      {
        id: 'edges',
        title: 'Scroll edges',
        content:
          'Set `edge` on `Focal_ScrollViewStyle` to fade the contents at the scroll view boundaries; set `horizontal` for the x axis. `FOCAL_FLUID_EDGE_DEFAULT` supplies the default distances and strength. The fade belongs to the scrolling view and does not require a glass pane. See [Scroll Edge](/docs/fluid-kit/edge/).',
      },
      {
        id: 'components',
        title: 'Components',
        content:
          'Use `FOCAL_FLUID_GLASS(name, ...)` for a pane and put its content between the macro declaration and its closing brace. `FOCAL_FLUID_GLASS_LABEL` provides a centered text control. Wrap neighboring panes in `FOCAL_FLUID_GLASS_GROUP` to draw their merged fill and outline together; set `merge`, `transparency`, and `depth` on the group. These are Focal C declarations rather than web `Glass` components or hooks. See the [`Glass.h` API](/docs/sdk/focal/components/fluid-glass/#api).',
      },
      {
        id: 'api',
        title: 'API',
        content:
          'Use the pane and group declarations for layout and interaction. Use `Focal_FluidGlassVariants_resolve` for the calibrated material values, and `Focal_FluidBlobBuild` when you need the merged geometry by itself.',
      },
      {
        id: 'support',
        title: 'Support',
        content:
          'The SDK preview applies the filter in WebGL. The camera renderer draws the translucent material over its live-view plane. Camera frame timing remains unverified.',
      },
      {
        id: 'limitations',
        title: 'Limitations',
        content:
          'The WebGL renderer samples the previously drawn scene for panes and groups. The camera renderer composites the translucent material over the separate live-view plane.',
      },
      {
        id: 'faq',
        title: 'FAQ',
        content:
          '#### How do I add Glass to a Focal component?\n\nAdd `focal/fluid-kit` to the library dependencies, include `Glass.h`, and declare `FOCAL_FLUID_GLASS`.\n\n#### Does it blur the artwork behind glass?\n\nIn the SDK preview, panes and merged groups filter artwork already drawn behind them. Use `FOCAL_GLASS_BACKDROP` in the material’s disabled effects mask to turn off the filter and keep the tint.\n\n#### How do I enable the dark appearance?\n\nSet `dark` on the pane or group.\n\n#### What happens for reduced motion?\n\nSet `reduced_motion` on the pane. Its highlight remains active while swell and stretch are disabled.',
      },
    ],
    api: [
      { name: 'Glass and Glass Group', component: 'fluid-glass' },
      { name: 'Blob geometry', component: 'fluid-blob' },
      { name: 'Material', component: 'material' },
    ],
  },
  {
    slug: 'morph',
    title: 'Morph',
    sections: [
      {
        id: 'start',
        title: 'Get started',
        content: `
Include \`Morph.h\` and declare the component with \`FOCAL_FLUID_MORPH\`. Set the button and panel sizes, corner radii, and colors. The component draws its own MORE/CLOSE label and two sample rows; tapping the shape opens or closes it.

\`\`\`c
FOCAL_FLUID_MORPH("details", .button_width = 160, .button_height = 44,
    .panel_width = 320, .panel_height = 180,
    .button_radius = 22, .panel_radius = 16,
    .button = {36, 38, 44, 255}, .panel = {240, 242, 247, 255},
    .text = {24, 26, 30, 255});
\`\`\`

See the [Morph.h API](/docs/sdk/focal/components/fluid-morph/#api).
`,
      },
      {
        id: 'examples',
        title: 'Examples',
        examples: [
          example('morph-corner', 'Corner menu', 'fluid-morph', 'a-button-unfolding-into-a-panel'),
        ],
      },
      {
        id: 'match',
        title: 'Shared elements',
        content: `
Use \`matches\` to describe a visual part in both states. Each \`Focal_FluidMorphMatch\` supplies a name, button and panel coordinates and sizes, and a color. The two copies crossfade and move between those boxes during the spring. At rest, only the copy for the current state is drawn.

The component draws up to four matches as colored rounded rectangles. Caller-provided match content remains open. See the [Morph.h API](/docs/sdk/focal/components/fluid-morph/#api).
`,
      },
      {
        id: 'layout',
        title: 'How it works',
        content: `
The shape starts at the button size, centered in a fixed footprint sized to the panel. Springs animate its position, width, height, fill, and corner radius. The panel rows appear as the shape opens and are replaced by the MORE/CLOSE label as it closes. The current component supplies the content for both states.

The optional \`controlled\` and \`open\` props let the caller own the open state. In controlled mode, update \`open\` after \`on_open\` reports a tap. See the [Morph.h API](/docs/sdk/focal/components/fluid-morph/#api).
`,
      },
    ],
    api: [{ name: 'Morph', component: 'fluid-morph' }],
  },
  {
    slug: 'indicator',
    title: 'Indicator',
    sections: [
      {
        id: 'start',
        title: 'Get started',
        content: `
Include \`Indicator.h\` and declare \`FOCAL_FLUID_INDICATOR\` where the tabs belong. Give each item a stable value and label. The component draws a track, labels, and a moving thumb.

\`\`\`c
static const struct Focal_FluidIndicatorItem items[] = {
    {"photos", "Photos"}, {"albums", "Albums"},
};

FOCAL_FLUID_INDICATOR("tabs", .items = items, .count = 2,
    .default_selected = 0);
\`\`\`

Set \`vertical\` for a menu. Each row fits the track width, and \`height\` sets the row height. Set \`separator_before\` on the row after a divider. Use \`FOCAL_FLUID_INDICATOR_REST\` as the initial selection for an action menu.
`,
      },
      {
        id: 'examples',
        title: 'Examples',
        examples: [
          example('indicator-menu', 'A menu', 'fluid-indicator', 'a-menu-with-a-moving-highlight'),
          example(
            'indicator-tabs',
            'Tabs',
            'fluid-indicator',
            'segmented-tabs-with-a-moving-thumb',
          ),
        ],
      },
      {
        id: 'triggers',
        title: 'Triggers',
        content: `
- \`FOCAL_FLUID_INDICATOR_AUTO\` follows mouse and pen hover in the preview and follows a press across the items on touch screens.
- \`FOCAL_FLUID_INDICATOR_PRESS\` follows a press. Releasing over a different enabled item selects it unless \`no_click\` is set.
- \`FOCAL_FLUID_INDICATOR_HOVER\` follows a hovering pointer and accepts taps to select an item.
- \`FOCAL_FLUID_INDICATOR_MANUAL\` lets the caller move the thumb with \`Focal_FluidIndicator_to\`.

The highlight holds over a divider and fades out on the last item when the pointer reaches a disabled row. Leaving the menu takes it back to its resting item, if present.

The thumb also follows toolkit focus in automatic modes. Arrow keys move between enabled items and wrap at either end. Set \`no_focus\` to leave the thumb on its selected item when keyboard focus moves.
`,
      },
      {
        id: 'options',
        title: 'Options',
        content: `
The \`Focal_FluidIndicatorProps\` struct configures the component:

| Field | Behavior |
| --- | --- |
| \`items\`, \`count\` | Item values, labels, disabled state, optional menu dividers, and item count. Up to 16 items. |
| \`selected\`, \`default_selected\`, \`controlled\` | Initial or caller-owned selection. In controlled mode the caller supplies \`selected\` on each pass. |
| \`active\` | Caller-owned active item when controlled; use \`FOCAL_FLUID_INDICATOR_REST\` for none. |
| \`trigger\` | One of the trigger enum values described above. |
| \`no_click\`, \`no_focus\` | Disable selecting a different item on drag release, or suppress selection-driven focus changes. |
| \`vertical\`, \`width\`, \`height\`, \`item_padding\`, \`radius\`, \`item_radius\`, \`text_size\` | Layout direction, track width, track or menu row height, inset, corner radii, and label size. Zero width fits the items. |
| \`track\`, \`thumb\`, \`pressed_thumb\`, \`text\`, \`selected_text\` | Track, resting thumb, pressed thumb, ordinary label, and active label colors. |
| \`animate_labels\` | Uses Fluid Text label transitions and retargets the thumb as a label's fitted width changes. |
| \`on_select\`, \`on_active\`, \`context\` | Selection callback, active-item callback (index \`-1\` means none), and their shared context. |

The position, width, height, and presence each have their own spring. Defaults are 0.10 seconds for x/y, 0.11 for width/height, and 0.12 for presence, all with no bounce. There is no public spring override in the current props.
`,
      },
      {
        id: 'api',
        title: 'API',
      },
      {
        id: 'parts',
        title: 'Parts',
        content: `
\`FOCAL_FLUID_INDICATOR\` draws the track, items, and thumb together. Pass the item list and appearance through its props.
`,
      },
      {
        id: 'composition',
        title: 'Composition',
        content: `
Items come from the \`items\` array. Tabs run horizontally and menus run vertically. In a menu, \`separator_before\` places a rule above a row while keeping the row selectable.
`,
      },
      {
        id: 'hook',
        title: 'The hook',
        content: `
There is no separate hook or framework binding in this C component. Read its placed state with \`Focal_FluidIndicator_state\` using the root layer ID, or move it with \`Focal_FluidIndicator_to\`. In controlled mode, update \`selected\` and \`active\` on the next layout pass in response to the callbacks.
`,
      },
      {
        id: 'layout',
        title: 'How it works',
        content: `
Labels are measured before layout, including while animated labels change width. Tabs fit their own labels. Menu rows share a width set by the track or the widest label. Each layout pass updates the item frames. A resting thumb follows its item directly, while a moving thumb keeps its spring aimed at the current frame.

The default height is 44 pixels, the default text size is 15, and the container fits its contents unless \`width\` is set. Item count is capped at 16.
`,
      },
      {
        id: 'glass',
        title: 'With Liquid Blur',
        content: `
Wrap the Indicator in a [Glass pane](/docs/fluid-kit/blur/) and pass translucent colors for the track and thumb. The [mail tabs](/docs/fluid-kit/text/#tabs-with-counts) show this composition with resizing labels.
`,
      },
      {
        id: 'support',
        title: 'Focal support',
        content: `
The live examples run the Focal component in WebAssembly. The component uses the same Focal gesture and focus APIs on camera.
`,
      },
      {
        id: 'limitations',
        title: 'Limitations',
        content: `
The Focal component draws text labels and uses the standard spring settings. Thumb motion blur and caller-provided item content remain open.
`,
      },
    ],
    api: [{ name: 'Indicator', component: 'fluid-indicator' }],
  },
  {
    slug: 'drag',
    title: 'Drag',
    sections: [
      {
        id: 'start',
        title: 'Get started',
        content: `
Include \`Drag.h\` and declare \`FOCAL_FLUID_DRAG\` inside the track where the sheet or card should move. Snap offsets are pixels along the selected axis; \`initial\` is the starting index.

\`\`\`c
static const int snaps[] = {0, 120, 260};

FOCAL_FLUID_DRAG("sheet", .snaps = snaps, .snap_count = 3, .initial = 1,
    .axis = FOCAL_FLUID_DRAG_VERTICAL,
    .width = 300, .height = 280, .radius = 26,
    .title = "Nearby", .sheet = {236, 238, 244, 255},
    .text = {22, 24, 28, 255});
\`\`\`

See the [sheet preview](#examples) and the [Drag.h API](/docs/sdk/focal/components/fluid-drag/#api).
`,
      },
      {
        id: 'examples',
        title: 'Examples',
        examples: [
          example(
            'drag-snap',
            'Snap points',
            'fluid-drag',
            'a-sheet-dragged-between-its-snap-points',
          ),
          example('drag-sheet', 'Sheet with a list', 'fluid-drag', 'a-sheet-with-a-list-inside'),
          example(undefined, 'Drag by the handle', 'fluid-drag', 'a-card-dragged-by-its-grabber'),
        ],
      },
      {
        id: 'snapping',
        title: 'Snapping',
        content: `
On release, Drag estimates where the offset will coast under scroll deceleration and chooses the nearest snap point. A slow drag tends to settle nearby; a flick can skip intermediate points. Use \`snaps\` with \`snap_count\` for offsets on the selected axis, or \`points\` for two-axis positions. \`Focal_FluidDragSnap\` exposes the same target calculation.

The settling spring carries the release velocity. \`FOCAL_FLUID_DRAG_RUBBERBAND\` and \`FOCAL_FLUID_DRAG_DECELERATION\` define the defaults. Set \`no_rubber = 1\` to stop at the bounds. Use \`Focal_FluidDrag_to\` to settle at a snap index, or \`Focal_FluidDrag_at\` to settle at an offset.

See [snap points in the preview](#examples) and the [Drag.h API](/docs/sdk/focal/components/fluid-drag/#api).
`,
      },
      {
        id: 'gesture',
        title: 'The gesture',
        content: `
A drag starts after the pointer moves \`FOCAL_FLUID_DRAG_SLOP\` (4 pixels) along its axis. With a horizontal or vertical axis, movement across that axis remains available to the surrounding gesture. \`handle_height\` makes a strip at the top of the sheet the handle; zero makes the whole sheet draggable.

Use \`disabled\` to prevent dragging and \`has_follow\` with \`follow\` to make the sheet chase the pointer. The \`on_start\`, \`on_move\`, \`on_end\`, \`on_snap\`, and \`on_rest\` callbacks report the gesture and settling lifecycle.

See [drag by the handle](#examples) and the [Drag.h API](/docs/sdk/focal/components/fluid-drag/#api).
`,
      },
      {
        id: 'scroll',
        title: 'A list inside',
        content: `
Give a vertical sheet a \`scroll_style\` to hand a gesture between the sheet and its list. The sheet moves first while the list is at its start or while the sheet is not fully open; otherwise the list scrolls. Set \`scroll_inset\` and, when needed, \`scroll_top\` to position the scroll area inside the sheet.

See the [sheet with a list preview](#examples) and the [scroll handoff fields in Drag.h](/docs/sdk/focal/components/fluid-drag/#api).
`,
      },
    ],
    api: [{ name: 'Drag', component: 'fluid-drag' }],
  },
  {
    slug: 'lift',
    title: 'Lift',
    sections: [
      {
        id: 'examples',
        title: 'Examples',
        examples: [example('lift-below', 'Menu below', 'fluid-lift', 'a-card-lifting-its-menu')],
      },
    ],
    api: [{ name: 'Lift', component: 'fluid-lift' }],
  },
  {
    slug: 'layout',
    title: 'Layout',
    sections: [
      {
        id: 'examples',
        title: 'Examples',
        examples: [
          example(
            'layout-list',
            'List rows settling into place',
            'fluid-layout',
            'list-rows-settling-into-place',
          ),
        ],
      },
    ],
    api: [{ name: 'Layout', component: 'fluid-layout' }],
  },
  {
    slug: 'edge',
    title: 'Scroll Edge',
    sections: [
      {
        id: 'start',
        title: 'Get started',
        content: `
Add \`focal/fluid-kit\` to your library dependencies and include \`Edge.h\`. Set \`edge\` on the scrolling view's \`Focal_ScrollViewStyle\`; \`horizontal\` selects the axis.

\`\`\`c
struct Focal_ScrollViewStyle style = {
    .edge = FOCAL_FLUID_EDGE_DEFAULT,
};
\`\`\`

The default fades up to 28 pixels at each end with full strength. Set \`start\` or \`end\` to zero to disable that side. Each fade is limited by the content hidden past its edge.
`,
      },
      {
        id: 'examples',
        title: 'Examples',
        content: `
### A list and a row of chips

The vertical list fades at its top and bottom, while the horizontal chips fade at their sides. Each fade appears as content moves under that edge and disappears when the scroll reaches the end, keeping the last item visible.

The sheet in [Drag](/docs/fluid-kit/drag/#examples) uses the same fade on the list below its title.
`,
        examples: [
          example('blur-edge', 'A list and a row of chips', 'fluid-edge', 'list-and-chips'),
          example(undefined, 'Under a sheet title', 'fluid-drag', 'a-sheet-with-a-list-inside'),
        ],
      },
      {
        id: 'options',
        title: 'Options',
        content: `
| Field | Description |
| --- | --- |
| \`edge.start\` | Fade length at the start of the selected axis; zero disables this side |
| \`edge.end\` | Fade length at the end of the selected axis; zero disables this side |
| \`edge.strength\` | Maximum transparency at the edge; \`1\` fades fully and \`0.5\` fades halfway |
| \`horizontal\` | Selects horizontal scrolling; otherwise the edge applies vertically |

\`Edge.h\` provides the \`FOCAL_FLUID_EDGE_DEFAULT\` initializer, which sets both lengths to 28 pixels and strength to 1. For a chat that grows upward, for example:

\`\`\`c
style.edge = (struct Focal_ScrollEdge){.start = 48, .end = 0, .strength = 1};
\`\`\`
`,
      },
      {
        id: 'how',
        title: 'How it works',
        content: `
Focal's scroll view updates the fade from the same offset it uses for panning and momentum. The renderer reduces content opacity toward the edge, so the photo or glass behind the list shows through. A view with nothing to scroll has no fade. Scroll indicators and fixed controls keep their usual opacity.
`,
      },
      {
        id: 'support',
        title: 'Focal support',
        content: 'Scroll Edge uses the same Focal rendering path on camera and in the SDK preview.',
      },
      {
        id: 'limitations',
        title: 'Limitations',
        content:
          'Each image, line of text, and shape fades separately. Overlapping draws can appear more opaque than a single composited mask. Custom GL drawers keep their own opacity.',
      },
    ],
    api: [{ name: 'Edge', component: 'fluid-edge' }],
  },
  {
    slug: 'motion',
    title: 'Motion',
    sections: [
      {
        id: 'start',
        title: 'Get started',
        content: `
Include \`Motion.h\` for motion and transition values and \`Spring.h\` for spring configuration. The examples show how springs settle and how they compare with a sampled CSS easing.
`,
      },
      {
        id: 'springs',
        title: 'Springs',
        content: `
\`Focal_FluidSpring_named\` provides these presets. \`Focal_FluidSpring_tuned\` adjusts the duration in seconds and adds to the preset's bounce, clamped to 0 through 0.99.

| Preset | Duration | Bounce | Use |
| --- | --- | --- | --- |
| \`FOCAL_FLUID_SPRING_SMOOTH\` | 0.30 s | 0 | Fades and color changes |
| \`FOCAL_FLUID_SPRING_SNAPPY\` | 0.26 s | 0.15 | List reordering and resizing |
| \`FOCAL_FLUID_SPRING_BOUNCY\` | 0.36 s | 0.30 | Toggles and appearing elements |
| \`FOCAL_FLUID_SPRING_INTERACTIVE\` | 0.15 s | 0.14 | Following a finger |

\`Focal_FluidMotion\` animates one to eight values and carries velocity through changes of target. Supply a shared spring or a spring per channel in \`Focal_FluidSpringSet\`. Call \`Focal_FluidMotion_advance\` with each frame time while it returns nonzero.

Use \`to\` to start moving toward a target and \`retarget\` to update the target while moving. \`setVelocity\` sets a channel's velocity. \`jump\` applies a value immediately and \`stop\` cancels the motion. \`setPrecision\` sets each channel's threshold for coming to rest.
`,
        examples: [
          example(undefined, 'Spring curves', 'fluid-motion', 'springs-settling-on-their-targets'),
          example(
            'motion-curve',
            'Spring and sampled easing',
            'fluid-motion',
            'spring-and-sampled-easing',
          ),
        ],
      },
      {
        id: 'transitions',
        title: 'Transitions',
        content: `
\`Focal_FluidTransition\` describes an element as it enters or leaves. It carries opacity, scale, blur, and x/y translation, with a flag for each supplied field. Pass the values explicitly in C. Upstream's defaults are available as constants in \`Motion.h\`.

| Constructor | Transition |
| --- | --- |
| \`Focal_FluidTransition_opacity()\` | Fade from or to zero opacity |
| \`Focal_FluidTransition_scale(0.96f)\` | Fade and scale |
| \`Focal_FluidTransition_blurReplace(8.0f, 0.9f)\` | Fade, blur, and scale |
| \`Focal_FluidTransition_move(0, 12)\` | Fade and move by 12 pixels along y |
`,
      },
      {
        id: 'css',
        title: 'CSS',
        content: `
The sampled easing in the comparison uses upstream's CSS curve. See the upstream guide for \`springCss()\`, easing variables, and \`fk-transition\` classes. [Upstream Motion guide](https://fluidkit.mogilnikov.dev/docs/motion/)
`,
      },
      {
        id: 'support',
        title: 'Focal support',
        content: `
The spring solver, motion animator, and transition constructors run in both the SDK previews and the camera UI. Components advance animations in the toolkit's motion phase and apply values to their own layers.
`,
      },
      {
        id: 'limitations',
        title: 'Limitations',
        content: `
The CSS helpers and browser enter/exit lifecycle belong to upstream's web API. Focal callers manage their own motion and transition state.
`,
      },
    ],
    api: [{ name: 'Motion and springs', component: 'fluid-motion' }],
  },
  {
    slug: 'text',
    title: 'Text',
    sections: [
      {
        id: 'start',
        title: 'Get started',
        content: `
Fluid Kit's web examples use [torph](https://github.com/lochie/torph) by Lochie Axon. The Focal examples use an animated label driven by Fluid Kit's spring.

Include \`Text.h\` and declare \`FOCAL_FLUID_TEXT\`:

\`\`\`c
#include "Text.h"

FOCAL_FLUID_TEXT(FOCAL_ID("label"), .text = "Following", .size = 16,
    .color = {24, 26, 30, 255});
\`\`\`

Keep the label ID stable and pass the new text on the next layout. Shared characters slide to their new positions. Set \`roll_digits\` to roll the digits of the last number in the label up or down as its value changes. Set \`instant\` for reduced motion.
`,
      },
      {
        id: 'examples',
        title: 'Examples',
        examples: [
          example(undefined, 'On glass', 'fluid-text', 'on-glass'),
          example(undefined, 'Tabs with counts', 'fluid-text', 'tabs-with-counts'),
          example(undefined, 'A total', 'fluid-text', 'a-total'),
        ],
      },
      {
        id: 'kit',
        title: 'With the kit',
        content: `
### Glass

Place the animated label inside a fit-sized [Glass pane](/docs/fluid-kit/blur/#start). The pane follows the label's width each frame, including its press effects.

### Indicator

Set \`animate_labels\` on the [Indicator](/docs/fluid-kit/indicator/) to animate label changes. A resting thumb follows its tab as the label widens or narrows. A moving thumb aims at the current tab bounds.

### Morph

Use a stable label ID inside the content of a [Morph](/docs/fluid-kit/morph/) state. Give each state enough room for its label as it changes.
`,
      },
      {
        id: 'notes',
        title: 'Notes',
        content: `
- Text animates single-line UTF-8 labels up to 32 code points. Longer labels display immediately.
- Torph supports [caret-aware updates for editable fields](https://github.com/lochie/torph#editable-fields). The Focal examples use display labels.
`,
      },
    ],
    api: [{ name: 'Text', component: 'fluid-text' }],
  },
  {
    slug: 'core',
    title: 'Core',
    sections: [
      {
        id: 'packages',
        title: 'Packages',
        content:
          "Add `focal/fluid-kit` to the mod or shared library's `libs` list and include `FluidKit.h` for the public API. Include individual headers, such as `Spring.h` and `Motion.h`, when you only need the core library.",
      },
      {
        id: 'spring',
        title: 'Spring',
        content: `
\`Focal_FluidMotion\` is the Focal version of \`SpringAnimator\`. It animates up to eight values and carries velocity through a reversal. Duration is in seconds. Bounce controls overshoot, and \`settle\` sets the bounce after the first turn.

\`\`\`c
struct Focal_FluidMotion motion;
const float start[] = {100.0f, 12.0f};
const float opened[] = {240.0f, 24.0f};
const struct Focal_FluidSpringSet springs = {
    .shared = {.duration = 0.4f, .bounce = 0.2f, .settle = 0.2f},
};
Focal_FluidMotion_init(&motion, start, 2, &springs, 0.1f, 0, 0, 0);
Focal_FluidMotion_to(&motion, opened, 0, now_ms);
\`\`\`

Store \`motion\` in the caller's state. Call \`Focal_FluidMotion_advance\` with the current frame time until it returns zero. \`Focal_FluidMotion_to\` starts another flight, \`Focal_FluidMotion_retarget\` moves the goal during a flight, and \`Focal_FluidMotion_jump\` sets positions immediately.

See [Motion](/docs/fluid-kit/motion/#springs) for the named presets.
`,
      },
      {
        id: 'box',
        title: 'Boxes',
        content:
          'Use `Focal_Layer_bounds` for the placed box and `Focal_FluidRadii_fit` to fit the four corner radii to its width and height. The radii are ordered clockwise from the top left. If any side is too short for its two radii, the fitting function shrinks all four by the same factor.',
      },
      {
        id: 'clicks',
        title: 'Clicks and selection',
        content:
          'Attach tap and pan recognizers with `Focal_Gesture_attach`. The gesture arena resolves which recognizer owns the touch. A pan that wins consumes the gesture so releasing over a button does not also trigger its tap.',
      },
      {
        id: 'contract',
        title: 'Contract',
        content:
          'The core spring, box, and Blob functions operate on caller-owned values. Components marshal layer bounds and gesture events into those values, then apply the results to layout and rendering. The public props and callbacks connect components to their callers.',
      },
    ],
    api: [
      {
        name: 'Spring solver',
        component: 'fluid-spring',
      },
      {
        name: 'Motion animator',
        component: 'fluid-motion',
      },
      {
        name: 'Boxes and radii',
        component: 'fluid-box',
      },
      {
        name: 'Blob geometry',
        component: 'fluid-blob',
      },
    ],
  },
];

export const fluidKitPagePath = (slug: string) => fluidKitRoot + slug + '/';

export const fluidKitPageAt = (path: string) =>
  fluidKitPages.find((page) => fluidKitPagePath(page.slug) === path);
