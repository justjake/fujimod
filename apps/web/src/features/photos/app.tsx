/* The photos prototype: playback is home, and EDIT on a frame opens the
   editor on it. One theme switch for both. */
import { For, Show, createSignal, onSettled } from 'solid-js';

import { keyOf, type Key } from '../../design/kit/keys';
import { createScreens, ScreenStack, type Screens } from '../../design/kit/screens';
import { ThemedPane, ThemedScreen } from '../../design/kit/theme';
import { CameraBack, type Binding } from '../../design/camera-back';
import { Fit } from '../../design/screen';
import xt5Panel from '../../../devices/xt5/panel.json';
import xt5Controls from '../../../../../catalog/bodies/xt5/controls.json';
import type { PhysicalControls } from 'fujimod';
import type { ControlNode } from '@fujimod/emulator-ui/ui/layout';
import { DEFAULT_ACCENTS, SWATCHES, THEMES, THEME_ORDER, type ThemeId } from '../../design/themes';
import { editorScreen } from './edit/editor';
import { createLibrary } from './edit/library';
import { shownVersions } from './edit/shown';
import { versionSheet, versionsScreen } from './edit/versions';
import { collectionPane } from './collection/collection';
import { createPlayback, playbackScreen } from './playback/screen';
import type { Photo } from './playback/types';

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

/** The X-T5's controls the photos app uses, from the emulator's panel: the
 * keys down the left, then the front dial over the rear dial and the pad
 * under the thumb. The focus stick moves as the pad does, so it is left
 * out. */
const XT5 = xt5Panel.layout as ControlNode[];
function xt5Node(match: (node: ControlNode) => boolean): ControlNode {
  const walk = (nodes: readonly ControlNode[]): ControlNode | undefined => {
    for (const node of nodes) {
      const found = match(node) ? node : walk(node.children ?? []);
      if (found) return found;
    }
  };
  const found = walk(XT5);
  if (!found) throw new Error('X-T5 panel lacks a control the photos app uses');
  return found;
}
const command = (dial: string) =>
  xt5Node((node) => node.kind === 'command' && node.bindings?.center === `${dial}.press`);
const BACK: ControlNode[] = [
  {
    kind: 'grid',
    className: 'back',
    children: [
      {
        kind: 'grid',
        className: 'side-keys',
        children: [
          ...(xt5Node((node) => node.className === 'side-keys').children ?? []),
          xt5Node((node) => node.id === 'fn1_button'),
        ],
      },
      {
        kind: 'column',
        className: 'clusters',
        children: [
          command('front_command_dial'),
          command('rear_command_dial'),
          xt5Node((node) => node.kind === 'dpad' && node.bindings?.center === 'menu_ok_button'),
        ],
      },
    ],
  },
];
export const BINDINGS: Readonly<Record<string, Binding<Key>>> = {
  selector_up_button: { key: 'up' },
  selector_down_button: { key: 'down' },
  selector_left_button: { key: 'left' },
  selector_right_button: { key: 'right' },
  menu_ok_button: { key: 'ok' },
  'front_command_dial.decrease': { key: 'front-' },
  'front_command_dial.increase': { key: 'front+' },
  'rear_command_dial.decrease': { key: 'rear-' },
  'rear_command_dial.increase': { key: 'rear+' },
  'rear_command_dial.press': { key: 'rear-push' },
  disp_back_bluetooth_button: { key: 'back' },
  playback_button: { key: 'play' },
  delete_button: { key: 'erase', hold: 'erase-hold' },
  quick_menu_button: { key: 'q' },
  ael_button: { key: 'ael' },
  af_on_button: { key: 'afl' },
  fn1_button: { key: 'fn' },
};

const THEME_KEY = 'fujimod-photos-theme';
const DISPLAY_KEY = 'fujimod-photos-display';

/** CAMERA: one screen at a time with the camera's keys. LARGE: a tablet or
 * desktop window, the Collection beside the camera's screens. */
type Display = 'camera' | 'large';
const DISPLAYS: readonly Display[] = ['camera', 'large'];

