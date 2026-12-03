import { For, Show, createSignal, onSettled } from 'solid-js';

import { actualSize, loadCalibration, pxPerInch, setActualSize, setPxPerInch } from './screen';
import {
  DEFAULT_ACCENTS,
  GLASS_DEFAULT,
  SWATCHES,
  THEMES,
  THEME_ORDER,
  squareCorners,
  themeDeclarations,
  type EditorThemeId,
} from './themes';
import type { JSX } from '@solidjs/web';

/* DesignFrame wraps a prototype page with the theme switches. Each theme
   (themes.ts) is one table of values on .fm-screen, which the materials in
   materials.ts and the kit read. */

type Look = EditorThemeId;
/** The themes that draw a row as one plate the width of its column. */
export const isMenuLook = (look: Look) => THEMES[look].plates;

const STYLE_OPTIONS = `
.fm-mark-chosen .fm-screen { --m-chosen: var(--m-mark-plate); --m-chosen-ink: var(--m-mark-ink); }
${THEME_ORDER.filter((id) => THEMES[id].square)
  .map((id) => squareCorners(`.fm-look-${id}`))
  .join('\n')}
${squareCorners('.fm-square')}
.fm-upper .fm-screen { text-transform: uppercase; }
`;

function Toggle(props: { label: string; on: boolean; set: (on: boolean) => void }) {
  return (
    <button
      type="button"
      class="flex h-[44px] items-center gap-[10px] rounded-[12px] bg-[#2c2c2e] pr-[14px] pl-[8px] text-[16px] font-semibold text-white"
      onClick={() => props.set(!props.on)}
    >
      <span
        class="relative h-[28px] w-[46px] rounded-full transition-colors"
        style={{ background: props.on ? '#34c759' : '#48484a' }}
      >
        <span
          class="absolute top-[2px] size-[24px] rounded-full bg-white transition-[left]"
          style={{ left: props.on ? '20px' : '2px' }}
        />
      </span>
      {props.label}
    </button>
  );
}

/** A prototype page: its title, the look switches, then its screens. Every
 * .fm-screen inside takes the chosen look. */
const [rounded, setRounded] = createSignal(true);
const [upper, setUpper] = createSignal(true);
const [markChosen, setMarkChosen] = createSignal(false);
const [look, setLook] = createSignal<Look>('embossed');
const [stepped, setStepped] = createSignal<'slider' | 'tape'>('slider');
const [opacity, setOpacity] = createSignal(GLASS_DEFAULT.opacity);
const [contrast, setContrast] = createSignal(GLASS_DEFAULT.contrast);
const [lightness, setLightness] = createSignal(GLASS_DEFAULT.lightness);

/** The look the page's switches chose, for screens drawn outside CSS. */
export function designLook() {
  return {
    look: look(),
    opacity: opacity(),
    contrast: contrast(),
    lightness: lightness(),
    rounded: rounded(),
    uppercase: upper(),
    mark: markChosen(),
    stepped: stepped(),
  };
}

export function DesignFrame(props: { title: string; children: JSX.Element }) {
  onSettled(loadCalibration);
  /* A link can name the look it opens in: ?look=black. */
  onSettled(() => {
    const named = new URLSearchParams(window.location.search).get('look');
    const match = THEME_ORDER.find((id) => id === named);
    if (match) {
      setLook(match);
      if (isMenuLook(match)) setUpper(true);
    }
  });
  return (
    <div
      class={`design-frame touch-manipulation bg-[#111] px-[12px] py-[16px] font-sans text-[15px] text-[#ddd] ${rounded() ? '' : 'fm-square'} ${upper() ? 'fm-upper' : ''} ${markChosen() ? 'fm-mark-chosen' : ''} fm-look-${look()}`}
    >
      <style>{STYLE_OPTIONS}</style>
      <style>{`.fm-look-${look()} .fm-screen {${themeDeclarations(look(), SWATCHES[DEFAULT_ACCENTS.rec], { opacity: opacity(), contrast: contrast(), lightness: lightness() })} }`}</style>
      <h1 class="mb-[12px] text-[22px] font-semibold">{props.title}</h1>
      <div class="mb-[14px] flex flex-wrap gap-[8px]">
        <Toggle label="Rounded corners" on={rounded()} set={setRounded} />
        <Toggle label="Uppercase" on={upper()} set={setUpper} />
        <Toggle label="Mark color choices" on={markChosen()} set={setMarkChosen} />
        <For each={THEME_ORDER}>
          {(value) => (
            <button
              type="button"
              class="h-[44px] rounded-[12px] px-[14px] text-[16px] font-semibold"
              style={
                look() === value
                  ? { background: '#fff', color: '#000' }
                  : { background: '#2c2c2e', color: '#fff' }
              }
              onClick={() => {
                setLook(value);
                if (isMenuLook(value)) setUpper(true);
              }}
            >
              {THEMES[value].name}
            </button>
          )}
        </For>
      </div>
      <div class="mb-[14px] flex flex-wrap gap-[8px]">
        <For
          each={
            [
              ['slider', 'Sliders'],
              ['tape', 'Tape dials'],
            ] as const
          }
        >
          {([value, label]) => (
            <button
              type="button"
              class="h-[44px] rounded-[12px] px-[14px] text-[16px] font-semibold"
              style={
                stepped() === value
                  ? { background: '#fff', color: '#000' }
                  : { background: '#2c2c2e', color: '#fff' }
              }
              onClick={() => setStepped(value)}
            >
              {label}
            </button>
          )}
        </For>
      </div>
      <div class="mb-[14px] flex flex-col gap-[10px]">
        <Toggle label="Actual size" on={actualSize()} set={setActualSize} />
        <Show when={actualSize()}>
          <label class="flex h-[44px] max-w-[720px] items-center gap-[12px] text-[16px] font-semibold text-white">
            <span class="w-[84px]">Calibrate</span>
            <input
              type="range"
              min="80"
              max="220"
              value={pxPerInch()}
              class="h-[44px] grow accent-white"
              onInput={(e) => setPxPerInch(Number(e.currentTarget.value))}
            />
          </label>
          {/* A credit card, upright: 54.0 by 85.6 mm. Hold one against this outline. */}
          <div
            class="flex items-center justify-center rounded-[8px] border-2 border-dashed border-white/60 text-[14px] text-white/70"
            style={{
              width: `${(53.98 / 25.4) * pxPerInch()}px`,
              height: `${(85.6 / 25.4) * pxPerInch()}px`,
            }}
          >
            Credit card
          </div>
        </Show>
      </div>
      <Show when={look() === 'glass'}>
        <div class="mb-[14px] flex max-w-[720px] flex-col gap-[6px]">
          <For
            each={
              [
                ['Opacity', opacity, setOpacity],
                ['Contrast', contrast, setContrast],
                ['Lightness', lightness, setLightness],
              ] as [string, () => number, (v: number) => void][]
            }
          >
            {([label, get, set]) => (
              <label class="flex h-[44px] items-center gap-[12px] text-[16px] font-semibold text-white">
                <span class="w-[84px]">{label}</span>
                <input
                  type="range"
                  min="0"
                  max="100"
                  value={Math.round(get() * 100)}
                  class="h-[44px] grow accent-white"
                  onInput={(e) => set(Number(e.currentTarget.value) / 100)}
                />
                <span class="w-[40px] text-right tabular-nums">{Math.round(get() * 100)}</span>
              </label>
            )}
          </For>
        </div>
      </Show>
      {props.children}
    </div>
  );
}
