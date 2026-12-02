import type { PreviewSourceTab } from './FocalUIPreview';
import { fluidKitExampleSources, fluidKitGuideCopy } from './fluid-kit-guide-copy.generated.ts';

import { fluidKitRoot } from './sdk-routes.ts';
export { fluidKitRoot } from './sdk-routes.ts';
export const fluidKitPlayground = fluidKitRoot + 'playground/';
export const fluidKitUpstream = 'https://fluidkit.mogilnikov.dev';

type Example = {
  sourceTabs?: readonly PreviewSourceTab[];
  caseId: string | undefined;
  title: string;
  component: string;
  preview: string;
  playgroundPreview?: string;
};

type Section = {
  id: string;
  title: string;
  upstreamContent?: string;
  content?: string;
  examples?: readonly Example[];
  tiles?: boolean;
};

type Page = {
  slug: string;
  title: string;
  intro?: string;
  sections: readonly Section[];
  api: readonly { name: string; component: string }[];
};

const example = (
  caseId: string | undefined,
  title: string,
  component: string,
  preview: string,
  sourceTabs?: readonly PreviewSourceTab[],
  playgroundPreview?: string,
): Example => ({
  caseId,
  sourceTabs,
  playgroundPreview,
  title,
  component,
  preview,
});

const authoredFluidKitPages: readonly Page[] = [
  {
    slug: 'blur',
    title: 'Liquid Blur',
    sections: [
      {
        id: 'start',
        title: 'Get started',
        content: `
Add \`focal/fluid-kit\` to your library dependencies. Include \`focal_ui.h\` for keyed components and \`Glass.h\` for the material. Declare the contents inside \`FOCAL_FLUID_GLASS\`. Put the artwork in an earlier sibling layer so it shows through.

\`\`\`c
#include "focal_ui.h"
#include "Glass.h"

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
The Focal port is a C library. Add \`focal/fluid-kit\` to the library's \`libs\` list. Include \`focal_ui.h\` and \`Glass.h\` to declare glass components. Include \`FluidKit.h\` for the combined public API, or use the individual headers when a component only needs part of the library. The glass pane and group are declared with \`FOCAL_FLUID_GLASS\` and \`FOCAL_FLUID_GLASS_GROUP\`; neither needs a separate runtime installer.

The upstream web package has optional press and group scripts. Focal handles those behaviors through its component, input, and render lifecycle, so the web package entries and install calls do not apply here.
`,
      },
      {
        id: 'classes',
        title: 'Classes',
        tiles: true,
        content: `
Declare a pane with \`FOCAL_FLUID_GLASS\`. Place \`FOCAL_FLUID_GLASS_LABEL\` inside it for centered text. Choose the appearance and press behavior in \`struct Focal_FluidGlassVariants\`. Enable several fields in the same initializer to combine effects.

### A lens while held

Animate \`variants.lens\` from 0 to 1 to remove the blur. Animate \`variants.transparency\` at the same time and set \`variants.opaque\` at the solid endpoint. Hold or drag a [switch thumb](/docs/fluid-kit/drag/#drag-switch) to see it grow and become clear. Reduced transparency and increased contrast keep the thumb solid.
`,
        examples: [
          ['FOCAL_FLUID_GLASS', 'lb'],
          ['.variants.clear', 'lb-clear'],
          ['.variants.tint', 'lb-tinted'],
          ['.variants.lens', 'lb-lens'],
          ['.variants.highlight', 'lb-highlight'],
          ['.variants.swell', 'lb-swell'],
          ['.variants.stretch', 'lb-stretch'],
          ['.variants.interactive', 'lb-interactive'],
        ].map(([field, preview]) => example(undefined, field, 'fluid-glass', preview)),
      },
      {
        id: 'layers',
        title: 'Layers',
        content:
          'In the SDK preview, Glass blurs and saturates the scene already drawn behind it, then paints the tint, volume shading, rims, and edge. A fixed pane declared after `Focal_ScrollView_endContent()` filters the rows moving beneath it. Wrap the pane in `FOCAL_DROP_SHADOW` to add a drop shadow.',
        examples: [
          example(
            'blur-variants',
            'Clear, tinted, interactive',
            'fluid-glass',
            'clear-tinted-interactive',
          ),
          example('blur-lens', 'Lens', 'fluid-glass', 'lens-transition'),
          example(
            'blur-scroll',
            'Glass over scrolling content',
            'fluid-glass',
            'glass-over-scrolling-content',
          ),
          example('blur-clipped', 'Under a rounded clip', 'fluid-glass', 'under-a-rounded-clip'),
          example(undefined, 'Backdrop and quality', 'fluid-glass', 'tinted-clear-and-plain-glass'),
        ],
      },
      {
        id: 'customize',
        title: 'Customize',
        content: `
Pass these fields to \`FOCAL_FLUID_GLASS\`. The label inherits the text palette of its enclosing pane.

| C field | Behavior |
| --- | --- |
| \`.variants.transparency\` | Defaults to 0.5. Increase toward 1 for clearer glass. Use \`.variants.opaque = 1\` for the solid endpoint. |
| \`.variants.depth\` | Defaults to 0.5. Increase toward 1 for stronger volume and rims. Use \`.variants.flat = 1\` for the flat endpoint. |
| \`.variants.lens\` | Ranges from 0 for the normal material blur to 1 for a clear lens. |
| \`.variants.tint_color\` | Supplies a \`Clay_Color\` when \`.variants.tint = 1\`. |
| \`.variants.highlight_size\` | Multiplies the press highlight radius. The default is 1. Set \`.variants.has_highlight_size = 1\` with a size of 0 to keep only the uniform wash. |
| \`.variants.stretch\` | Use \`FOCAL_FLUID_STRETCH_X\`, \`FOCAL_FLUID_STRETCH_Y\`, or \`FOCAL_FLUID_STRETCH_BOTH\` to select the drag axes. |
| \`.dark\` | Selects the dark palette when set to 1. |
| \`.radius\` | Zero uses the capsule shape. Set a radius in pixels, or set \`.has_corners = 1\` and supply four radii in \`.corners\`. |

\`\`\`c
FOCAL_FLUID_GLASS("select", .width = 176, .height = 48, .radius = 16,
    .variants = {.transparency = 0.8f, .depth = 0.3f,
                 .stretch = FOCAL_FLUID_STRETCH_X}) {
    FOCAL_FLUID_GLASS_LABEL(.label = "Select");
}
\`\`\`

The theme mask controls translucency (\`FOCAL_GLASS_TRANSLUCENCY\`), glint (\`FOCAL_GLASS_GLINT\`), volume shading (\`FOCAL_GLASS_VOLUME\`), and backdrop blur (\`FOCAL_GLASS_BACKDROP\`). For example, a blur switch can update one bit while preserving the other effects.

\`\`\`c
if (blur_enabled)
    theme.material.disabled_glass_effects &= ~FOCAL_GLASS_BACKDROP;
else
    theme.material.disabled_glass_effects |= FOCAL_GLASS_BACKDROP;
\`\`\`

Assign \`FOCAL_GLASS_EFFECTS\` to disable all four effects, or zero to restore all four. Apply the theme to the component tree with \`FOCAL_THEME(&theme)\`.
`,
      },
      {
        id: 'colors',
        title: 'Colors',
        content: `
Set \`.dark\` on the pane to choose the palette. Tinted panes (\`.variants.tint = 1\`) use the blue from \`Focal_FluidGlassVariants_defaults()\` and white text in either palette. Set \`.variants.tint_color\` to choose another fill. Set \`.label_color\` on \`FOCAL_FLUID_GLASS_LABEL\` when a custom fill needs a different text color.

For independent fill, shading, and rim colors, resolve a material and pass it to the pane. This warm-glass example keeps the fill opacity calculated for the selected palette.

\`\`\`c
struct Focal_FluidGlassLook warm;
Focal_FluidGlassVariants_resolve(NULL, dark, &warm);
warm.fill = (Clay_Color){255, 224, 138, warm.fill.a};
warm.shade_color = (Clay_Color){90, 42, 0, 255};
warm.shine_color = (Clay_Color){255, 244, 192, 255};

FOCAL_FLUID_GLASS("warm", .width = 176, .height = 48,
    .dark = dark, .resolved_look = &warm) {
    FOCAL_FLUID_GLASS_LABEL(.label = "Select", .label_color = {23, 23, 23, 255});
}
\`\`\`
`,
      },
      {
        id: 'theming',
        title: 'Theming',
        content:
          'Use `FOCAL_THEME(theme)` to scope the theme to a component tree. Set `dark` on its glass panes and groups to choose their palette. Untinted labels use black in the light palette and white in the dark palette. Call `Focal_Material_setGlassQuality` on the theme’s material. The value ranges from 0 to 1 and defaults to 1. Lower quality uses fewer blur samples and shading bands. Motion, geometry, and the effect switches are independent of this setting.',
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
        content: `
**Reduced transparency.** Panes and merged groups become opaque and stop filtering their backdrop when the browser reports this preference.

**Increased contrast.** Panes and groups become opaque and draw a stronger edge.

**Forced colors.** Panes drop their fill, blur, shading, and shadow. Labels and the single outline around each merged group use the browser’s system text color.

**Reduced motion.** Glass keeps its press highlight and stops swelling and stretching. Morph switches states immediately. You can also set \`reduced_motion\` on a pane or \`immediate\` on Morph directly.

**Keyboard.** Focus a glass control and hold Enter or Space to light its center. Release that key, or leave the preview window, to end the press. Glass with swell enabled also grows while the key is down.

**Solid material.** Scope a persistent theme with \`FOCAL_THEME\` and set \`FOCAL_GLASS_TRANSLUCENCY | FOCAL_GLASS_BACKDROP\` in that theme’s \`disabled_glass_effects\` mask. Every pane and group inside that theme uses the solid material.
`,
      },
      {
        id: 'press',
        title: 'Press effects',
        content:
          'Set `variants.interactive` to enable highlight, swell, and stretch together. Use `highlight`, `swell`, and `stretch` to enable them individually. Set `stretch` to `FOCAL_FLUID_STRETCH_X` or `FOCAL_FLUID_STRETCH_Y` to constrain it to one axis. Set `variants.swell_scale` to choose the held scale at button size (default 1.1). Set `variants.stretch_strength` to choose how far the glass follows a drag (default 2). The slider thumb uses 0.5 along the x axis. Set `variants.has_stretch_strength = 1` with a strength of zero to turn off the pull while keeping the other press effects.',
      },
      {
        id: 'groups',
        title: 'Glass groups',
        content:
          'Glass Group shares one backdrop filter, fill, and rim across the merged outline. Set `.merge` on `FOCAL_FLUID_GLASS_GROUP` to choose when nearby panes join. The default distance is `FOCAL_FLUID_GROUP_MERGE` (18 pixels). Set `no_merge` for zero merge distance. In the playground examples, drag either drop or stretch a toolbar pane, then release to see it spring back. The animated Drops tile runs on its own when reduced motion is off.',
        examples: [
          example('blur-dock', 'Group: split and dock', 'fluid-glass', 'group-split-and-dock'),
          example('blur-stretch', 'Group: stretch', 'fluid-glass', 'group-stretch'),
          example('blur-drops', 'Group: drops', 'fluid-glass', 'drag-the-drops'),
          example(undefined, 'Pull it', 'fluid-glass', 'pull-it'),
          example(undefined, 'Drops', 'fluid-glass', 'drops'),
          example(
            undefined,
            'Group effects and quality',
            'fluid-glass',
            'two-children-sharing-one-surface',
          ),
        ],
      },
      {
        id: 'edges',
        title: 'Scroll edges',
        content:
          'Set `edge` on `Focal_ScrollViewStyle` to fade the contents at the scroll view boundaries; set `horizontal` for the x axis. `FOCAL_FLUID_EDGE_DEFAULT` supplies the default distances and strength. The fade belongs to the scrolling view and does not require a glass pane. See [Scroll Edge](/docs/fluid-kit/edge/).',
        examples: [example('blur-edge', 'Scroll edges', 'fluid-edge', 'scroll-edges')],
      },
      {
        id: 'components',
        title: 'Components',
        content:
          'Use `FOCAL_FLUID_GLASS(name, ...)` for a pane and put its content between the macro declaration and its closing brace. `FOCAL_FLUID_GLASS_LABEL` draws centered text inside the pane. Wrap neighboring panes in `FOCAL_FLUID_GLASS_GROUP` to draw their merged fill and outline together; set `merge`, `transparency`, and `depth` on the group. These are Focal C declarations rather than web `Glass` components or hooks. See the [`Glass.h` API](/docs/fluid-kit/api/fluid-glass/#api).',
      },
      {
        id: 'api',
        title: 'API',
        content:
          'Use the pane and group declarations for layout and interaction. Use `Focal_FluidGlassVariants_resolve` for the calibrated material values, and `Focal_FluidBlobBuild` when you need the merged geometry by itself.',
      },
      {
        id: 'support',
        title: 'Browser support',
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
Position the states in a common footprint. Give each state explicit dimensions or set an axis to zero to fit its content. Include \`Morph.h\` and draw the contents of each state in \`draw_state\`. The caller keeps the selected state and updates it when a trigger calls \`on_request\`.

\`\`\`c
static const struct Focal_FluidMorphState states[] = {
    {.box = {0, 0, 88, 44}, .radius = 22, .glass = 1, .next = 1},
    {.box = {0, 0, 280, 220}, .radius = 28, .glass = 1, .next = 0},
};

FOCAL_FLUID_MORPH("details", .width = 280, .height = 220,
    .states = states, .state_count = 2, .state = view->selected,
    .draw_state = draw_details, .on_request = select_details, .context = view);
\`\`\`

Update the selected state in \`select_details\` and request a layout with \`Focal_relayout\`. A tap or Activate uses the current state's \`next\` value. Back uses \`back_state\`, which defaults to the first state.
`,
      },
      {
        id: 'examples',
        title: 'Examples',
        content:
          'The moving shape takes on the surfaces of its two endpoints. Tap Share to open and choose a menu row to close.',
        examples: [
          example(
            undefined,
            'Plain Focal surface',
            'fluid-morph',
            'a-button-unfolding-into-a-panel',
            fluidKitExampleSources.morph.plain,
          ),
          example(
            undefined,
            'From solid to glass',
            'fluid-morph',
            'a-solid-pill-opening-into-glass',
            fluidKitExampleSources.morph.glassify,
          ),
          example(
            undefined,
            'Share from a glass toolbar',
            'fluid-morph',
            'share-from-a-glass-toolbar',
            fluidKitExampleSources.morph.group,
          ),
          example('morph-corner', 'Corner menu', 'fluid-morph', 'corner-menu'),
          example('morph-upward', 'Upward', 'fluid-morph', 'upward'),
          example('morph-field', 'Into a field', 'fluid-morph', 'into-a-field'),
          example('morph-group', 'In a group', 'fluid-morph', 'a-menu-melting-out-of-the-dock'),
          example(
            'morph-over-group',
            'Over the group',
            'fluid-morph',
            'a-glass-toolbar-button-opening-its-menu',
          ),
          example('morph-squircle', 'Squircles', 'fluid-morph', 'squircles'),
          example('morph-far', 'Far', 'fluid-morph', 'far'),
          example('morph-edges', 'Edges', 'fluid-morph', 'edges'),
        ],
      },
      {
        id: 'match',
        title: 'Shared elements',
        content: `
Give the same match index to the element on each end. For a measured match, leave its \`boxes\` field empty and register the element’s dedicated layer with \`Focal_FluidMorph_markMatch\` in \`draw_state\`. Morph reads the placed layer in state coordinates and keeps the original in the layout while \`draw_match\` draws the moving copy.

\`\`\`c
static void draw_state(void *context, int state, struct Focal_FluidMorphSlots *slots)
{
    const Clay_ElementId icon = FOCAL_ID("icon");
    FOCAL_LAYER(icon, .layout = {
        .sizing = {CLAY_SIZING_FIXED(20), CLAY_SIZING_FIXED(20)},
    }) {
        draw_icon(context, state);
    }
    Focal_FluidMorph_markMatch(slots, 0, icon);
}
\`\`\`

In the Sort menu, the icon moves into the heading and the selected label moves into its row. Pick another order to see its label travel back into the pill. In Corner menu, the plus travels into New Tab. In Upward, the play icon travels into the transport controls and becomes Pause.
`,
        examples: [
          example(
            'morph-capsule',
            'Capsule with a label',
            'fluid-morph',
            'a-sort-pill-moving-into-its-menu',
            fluidKitExampleSources.morph.match,
            'sort-menu',
          ),
        ],
      },
      {
        id: 'states',
        title: 'More than two states',
        content:
          'Any state can open any other. The tabs jump directly between Button, Bar, and Card. Play is shared across all three states. The artwork and title are shared between the bar and card.',
        examples: [example(undefined, 'Player', 'fluid-morph', 'a-player-in-three-states', fluidKitExampleSources.morph.steps)],
      },
      {
        id: 'options',
        title: 'Options',
        content: `
| Field | Description |
| --- | --- |
| \`states\`, \`state_count\`, \`state\` | Stable list of state positions and sizes and the selected index. A zero width or height fits that axis to content. |
| \`radius\`, \`has_corners\`, \`corners\` | Use a uniform state radius, or enable four independent radii ordered clockwise from the top left. |
| \`has_corner_shape\`, \`corner_shape\` | Set a superellipse exponent where the renderer supports shaped clips. Use 1 for a round corner and 2 for a squircle. |
| \`glass\`, \`variants\` | Use Glass for a state and set its material. During a two-state flight that keeps the same glass, the fill and backdrop stay with the moving surface. |
| \`width\`, \`height\` | The footprint shared by all state boxes. |
| \`grow\`, \`shrink\` | Spring overrides. Leave a channel's duration at zero to use the default. |
| \`on_start\`, \`on_progress\`, \`on_rest\` | Observe departures, each frame, and arrival. |
| \`immediate\` | Place the selected state without animation. |
| \`context\` | Caller-owned data shared by callbacks. |

Both directions use springs for center X, center Y, width, height, and progress. Progress drives corners and the content crossfade. Use \`on_progress\` to move other elements with the shape. The source index is −1 after a redirect to a third state.
`,
      },
      {
        id: 'api',
        title: 'API',
        content:
          'Declare the keyed component with the desired `state` each pass. Change a box or resize fitted content to update the destination during flight. Supply a longer state list to add a destination. When removing a state, switch away first and preserve the indices of states still in use. Focal stops the animation when the component leaves the layout.',
      },
      {
        id: 'parts',
        title: 'Parts',
        content: `
| Upstream part | Focal equivalent |
| --- | --- |
| \`Morph.Root\` | \`FOCAL_FLUID_MORPH\` |
| \`Morph.State\` | \`Focal_FluidMorphState\` and \`draw_state\` |
| \`Morph.Trigger\` | A state's \`next\` and \`on_request\`, or a control that updates the selected index |
| \`Morph.Match\` | A \`Focal_FluidMorphMatch\` entry, \`Focal_FluidMorph_markMatch\`, and \`draw_match\` |
`,
      },
      {
        id: 'composition',
        title: 'Composition',
        content:
          'Use ordinary Focal layers and controls in `draw_state`. Content must participate in normal layout along an axis it sizes. Morph measures a fitted destination before it becomes visible. Put side effects in the lifecycle callbacks. The drawing context passed to `draw_state` accepts measured matches. For explicit placement, give the match one box per state and declare its content in `draw_match`. That callback receives the endpoint layout, which Morph scales as it travels. A zero-size explicit box omits the part.',
      },
      {
        id: 'hook',
        title: 'The hook',
        content:
          'For a custom component, `MorphMotion.h` exposes `Focal_FluidMorphTarget`, `Focal_FluidMorphSprings`, `Focal_FluidMorphParts`, and `Focal_FluidMorphRadii`. Drive center, size, and progress with `Focal_FluidMotion` and apply the returned part boxes, opacities, and corner radii in your renderer.',
      },
      {
        id: 'layout',
        title: 'How it works',
        content: `
**Shape.** The shape animates from its current center and size and carries its velocity into a redirect. When shrinking from rest, the shape holds for 12% of the width spring’s duration while the contents start to fade. The default hold is 28.8 ms.

**Contents.** The smaller state’s content stays at its own position. The larger state’s content rides the center of the shape, fading and scaling as it appears or leaves. In the SDK previews, it also blurs as it leaves and sharpens as it arrives. The shape clips both.

**Surface.** The two fills blend over the first 60% of travel from the smaller state. Each corner follows eased progress between its fitted endpoint radii. The moving box scales all four radii proportionally when a side becomes too short. In the Squircles example, the same progress drives the corner shape and clips the moving glass and its contents together.

**Shared elements.** The shape’s current width and height drive each matched element’s location and size. The new copy begins to come in while the old one is still visible, then the old copy fades over it.
`,
      },
      {
        id: 'top-layer',
        title: 'Dialogs and popovers',
        content:
          'Place the footprint in the overlay that owns the dialog or popover. Keep the overlay mounted while the shape returns to its trigger. Use `on_rest` to dismiss it when the morph reaches the trigger, and restore focus through the overlay’s normal focus handling. In Into a field, `on_rest` gives focus to the browser’s Search field after it expands. Enter or Escape closes it.',
      },
      {
        id: 'glass',
        title: 'With Liquid Blur',
        content:
          'Set `glass` on a state to use a Liquid Blur surface. Far carries clear glass across the stage. Edges keeps the regular material on the Details panel and the tinted material on Filters. A state’s fill can also coat the glass and fade as it grows. For a menu that opens beside the dock, put the Morph and dock panes in the same Glass Group. The menu shares the dock’s backdrop as it melts out. For an overlapping menu, put the Morph above the group so it blurs the dock beneath it. The pane left behind scales away during the first 35% of the transition.',
      },
      {
        id: 'support',
        title: 'Browser support',
        content:
          'The examples run the Focal component in WebAssembly. The geometry, springs, content, and triggers use the same Focal APIs available on camera.',
      },
      {
        id: 'limitations',
        title: 'Limitations',
        content:
          'State positions and explicit boxes use local Focal coordinates. Morph measures the first eight match indices when their boxes are omitted. Shaped clips run in the SDK previews. Crossfading different glass variants, camera shaped clips, camera foreground blur, and automatic glass group placement remain open.',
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
          example(
            'indicator-menu',
            'Menu: separator and disabled',
            'fluid-indicator',
            'a-menu-with-a-moving-highlight',
            fluidKitExampleSources.indicator.menu,
          ),
          example(
            'indicator-tabs',
            'Tabs',
            'fluid-indicator',
            'segmented-tabs-with-a-moving-thumb',
            fluidKitExampleSources.indicator.tabs,
          ),
          example('indicator-grow', 'A tab that grows', 'fluid-indicator', 'a-tab-that-grows'),
          example(
            'indicator-scaled',
            'In a scaled container',
            'fluid-indicator',
            'in-a-scaled-container',
          ),
          example('indicator-sweep', 'Swept past', 'fluid-indicator', 'swept-past'),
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
| \`draw_item\`, \`contiguous_items\` | Draw custom content in each cell's label layer, or remove the default gap. For custom horizontal cells set each item's \`width\`. |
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
        title: 'Browser support',
        content: `
The live examples run the Focal component in WebAssembly. The component uses the same Focal gesture and focus APIs on camera. In the SDK, the thumb blurs with its speed as it moves between rows. Reduced motion places it directly on the target.
`,
      },
      {
        id: 'limitations',
        title: 'Limitations',
        content: `
The camera renderer draws the moving thumb without foreground blur. Use the standard spring settings for the position, size, and presence.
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
Drag moves a sheet along one or both axes. It follows the pointer, stretches past its bounds, and springs toward a snap point on release. Grabbing a moving sheet interrupts its spring.

Include \`Drag.h\` and declare \`FOCAL_FLUID_DRAG\` in your Focal layout. Snap offsets are measured in pixels from the sheet's laid-out position. \`initial\` selects the starting index.

\`\`\`c
static const int snaps[] = {0, 120, 260};

FOCAL_FLUID_DRAG("sheet", .snaps = snaps, .snap_count = 3, .initial = 1,
    .axis = FOCAL_FLUID_DRAG_VERTICAL,
    .width = 300, .height = 280, .radius = 26,
    .title = "Nearby", .sheet = {236, 238, 244, 255},
    .text = {22, 24, 28, 255});
\`\`\`
`,
      },
      {
        id: 'examples',
        title: 'Examples',
        content:
          'The switch and slider examples use `variants.lens` and `variants.transparency` to clear the thumb while held. Set `variants.stretch = FOCAL_FLUID_STRETCH_X` to keep the stretch along the track.',
        examples: [
          example('drag-snap', 'Snap points', 'fluid-drag', 'card-on-a-three-stop-rail'),
          example('drag-bounds', 'Bounds and rubber', 'fluid-drag', 'ball-in-a-frame'),
          example('drag-switch', 'Switch', 'fluid-drag', 'wi-fi-switch'),
          example('drag-sheet', 'Sheet with a list', 'fluid-drag', 'a-sheet-with-a-list-inside'),
          example('drag-nested', 'Nested handles', 'fluid-drag', 'slider-inside-a-draggable-card'),
          example(undefined, 'Swipe actions', 'fluid-drag', 'mail-actions-revealed-by-a-swipe', fluidKitExampleSources.drag.swipe),
          example(undefined, 'Switches', 'fluid-drag', 'switches-that-follow-the-finger', fluidKitExampleSources.drag.switch),
          example(undefined, 'A slider', 'fluid-drag', 'sliders-with-glass-thumbs', fluidKitExampleSources.drag.slider),
          example(
            undefined,
            'Picture in picture',
            'fluid-drag',
            'picture-in-picture-that-snaps-to-corners',
            fluidKitExampleSources.drag.pip,
          ),
          example(
            undefined,
            'A sheet between snap points',
            'fluid-drag',
            'a-sheet-dragged-between-its-snap-points',
            fluidKitExampleSources.drag.sheet,
          ),
          example(undefined, 'Drag by the handle', 'fluid-drag', 'a-card-dragged-by-its-grabber'),
        ],
      },
      {
        id: 'snapping',
        title: 'Snapping',
        content: `
Drag projects the release position using scroll deceleration (\`0.998\` per millisecond), then picks the nearest snap. A slow drag settles nearby and a flick can skip stops. With no snaps, the projected position is clamped to the bounds.

The default settling spring starts at the release velocity and has a 0.4-second duration with zero bounce. Rubber-band resistance defaults to \`0.55\`. Set \`physics.rubberband\` to zero to stop at the edges. Set \`physics.deceleration\` to zero to settle where the pointer releases, as the sliders do.
`,
      },
      {
        id: 'options',
        title: 'Options',
        content: `
| Field | Description |
| --- | --- |
| \`axis\` | Horizontal, vertical, or both (the default). |
| \`snaps\`, \`points\`, \`snap_count\`, \`initial\` | Pixel offsets on one axis or two-axis points, their count, and the starting index. \`points\` takes precedence. The starting index defaults to zero. |
| \`bounds\` | Per-axis low and high offsets. Equal endpoints use the extent of the snap points on that axis. |
| \`physics\` | Override the settling spring, rubber band, and deceleration. Leave the pointer null to use the defaults. |
| \`has_follow\`, \`follow\` | Let the sheet trail the pointer on a follow spring. |
| \`disabled\` | Prevent dragging. If a drag is underway and has snaps, settle to the nearest one. |
| \`width\`, \`height\`, \`radius\`, \`title\` | Sheet size, corner radius, and label. Set \`sheet\`, \`text\`, and \`grabber\` for colors. |
| \`handle_height\` | Grabber height for a standalone sheet. Zero allows dragging from anywhere on the sheet. |
| \`scroll_id\` | ID of a Focal scroll view inside the moving layer. The sheet and the scroll view share one pan along their axis. |
| \`on_start\`, \`on_move\` | Report a drag starting or a moving sheet being caught, and report offset (pixels) and velocity (pixels per second) as the sheet moves. |
| \`on_end\`, \`on_snap\`, \`on_rest\` | Report the release target (−1 without snaps), a change in that target, and the end of settling. All callbacks receive \`context\`. |
`,
      },
      {
        id: 'api',
        title: 'API',
        content: `
\`Focal_FluidDrag_attach(subject, handle, props)\` returns the state for your moving layer. It holds \`offset\`, \`velocity\`, \`tracking\`, and the current or target \`snap\` (unsigned −1 for no snap). Call \`Focal_FluidDrag_to(state, index, instant)\` for a snap point or \`Focal_FluidDrag_at(state, point, instant)\` for an offset clamped to the bounds. A nonzero \`instant\` jumps to the target.

Pass updated points and bounds during layout. Idle subjects follow their current snap immediately, and settling subjects update the spring's target.
`,
      },
      {
        id: 'parts',
        title: 'Parts',
        content: `
\`FOCAL_FLUID_DRAG\` draws a clipped track and a moving sheet. With \`handle_height = 0\` the whole sheet is the handle. Set a height to draw a grabber strip. For a sheet with its own content and scrolling behavior, attach Drag to the composed subject layer.
`,
      },
      {
        id: 'composition',
        title: 'Composition',
        content: `
Use \`Focal_FluidDrag_attach\` to move an existing layer. The subject and handle can be the same layer, as in the mail rows and picture in picture, or separate layers, as in the switch and slider tracks. Use \`on_move\` to synchronize a fill with the offset and \`on_end\` to act on the chosen snap.
`,
      },
      {
        id: 'hook',
        title: 'The hook',
        content: `
Use the Drag attachment from your component's layout pass. The lower-level functions \`Focal_FluidDragSnap\`, \`Focal_FluidDragProject\`, and \`Focal_FluidDragBand\` expose the release and rubber-band calculations.
`,
      },
      {
        id: 'gesture',
        title: 'The gesture',
        content: `
A pan starts after 4 pixels of mouse or pen movement or 8 pixels on touch. A drag on one axis yields to a gesture that first moves farther along the other axis. Handle taps and keyboard actions in the enclosing control.
`,
      },
      {
        id: 'scroll',
        title: 'A list inside',
        content: `
Declare a \`FOCAL_SCROLL_VIEW\` inside the sheet and pass its ID as \`scroll_id\` to \`Focal_FluidDrag_attach\`. Set the scroll view and Drag to the same axis.

Start in the list and push up. The sheet opens to its first snap point, then the remaining movement scrolls the list. Pull back down. The list reaches its top first, then the sheet follows the same finger downward. The part moving at release gets the momentum. Drag the grabber to move the sheet directly. Try the [Nearby sheet](#drag-sheet).
`,
      },
      {
        id: 'glass',
        title: 'With Liquid Blur',
        content: `
Place [Liquid Blur](/docs/fluid-kit/blur/) inside the subject layer. The sliders use a frosted thumb at rest and clear its blur into a lens during the drag.
`,
      },
      {
        id: 'support',
        title: 'Browser support',
        content: `
The live previews run the Focal C component in WebAssembly using the same gesture and layer APIs as on camera.
`,
      },
      {
        id: 'limitations',
        title: 'Limitations',
        content: `
Release targeting checks up to eight snap points. Pair a scroll view with a horizontal or vertical drag for continuous handoff.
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
        id: 'start',
        title: 'Get started',
        content: `
Include \`Lift.h\` and declare \`FOCAL_FLUID_LIFT\` where the target belongs. Supply a draw callback and the actions for its menu.

\`\`\`c
static const struct Focal_FluidLiftAction actions[] = {
    {.label = "Copy"},
    {.label = "Share"},
    {.label = "Delete", .separator_before = 1, .destructive = 1},
};

FOCAL_FLUID_LIFT("photo", .width = 120, .height = 120,
    .actions = actions, .count = 3, .glass_menu = 1,
    .draw_target = draw_photo, .on_select = select_action, .context = photo);
\`\`\`

Hold the target and slide onto an action, or release on the target and tap an action afterward.
`,
      },
      {
        id: 'examples',
        title: 'Examples',
        examples: [
          example('lift-below', 'Menu below', 'fluid-lift', 'menu-below'),
          example('lift-above', 'Menu above', 'fluid-lift', 'menu-above'),
          example('lift-edges', 'At the edges', 'fluid-lift', 'at-the-edges'),
          example('lift-tall', 'Moved up for its menu', 'fluid-lift', 'moved-up-for-its-menu'),
          example('lift-message', 'A message', 'fluid-lift', 'a-message-lifted-with-reactions', fluidKitExampleSources.lift.message),
          example('lift-preview', 'A bigger preview', 'fluid-lift', 'a-bigger-preview'),
          example('lift-keys', 'From the keyboard', 'fluid-lift', 'from-the-keyboard'),
          example(
            'lift-page-scrolls',
            "The page scrolls while it's open",
            'fluid-lift',
            'the-page-scrolls-while-it-s-open',
          ),
          example('lift-live', 'A copy changes nothing', 'fluid-lift', 'a-copy-changes-nothing'),
          example('lift-one-at-a-time', 'One at a time', 'fluid-lift', 'one-at-a-time'),
          example(
            'lift-scrolled',
            'In a scrolled list',
            'fluid-lift',
            'a-row-lifted-from-a-scrolling-list',
          ),
          example(undefined, 'Photos', 'fluid-lift', 'photos-lifted-from-a-grid', fluidKitExampleSources.lift.photos),
          example(undefined, 'An app icon', 'fluid-lift', 'an-app-icon-opening-its-menu', fluidKitExampleSources.lift.icon),
        ],
      },
      {
        id: 'options',
        title: 'Options',
        content: `
| Field | Description |
| --- | --- |
| \`width\`, \`height\`, \`draw_target\` | Target size and Focal content callback. |
| \`preview_width\`, \`preview_height\`, \`draw_preview\` | Optional alternate content and its own dimensions. |
| \`actions\`, \`count\`, \`leading_actions\` | Actions with labels, separators, and disabled states. Leading actions share one row. |
| \`draw_action\` | Optional Focal content inside each action. It receives the index and whether the action is highlighted. |
| \`menu_width\`, \`row_height\`, \`radius\` | Menu width, action height, and target corner radius. |
| \`delay_ms\`, \`scale\`, \`spring\` | Default hold of 500 ms, scale of 1.04, and a 0.42-second spring with 0.18 bounce. |
| \`placement\` | Automatic, below, or above. Automatic prefers below and flips above when that side fits. |
| \`dim\`, \`card\`, \`menu\`, \`glass_menu\` | Scrim, target and matte menu colors, and the Liquid Blur menu variant. |
| \`blur\`, \`no_blur\` | Backdrop blur radius. The default is 12 px. Set \`no_blur\` to keep dimming alone. |
| \`on_open_change\`, \`on_open\`, \`on_close\` | Report a requested state change, when the overlay opens, and when the target is back in place. |
| \`on_highlight\`, \`on_select\` | Receive the highlighted action (−1 outside) and the chosen index. Return zero from \`on_select\` to keep the menu open. |
`,
      },
      {
        id: 'api',
        title: 'API',
        content:
          'Set `controlled` to own the open state. Declare `opened` on each layout pass and update it in `on_open_change`. With `immediate`, the change takes effect in the current pass.',
      },
      {
        id: 'parts',
        title: 'Parts',
        content:
          'The target stays in its original layout slot. Lift draws the copy or preview and menu above the page, with a scrim behind them. The action records define which rows can be chosen.',
      },
      {
        id: 'composition',
        title: 'Composition',
        content:
          'Declare Focal text, artwork, or other display layers in `draw_target`. Use `draw_preview` for content with a different size. Draw callbacks may be rendered in a separate overlay, so keep action state in the caller.',
      },
      {
        id: 'hook',
        title: 'The hook',
        content:
          '`Focal_FluidLiftPlace` calculates the menu and preview positions from the target and viewport. `Focal_FluidLiftSpring` returns the default motion values.',
      },
      {
        id: 'how',
        title: 'How it works',
        content: `
**The press.** Hold the target still to lift it, or use Activate with the target focused. A drag that starts before the hold completes lets the surrounding view scroll.

**A copy.** The target keeps its layout space. The overlay calls \`draw_target\` again, or uses \`draw_preview\` for different content or a larger preview.

**Modal layer.** While the overlay is open, taps outside it dismiss the menu. Press Back to close it and restore focus. The menu uses directional focus and Activate to choose an action.

**One finger.** Move the same contact over an enabled action and release to choose it. A stationary release leaves the menu open for a tap.

**Placement.** The menu uses available space below or above the target, stays inside a 12 px margin, and scrolls when its actions cannot all fit. Directional focus reveals actions outside the visible area.

**Animation.** The target rises as the page dims and blurs. The menu grows from the edge nearest the preview. The target returns on a 0.32-second spring with no bounce. Use \`immediate\` for reduced motion.
`,
      },
      {
        id: 'glass',
        title: 'With Liquid Blur',
        content:
          'Set `glass_menu` to use the Liquid Blur surface for the menu. The highlight follows touch, pointer hover, and directional focus. The scrim dims and filters the page behind the lifted target and menu. The same backdrop effect mask used by Glass also applies here.',
      },
      {
        id: 'support',
        title: 'Browser support',
        content:
          'The SDK previews run the Focal component in WebAssembly. The component uses native Focal long-press, layer, and focus APIs on camera.',
      },
      {
        id: 'limitations',
        title: 'Limitations',
        content:
          'The WebGL previews filter the rendered backdrop. The current camera renderer draws the dim scrim over live view.',
      },
    ],
    api: [{ name: 'Lift', component: 'fluid-lift' }],
  },
  {
    slug: 'layout',
    title: 'Layout',
    sections: [
      {
        id: 'start',
        title: 'Get started',
        content: `
Include \`Layout.h\` and pass the current list of \`Focal_FluidLayoutItem\` records to \`FOCAL_FLUID_LAYOUT\`. Give every item a stable, nonzero key. Declare the item's content in the \`draw\` callback.

\`\`\`c
static const struct Focal_FluidLayoutItem reminders[] = {
    {.key = 1}, {.key = 2}, {.key = 3},
};

FOCAL_FLUID_LAYOUT(.items = reminders, .count = 3,
    .width = 320, .row_height = 44, .gap = 6,
    .draw = draw_reminder, .context = reminders_state);
\`\`\`

When state changes, pass the new keys in the next layout pass. Give an item a \`height\` or set \`row_height\` for uniform rows. Leave both at zero to measure content that declares its own height, such as a section with wrapping text.
`,
      },
      {
        id: 'examples',
        title: 'Examples',
        examples: [
          example(
            'layout-list',
            'List: add, remove, shuffle',
            'fluid-layout',
            'add-remove-and-shuffle-reminders',
          ),
          example('layout-interrupt', 'Sent on mid-way', 'fluid-layout', 'sent-on-mid-way'),
          example(
            'layout-accordion',
            'Sections that open',
            'fluid-layout',
            'sections-opening-in-place',
            fluidKitExampleSources.layout.settings,
            'playground-accordion',
          ),
          example('layout-grid', 'Grid filtered', 'fluid-layout', 'grid-filtered'),
          example('layout-pill', 'A label that grows', 'fluid-layout', 'a-pill-that-changes-width'),
          example(
            'layout-scroll',
            'In a list that scrolls',
            'fluid-layout',
            'in-a-list-that-scrolls',
          ),
          example('layout-glass', 'Glass group', 'fluid-layout', 'glass-toolbar-in-layout'),
          example('layout-bench', 'Over five hundred rows', 'fluid-layout', 'layout-frame-timing'),
          example(undefined, 'Reminders', 'fluid-layout', 'list-rows-settling-into-place', fluidKitExampleSources.layout.list),
          example(undefined, 'Photos', 'fluid-layout', 'a-grid-filtered-by-color', fluidKitExampleSources.layout.grid),
        ],
      },
      {
        id: 'moving',
        title: 'How it moves',
        content: `
**From where it was drawn.** Layout matches old and new items by key. A second change carries the items’ current positions and velocities into their new targets.

**Positions, then sizes.** Width and height change through real layout. Fit-height content is measured at its target width and clipped to the animated box. In Settings, adding the description increases the section’s measured height. The later sections and the battery label follow it. Set \`instant_size\` to apply dimensions immediately while positions keep moving.

**In and out.** New items use the configured entry transition. A departing item draws at its last position and can reenter from its current presentation if its key returns before the exit finishes.

**What it touches.** Layout owns each item’s outer box, opacity, and scale. Child components keep their own layers and can apply their own effects.

**What it sees.** Each layout pass receives the current keys, column count, and explicit heights. Focal also measures fit-height children during placement. Call \`Focal_relayout\` after changing the state that declares or sizes your items. Use \`immediate\` to apply a change without motion.
`,
      },
      {
        id: 'morph',
        title: 'Layout or Morph?',
        content:
          'Use Layout when a list or grid changes and surviving items keep their keys. Use [Morph](/docs/fluid-kit/morph/) to carry a surface between states with different content. An expanding list can use Layout for the rows and Morph for the content inside each row.',
      },
      {
        id: 'performance',
        title: 'Performance',
        content:
          'The engine keeps a bounded set of springs for active and departing items. Focal updates the items’ bounds while springs move and stops requesting motion frames when they settle. Keep each item’s draw callback small.',
      },
      {
        id: 'options',
        title: 'Options',
        content: `
| Field | Description |
| --- | --- |
| \`items\`, \`count\` | Up to 12 items in display order. Each can specify a height. |
| \`width\`, \`row_height\`, \`columns\`, \`gap\` | Width in pixels, default row height, equal-width columns, and spacing. An item with neither height set fits its content. One column makes a list. |
| \`horizontal\` | Arrange keyed items side by side. Set each item's \`width\` to its target width. Layout springs the width and the positions of the following items. |
| \`spring\` | Movement spring. The default is the snappy preset. |
| \`enter\`, \`exit\` | Transition values for opacity, scale, and x/y offsets. The default fades and scales to 0.96. Pass an empty transition to skip it. |
| \`instant_size\` | Apply sizes immediately and still spring positions. |
| \`immediate\` | Apply positions and sizes in the current pass. Reduced motion does the same. |
| \`on_start\`, \`on_rest\` | Called with \`context\` when motion starts from rest and when all tracks finish. |
| \`draw\`, \`context\` | Callback for each key, its current dimensions, and whether it is departing. |
`,
      },
      {
        id: 'api',
        title: 'API',
        content:
          'Call `Focal_FluidLayout` from a Focal layout pass. Update the ordered item data and call `Focal_relayout` on the owning component when a control changes it. Keep removed item data available through its exit if the draw callback uses it.',
      },
      {
        id: 'parts',
        title: 'Parts',
        content:
          '`FOCAL_FLUID_LAYOUT` declares the container and one positioned layer per live or departing key. The draw callback declares the child layers for each item.',
      },
      {
        id: 'composition',
        title: 'Composition',
        content:
          'Build item content from regular Focal components. Use the supplied width and height for explicitly sized items. For a fit-height item, the callback receives a height of zero and declares content that sizes itself. Omit input controls when `departing` is set. Wrap the layout in Glass to use it inside a pane.',
      },
      {
        id: 'hook',
        title: 'The hook',
        content:
          'Focal owns the layout’s frame scheduling. Custom components can use the [Motion API](/docs/fluid-kit/motion/) to animate positions and bounds with their own layout.',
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
          example(undefined, 'A list and a row of chips', 'fluid-edge', 'list-and-chips'),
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
Focal's scroll view updates the fade from the same offset it uses for panning and momentum. The photo or glass behind the list shows through. A view with nothing to scroll has no fade. Scroll indicators and fixed controls keep their usual opacity.
`,
      },
      {
        id: 'support',
        title: 'Browser support',
        content:
          'The WebGL preview applies one mask to the rendered scroll content, including overlapping shapes, images, and text.',
      },
      {
        id: 'limitations',
        title: 'Limitations',
        content:
          'On camera, each image, line of text, and shape fades separately. Overlapping draws can appear more opaque than in the WebGL preview. Camera custom GL drawers keep their own opacity.',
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
Include \`Motion.h\` for motion and transitions and \`Spring.h\` for the spring presets. For example, \`Focal_FluidSpring_named(FOCAL_FLUID_SPRING_SNAPPY)\` returns the spring used for list reordering.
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
            'The CSS spring is the spring',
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
| \`Focal_FluidTransition_scale(FOCAL_FLUID_TRANSITION_DEFAULT_SCALE)\` | Fade and scale |
| \`Focal_FluidTransition_blurReplace(FOCAL_FLUID_TRANSITION_DEFAULT_BLUR, FOCAL_FLUID_TRANSITION_DEFAULT_BLUR_SCALE)\` | Fade, blur, and scale |
| \`Focal_FluidTransition_move(0, FOCAL_FLUID_TRANSITION_DEFAULT_MOVE_Y)\` | Fade and move by 12 pixels along y |
`,
        examples: [
          example('motion-popover', 'Popover in and out', 'fluid-motion', 'motion-popover'),
          example('motion-dialog', 'Dialog in and out', 'fluid-motion', 'motion-dialog'),
          example('motion-hidden', 'Hidden and shown', 'fluid-motion', 'motion-hidden'),
          example('motion-glass', 'Blur under glass', 'fluid-layout', 'blur-replace-under-glass'),
          example('motion-turn', 'Coming in, sent on', 'fluid-motion', 'coming-in-sent-on'),
        ],
      },
      {
        id: 'css',
        title: 'CSS',
        content: `
The native comparison samples the same spring curve at successive times. Use \`Focal_FluidSpring_named(FOCAL_FLUID_SPRING_SNAPPY)\` for the preset. To change its duration, pass seconds to \`Focal_FluidSpring_tuned\`.
`,
      },
      {
        id: 'support',
        title: 'Browser support',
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
          example(undefined, 'On glass', 'fluid-text', 'on-glass', fluidKitExampleSources.text.buttons),
          example(undefined, 'Tabs with counts', 'fluid-text', 'tabs-with-counts', fluidKitExampleSources.text.tabs),
          example(undefined, 'A total', 'fluid-text', 'a-total', fluidKitExampleSources.text.cart),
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
        id: 'react',
        title: 'React',
        content: `
The React adapter uses \`renderPart\` and \`mergeProps\` to compose parts, \`useAttach\` to attach an engine to an element, and \`useControllable\` and \`useSettings\` to update it. In Focal, a component composes child layers directly and gives an engine a stable keyed record through \`FOCAL_STATE\`. Use \`Focal_onCleanup\` for resources that outlive a layout pass.

[React helpers and spinner example](${fluidKitUpstream}/core?framework=react#react)
`,
      },
      {
        id: 'vue',
        title: 'Vue',
        content: `
The Vue adapter composes a slot with \`renderPart\`, connects an engine through \`attachRef\` and \`elementOf\`, and applies new options with \`watchSettings\`. In Focal, a draw callback supplies custom part content, and each layout pass passes the current props to the same keyed component.

[Vue helpers and spinner example](${fluidKitUpstream}/core?framework=vue#vue)
`,
      },
      {
        id: 'svelte',
        title: 'Svelte',
        content: `
The Svelte adapter uses \`PartProps\` and \`mergeProps\` to compose snippets, \`elementRef\` to capture an attached element, and \`syncSettings\` to update an engine. In Focal, children draw into an explicitly owned layer and the parent passes changed settings and callback context through its props.

[Svelte helpers and spinner example](${fluidKitUpstream}/core?framework=svelte#svelte)
`,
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

export const fluidKitPages: readonly Page[] = authoredFluidKitPages.map((page) => {
  const guide = fluidKitGuideCopy[page.slug as keyof typeof fluidKitGuideCopy];
  const sourceSections = new Map<string, (typeof guide.sections)[number]>(
    guide.sections.map((section) => [section.id, section]),
  );
  for (const source of guide.sections) {
    if (!page.sections.some((section) => section.id === source.id)) {
      throw new Error(`${page.slug} is missing upstream section ${source.id}`);
    }
  }
  return {
    ...page,
    intro: guide.intro,
    sections: page.sections.map((section) => {
      const source = sourceSections.get(section.id);
      return source ? { ...section, upstreamContent: source.content } : section;
    }),
  };
});

export const fluidKitPagePath = (slug: string) => fluidKitRoot + slug + '/';

export const fluidKitPageAt = (path: string) =>
  fluidKitPages.find((page) => fluidKitPagePath(page.slug) === path);
