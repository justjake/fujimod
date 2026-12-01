/* The photos prototype: playback is home, and RAW CONVERSION on a frame opens
   the custom settings editor on it. One theme switch for both. */
import { For, createSignal, onSettled } from 'solid-js';

import { CameraControls } from '../../design/kit/controls';
import { keyOf } from '../../design/kit/keys';
import { createScreens, ScreenStack } from '../../design/kit/screens';
import { ThemedScreen } from '../../design/kit/theme';
import { Fit } from '../../design/screen';
import { DEFAULT_ACCENTS, SWATCHES, THEMES, THEME_ORDER, type ThemeId } from '../../design/themes';
import { editorScreen } from './editor';
import { playbackScreen } from './playback/screen';

function Choice<T extends string | number>(props: {
  options: readonly T[];
  value: T;
  set: (value: T) => void;
  label: (value: T) => string;
}) {
  return (
    <div class="flex flex-wrap gap-[6px]">
      <For each={props.options}>
        {(option) => (
          <button
            type="button"
            class="flex h-[40px] items-center gap-[8px] rounded-[10px] px-[12px] text-[15px] font-semibold"
            style={
              props.value === option
                ? { background: '#fff', color: '#000' }
                : { background: '#2c2c2e', color: '#fff' }
            }
            onClick={() => props.set(option)}
          >
            {props.label(option)}
          </button>
        )}
      </For>
    </div>
  );
}

const THEME_KEY = 'fujimod-photos-theme';

export function PhotosApp() {
  const [theme, setTheme] = createSignal<ThemeId>('black');
  const [accent, setAccent] = createSignal(DEFAULT_ACCENTS.play);
  const live = createScreens((screens) =>
    playbackScreen({
      screens,
      theme,
      rawConversion: (photo) => screens.push(editorScreen({ screens, photo })),
    }),
  );

  onSettled(() => {
    const named = new URLSearchParams(window.location.search).get('theme');
    const saved = named ?? window.localStorage.getItem(THEME_KEY);
    const match = THEME_ORDER.find((id) => id === saved);
    if (match) setTheme(match);
    const onKey = (event: KeyboardEvent) => {
      const target = event.target;
      if (
        target instanceof HTMLElement &&
        (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA')
      )
        return;
      const key = keyOf(event);
      if (!key) return;
      event.preventDefault();
      live.press(key);
    };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  });

  return (
    <div class="flex flex-col gap-[16px] font-sans text-white">
      <div class="flex flex-col gap-[8px]">
        <Choice
          options={THEME_ORDER}
          value={theme()}
          set={(id) => {
            setTheme(id);
            window.localStorage.setItem(THEME_KEY, id);
          }}
          label={(id) => THEMES[id].name}
        />
        <div class="flex flex-wrap items-center gap-[8px]">
          <span class="mr-[4px] text-[14px] font-semibold tracking-[0.08em] text-[#aaa]">
            PLAY COLOR
          </span>
          <For each={SWATCHES}>
            {(color, i) => (
              <button
                type="button"
                aria-label={`PLAY COLOR ${i() + 1}`}
                aria-pressed={accent() === i() ? 'true' : 'false'}
                class="size-[28px] rounded-full"
                style={{
                  background: color,
                  'box-shadow': accent() === i() ? '0 0 0 2px #000, 0 0 0 4px #fff' : undefined,
                }}
                onClick={() => setAccent(i())}
              />
            )}
          </For>
        </div>
      </div>
      <div class="flex flex-wrap items-start gap-[20px]">
        <div class="w-full max-w-[720px]">
          <Fit>
            <ThemedScreen theme={theme()} accent={SWATCHES[accent()]}>
              <ScreenStack screens={live} />
            </ThemedScreen>
          </Fit>
        </div>
        <CameraControls send={live.press} />
      </div>
    </div>
  );
}