export function PhotosApp() {
  const [theme, setTheme] = createSignal<ThemeId>('black');
  const [accent, setAccent] = createSignal(DEFAULT_ACCENTS.play);
  const [display, setDisplay] = createSignal<Display>('camera');
  const large = () => display() === 'large';
  const library = createLibrary();
  const playback = createPlayback();
  const editor = (screens: Screens, photo: Photo) =>
    editorScreen({ screens, photo, library, group: photo.group?.frames });
  const live = createScreens((screens) =>
    playbackScreen({
      screens,
      playback,
      theme,
      edit: (photo) => screens.push(editor(screens, photo)),
      versions: shownVersions(library),
      versionScope: (photo, index, scope) => {
        const version = library.versions(photo)[index];
        if (version)
          screens.push(
            versionSheet(
              { screens, photo, library, edit: () => screens.push(editor(screens, photo)) },
              version,
              scope,
            ),
          );
      },
      openVersions: (photo, show) =>
        screens.push(
          versionsScreen({
            screens,
            photo,
            library,
            show,
            edit: () => screens.push(editor(screens, photo)),
          }),
        ),
    }),
  );

  onSettled(() => {
    const params = new URLSearchParams(window.location.search);
    const named = params.get('theme');
    const saved = named ?? window.localStorage.getItem(THEME_KEY);
    const match = THEME_ORDER.find((id) => id === saved);
    if (match) setTheme(match);
    const shown = params.get('display') ?? window.localStorage.getItem(DISPLAY_KEY);
    const room = DISPLAYS.find((id) => id === shown);
    if (room) setDisplay(room);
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
    <div class="design-frame flex touch-manipulation flex-col gap-[16px] font-sans text-white">
      <div class="flex flex-col gap-[8px] max-sm:order-last">
        <div class="flex flex-wrap items-center gap-[8px]">
          <span class="mr-[4px] text-[14px] font-semibold tracking-[0.08em] text-[#aaa]">
            DISPLAY
          </span>
          <Choice
            options={DISPLAYS}
            value={display()}
            set={(id) => {
              setDisplay(id);
              window.localStorage.setItem(DISPLAY_KEY, id);
            }}
            label={(id) => (id === 'camera' ? 'CAMERA' : 'LARGE')}
          />
        </div>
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
      <div
        class={
          large()
            ? 'grid items-start gap-[20px]'
            : 'flex flex-wrap items-start gap-[20px] max-sm:gap-[4px]'
        }
        style={
          large()
            ? {
                /* A desk-sized window: the whole width, not the page's column. */
                width: 'calc(100vw - 32px)',
                'margin-left': 'calc(50% - 50vw + 16px)',
                'grid-template-columns': 'minmax(560px, 1fr) minmax(480px, 1fr)',
                'grid-template-areas': '"pane screen" "pane keys"',
              }
            : undefined
        }
      >
        <Show when={large()}>
          <div class="sticky top-[12px]" style={{ 'grid-area': 'pane' }}>
            <ThemedPane
              theme={theme()}
              accent={SWATCHES[accent()]}
              class="h-[max(640px,calc(100vh-140px))] rounded-[14px]"
            >
              {collectionPane(playback)}
            </ThemedPane>
          </div>
        </Show>
        <div
          class={
            large()
              ? 'w-full'
              : 'w-full max-w-[720px] max-sm:ml-[calc(50%-50vw)] max-sm:w-screen max-sm:max-w-none max-sm:shrink-0'
          }
          style={large() ? { 'grid-area': 'screen' } : undefined}
        >
          <Fit grow={large()}>
            <ThemedScreen theme={theme()} accent={SWATCHES[accent()]}>
              <ScreenStack screens={live} />
            </ThemedScreen>
          </Fit>
        </div>
        <div
          class="max-sm:ml-[calc(50%-50vw)] max-sm:w-screen max-sm:shrink-0 max-sm:px-[8px]"
          style={large() ? { 'grid-area': 'keys' } : undefined}
        >
          <CameraBack
            layout={BACK}
            controls={xt5Controls as PhysicalControls}
            bindings={BINDINGS}
            send={live.press}
          />
        </div>
      </div>
    </div>
  );
}
