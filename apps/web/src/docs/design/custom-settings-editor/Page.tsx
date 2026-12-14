import { createSignal } from 'solid-js';

import { DesignFrame } from '../../../design/looks';
import { States } from '../../../design/screen';
import { SiteFrame } from '../../../ui/SiteFrame';

import { LayerCamera, type LayerExample } from './layer-camera';
import { CustomSettingsApp } from './app';
import {
  SPLIT,
  createEditedLeicaFilm,
  createInitialState,
  type UnifiedState,
} from '../../../features/playback/editor/model';
import { UnifiedEditor } from '../../../features/playback/editor/unified-editor';

const ALL_OPEN = {
  raw: false,
  crop: false,
  recipe: false,
  film: false,
  light: false,
  color: false,
  detail: false,
  effects: false,
};

const REVIEW_STATES: { id: string; title: string; state: UnifiedState }[] = [
  {
    id: 'collapsed',
    title: 'Collapsed casual view',
    state: createInitialState({
      focus: { kind: 'film-tiles' },
    }),
  },
  {
    id: 'recipe-open',
    title: 'Custom settings opened: the file as a grid of menu rows',
    state: createInitialState({
      collapsed: { ...ALL_OPEN, film: true },
      recipe: { ...createInitialState().recipe, shadow: 4 },
      focus: { kind: 'recipe', item: 'save' },
    }),
  },
  {
    id: 'show-qr-code',
    title: 'Show QR code (a stand-in pattern: the prototype has no encoder)',
    state: createInitialState({
      collapsed: { ...ALL_OPEN, film: true },
      focus: { kind: 'recipe', item: 'share' },
      qr: 'recipe',
    }),
  },
  {
    id: 'film-expanded',
    title: 'Expanded film simulation well (Tone Curve ALL/R/G/B + LEICA X actions)',
    state: createInitialState({
      filmId: 'leica-x',
      film: createEditedLeicaFilm(),
      collapsed: ALL_OPEN,
      curveChannel: 'all',
      focus: { kind: 'film-curve' },
      inside: true,
      knot: 6,
      scrollTo: 'film',
    }),
  },
  {
    id: 'film-only',
    title: 'FILM ONLY isolation active',
    state: createInitialState({
      filmId: 'leica-x',
      film: createEditedLeicaFilm(),
      collapsed: ALL_OPEN,
      filmOnly: true,
      focus: { kind: 'film-luma' },
      scrollTo: 'luma',
    }),
  },
  {
    id: 'switch-modal',
    title: 'SAVE FILM CHANGES? modal on film switch',
    state: createInitialState({
      filmId: 'leica-x',
      film: createEditedLeicaFilm(),
      collapsed: ALL_OPEN,
      focus: { kind: 'film-tiles' },
      switchModal: { targetFilmId: 'velvia', focus: 0 },
      scrollTo: 'film',
    }),
  },
  {
    id: 'wb-shift',
    title: 'WB SHIFT 2D flyout',
    state: createInitialState({
      focus: { kind: 'setting', id: 'wb' },
      wbShift: { open: true, from: [2, -3] },
      scrollTo: 'color',
    }),
  },
  {
    id: 'raw-conversion',
    title: 'RAW CONVERSION mode',
    state: createInitialState({
      mode: 'raw',
      crop: 1,
      focus: { kind: 'raw', item: 'strip' },
      scrollTo: 'raw',
    }),
  },
  {
    id: 'compare',
    title: 'Compare A|B',
    state: createInitialState({
      filmId: 'leica-x',
      film: createEditedLeicaFilm(),
      compare: { b: 'opened', split: SPLIT },
      focus: { kind: 'film-tiles' },
    }),
  },
];

function ReviewScreen(props: { start: UnifiedState }) {
  const [state, setState] = createSignal(props.start);
  return <UnifiedEditor s={state()} set={setState} />;
}

