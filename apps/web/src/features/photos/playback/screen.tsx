/* Playback as one page of the kit's stack: the engine keeps what each key
   does and draws its pictures; its menus are kit menus over them. */
import { Show, createEffect, createSignal, onSettled } from 'solid-js';

import type { Key } from '../../../design/kit/keys';
import type { Screen, Screens } from '../../../design/kit/screens';
import type { ThemeId } from '../../../design/themes';
import type { ShownVersions } from '../edit/shown';
import { PlaybackEngine } from './engine';
import { PictureView } from '../../../design/kit/picture';
import { PlacesRail, PlacesTabs } from '../../../design/kit/places';
import { THEMES } from '../../../design/themes';
import { engineLegend, MenuOverView, menuOver } from './menus';
import { pictureOver, placesOver, type PlacesOver } from './pictures';
import type { KeyCode, Photo, ThemeMode } from './types';
import './playback.css';

const ENGINE_KEYS: Partial<Record<Key, KeyCode>> = {
  up: 'up',
  down: 'down',
  left: 'left',
  right: 'right',
  ok: 'ok',
  back: 'back',
  'rear-': 'rl',
  'rear+': 'rr',
  'rear-push': 'rp',
  'front-': 'fl',
  'front+': 'fr',
  q: 'q',
  fn: 'fn',
  ael: 'ael',
  afl: 'afl',
  erase: 'erase',
  play: 'play',
};

/** The engine's pictures in the theme's nearest drawing, until the pictures
 * move to the kit. */
const ENGINE_THEMES: Record<ThemeId, ThemeMode> = {
  embossed: 'default',
  black: 'fuji',
  'high-contrast': 'fuji',
  glass: 'glass',
};

export function playbackScreen(o: {
  screens: Screens;
  theme: () => ThemeId;
  edit: (photo: Photo) => void;
  /** The edited shots' versions. */
  versions?: ShownVersions;
  /** VERSIONS on a frame; `show` shows one of them in single view. */
  openVersions?: (photo: Photo, show: (index: number) => void) => void;
  /** THIS VERSION, the front dial's turn from THIS FRAME. */
  versionScope?: (
    photo: Photo,
    index: number,
    scope: { group: boolean; closeFrame: () => void; toGroup: () => void },
  ) => void;
}): Screen {
  const [version, setVersion] = createSignal(0);
  const engine = new PlaybackEngine(96, () => setVersion((v) => v + 1));
  engine.onNotice = o.screens.notify;
  engine.onEdit = o.edit;
  /* The theme decides where the library's places sit. */
  const form = () => THEMES[o.theme()].places;
  createEffect(form, (f) => engine.setPlacesForm(f));
  if (o.versionScope)
    engine.onVersionScope = (photo, index) =>
      o.versionScope?.(photo, index, {
        group: Boolean(engine.st.qGroup ?? engine.st.inGroup),
        closeFrame: () => engine.press('back'),
        toGroup: () => engine.press('fr'),
      });
  engine.onVersions = (photo) => o.openVersions?.(photo, (i) => engine.showVersion(photo, i));
  const versions = o.versions;
  if (versions) {
    engine.versions = versions.versions;
    createEffect(versions.revision, () => engine.redraw());
  }
  /* ERASE held: the press that started the hold marked a reject; the hold
     takes it back and opens the erase menu instead. */
  let eraseHeld = false;
  const view = () => {
    version();
    return engine.st.view;
  };
  const over = () => menuOver(engine, view());
  const legend = () => {
    version();
    return engineLegend(engine);
  };
  return {
    presentation: 'page',
    legend,
    key: (key) => {
      if (key === 'erase-hold') {
        if (!eraseHeld) {
          eraseHeld = true;
          engine.undoLastReject();
          engine.press('eraseLong');
        }
        return true;
      }
      eraseHeld = false;
      const code = ENGINE_KEYS[key];
      if (!code) return false;
      engine.press(code);
      return true;
    },
    view: () => {
      let screen: HTMLDivElement | undefined;
      let draw: HTMLDivElement | undefined;
      onSettled(() => {
        if (!screen || !draw) return;
        engine.mount(screen, draw);
        return () => engine.unmount();
      });
      const picture = () => pictureOver(engine, view());
      const places = () => placesOver(engine, view());

      const engineTheme = () => ENGINE_THEMES[o.theme()];
      createEffect(engineTheme, (theme) => engine.setOption('theme', theme));
      return (
        <div class="k-layer">
          <div
            ref={(element) => (screen = element)}
            class={`pb-screen hud-soft novig ${engineTheme() === 'default' ? '' : `theme-${engineTheme()}`}`}
            style={{ position: 'absolute', inset: '0', isolation: 'isolate' }}
          >
            <div
              ref={(element) => (draw = element)}
              style={{ position: 'absolute', inset: '0', isolation: 'isolate', 'z-index': '0' }}
            />
            <Show when={picture()}>{(shown) => <PictureView picture={shown()} />}</Show>
            <Show when={places()}>{(shown) => <LibraryHead over={shown()} form={form()} />}</Show>
          </div>
          <Show when={over()}>
            {(shown) => (
              <MenuOverView
                over={shown()}
                engine={engine}
                legend={legend()}
                send={o.screens.press}
              />
            )}
          </Show>
        </div>
      );
    },
  };
}

/** The library's places, as tabs with the count at their right or as a rail
 * beside a title. */
function LibraryHead(props: { over: PlacesOver; form: 'tabs' | 'rail' }) {
  const note = () => (
    <>
      <Show when={props.over.grouped !== undefined}>
        <span class="k-badge pb-grouped" data-part="grouped">
          {props.over.grouped ? 'STACKED' : 'FLAT'}
        </span>
      </Show>
      <span>{props.over.count}</span>
    </>
  );
  return (
    <Show
      when={props.form === 'rail'}
      fallback={<PlacesTabs places={props.over.places} note={note()} focus={props.over.focus} />}
    >
      <PlacesRail places={props.over.places} room="full" focus={props.over.focus} />
      <div class="pb-head">
        <div class="k-title">
          <span class="k-title-text">{props.over.title}</span>
          <span class="k-tabs-note">{note()}</span>
        </div>
      </div>
    </Show>
  );
}