function DesignBrief() {
  return (
    <article class="mx-auto mt-[28px] max-w-[720px] space-y-[20px] text-[15px] leading-[1.6] text-white/80">
      <section class="space-y-[8px]">
        <h2 class="text-[18px] font-semibold tracking-tight text-white">
          One picture, several recipes
        </h2>
        <p>
          The Shooting Menu shows one recipe per layer. Switch Finish from C21 Punch to OFF and
          watch COLOR pass to C11 Golden hour. The filled badge shows which recipe wins. Outlined
          badges and matching stripes show the other contributors.
        </p>
        <p>
          From COLOR, press Up to reach the layer strip. Left and Right move between layers. Press
          OK to pick a slot or turn the dial to cycle through slots. Down returns to COLOR. Swipe a
          setting or press Left or Right on its row to adjust it. With Auto Update off, a dot marks
          the setting and its recipe until you save or revert the edit. Hold a row or press Fn to
          choose which recipes include that setting.
        </p>
        <p>
          In Edit/Save Custom Setting, open a recipe to work on it alone. Edit Layers uses the same
          list. Press Right to select a move handle, then OK to pick up the row. Move it with Up and
          Down, including across layers. OK drops it and Back cancels the move.
        </p>
        <p>
          In the vertical Custom Settings sidebar, move up or down to select a layer. Left and Right
          switch slots. Press OK to browse the full list against the picture. OK applies the
          highlighted slot and Back keeps the original. Compare without a layer to see its
          contribution on the split preview. Solo lets you adjust a lower layer even when another
          recipe overrides it. Show stack restores the combined preview. Save combined as new makes
          a separate Library recipe from the whole stack.
        </p>
      </section>
      <section class="space-y-[8px]">
        <h2 class="text-[18px] font-semibold tracking-tight text-white">Why one unified editor</h2>
        <p>
          Photographers do not think of custom settings, custom film simulations, and in-camera RAW
          conversion as three separate apps—they think of shaping one look. Traditional camera menus
          scatter those controls across nested lists and separate modes, forcing you to bounce in
          and out just to judge a single tweak.
        </p>
        <p>
          Just as importantly, a shooter who wants to deeply customize their image—bending a tone
          curve, shifting chroma, or tuning color mix—should be able to do that directly inside a
          custom setting without having to buy into the &ldquo;film simulation&rdquo; analogy or
          curate a standalone film library. Fusing the advanced film tools into the custom settings
          editor lets every adjustment live in one non-modal workspace, judged directly against the
          picture.
        </p>
      </section>

      <section class="space-y-[8px]">
        <h2 class="text-[18px] font-semibold tracking-tight text-white">Who it is for</h2>
        <ul class="list-disc space-y-[6px] pl-[20px]">
          <li>
            <strong class="text-white">The Recipe Shooter</strong>: Picks a favorite recipe, nudges
            white balance, tone, or color on location, and keeps shooting—never wading through
            curves or color matrices unless they ask for them.
          </li>
          <li>
            <strong class="text-white">The Professional</strong>: Wants full creative control over
            tone curves, color mix, chroma, and luma saturation as part of their custom setting or
            current shot, without having to invent, name, or manage separate &ldquo;film
            simulation&rdquo; files.
          </li>
          <li>
            <strong class="text-white">The Film Curator</strong>: Intentionally builds and shares
            reusable custom film simulations, judging a film both in isolation (<em>Film Only</em>)
            and inside a full recipe, and promoting edits to a standalone film when worth reusing.
          </li>
          <li>
            <strong class="text-white">The In-Camera RAW Developer</strong>: Experiments with looks
            on a captured frame in playback and exports JPEGs without relearning a different tool.
            Switching between live view and RAW playback changes the canvas, not the workflow.
          </li>
        </ul>
      </section>

      <section class="space-y-[8px]">
        <h2 class="text-[18px] font-semibold tracking-tight text-white">Design principles</h2>
        <ul class="list-disc space-y-[6px] pl-[20px]">
          <li>
            <strong class="text-white">Keep the picture in view</strong>: Leave the image
            unobstructed beside the controls so adjustments are judged visually rather than by
            reading numbers in a blind menu.
          </li>
          <li>
            <strong class="text-white">Progressive disclosure over separate modes</strong>: Film
            Simulation starts as a single quiet row like any other setting. Expanding it reveals the
            deeper color and tone tools in place, visually recessed so it stays clear when you are
            bending the underlying film look versus the surrounding recipe.
          </li>
          <li>
            <strong class="text-white">No curation tax, no silent loss</strong>: Deep film tweaks
            made while editing a custom setting save inline with that recipe by default instead of
            requiring a standalone film slot. Promoting a look to a reusable film is an explicit
            choice, and switching away from unsaved edits always asks first.
          </li>
          <li>
            <strong class="text-white">First-class on touch and camera controls</strong>: Direct,
            physical touch manipulation alongside fast D-pad, dial, and button navigation for
            one-handed use.
          </li>
          <li>
            <strong class="text-white">Native to the camera&rsquo;s look</strong>: Adapts cleanly to
            the chosen menu aesthetic—matching FujiMod&rsquo;s menu feel by default while honoring
            High Contrast and Glass without inventing bespoke chrome.
          </li>
        </ul>
      </section>
    </article>
  );
}

/** /docs/design/custom-settings-editor/: the unified custom settings and film
 * simulation editor, live, followed by its design philosophy and review states. */
export default function CustomSettingsEditorPage() {
  return (
    <SiteFrame class="design-page">
      <DesignFrame title="Custom settings editor">
        <CustomSettingsApp layered />
        <DesignBrief />
        <States<LayerExample>
          title="Layers on the camera"
          states={[
            { id: 'shooting-edits', title: 'An unsaved COLOR edit in C21', state: 'pending' },
            {
              id: 'library-slots',
              title: 'Library recipes and active favorites',
              state: 'library',
            },
            { id: 'root-list', title: 'Edit/Save Custom Setting', state: 'favorites' },
            { id: 'one-recipe', title: 'Editing a Library recipe', state: 'recipe' },
            { id: 'as-shot', title: 'Playback with presets off', state: 'raw' },
            { id: 'layer-color', title: 'Color from three active recipes', state: 'edited' },
            {
              id: 'layer-compare',
              title: 'Full stack and the same image without C21',
              state: 'compare',
            },
            { id: 'layer-q', title: 'One Q tile per layer', state: 'quick' },
            { id: 'layer-controls', title: 'Buttons, dials and switches', state: 'controls' },
            { id: 'layer-order', title: 'Reorder layers and slots', state: 'edit' },
          ]}
          render={(example) => <LayerCamera example={example} />}
        />
        <States
          title="Editor tools"
          states={REVIEW_STATES}
          render={(state) => <ReviewScreen start={state} />}
        />
      </DesignFrame>
    </SiteFrame>
  );
}
