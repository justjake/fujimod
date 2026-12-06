/* The Collection pane: the library at desk size. Places across the top,
   the sorting under them, the bar that acts on the chosen frames, then the
   thumbnails under their sessions. Choosing a frame shows it in the
   picture beside it. */
import { For, Show, createMemo, createSignal } from 'solid-js';

import type { ScreenSize } from '../../../design/kit/screen';
import { ICONS, sceneHtml } from '../icons';
import { fno } from '../sample-card';
import type { Photo } from '../types';
import {
  SORT_ORDERS,
  chosenFrames,
  chosenLabel,
  collection,
  erase,
  folderName,
  folders,
  moveTo,
  nextFolder,
  pick,
  placeCount,
  placeLabel,
  protect,
  rate,
  reject,
  samePlace,
  select,
  type Library,
  type Place,
  type SortOrder,
  type Tile,
} from './library';

/** A thumbnail's width at most, in screen pixels: the columns follow. */
const TILE_MAX = 118;
const GAP = 4;
const PAD = 10;

export interface CollectionProps {
  lib: Library;
  /** Changes whenever the library does. */
  tick: () => number;
  /** The frame in the picture. */
  focused: () => Photo | null;
  size: ScreenSize;
  show: (p: Photo) => void;
  edit: (p: Photo) => void;
  /** After the bar changed frames. */
  changed: () => void;
  toast: (text: string) => void;
}

type Menu = 'rate' | 'move' | 'erase' | null;

export function Collection(props: CollectionProps) {
  const [place, setPlace] = createSignal<Place>({ kind: 'all' });
  const [order, setOrder] = createSignal<SortOrder>('newest');
  const [chosen, setChosen] = createSignal<Set<string>>(new Set());
  const [anchor, setAnchor] = createSignal<string | null>(null);
  const [selecting, setSelecting] = createSignal(false);
  const [menu, setMenu] = createSignal<Menu>(null);
  const [made, setMade] = createSignal<number[]>([]);

  const bands = createMemo(() => {
    props.tick();
    return collection(props.lib, place(), order());
  });
  const tiles = createMemo(() => bands().flatMap((b) => b.tiles));
  const frames = createMemo(() => {
    props.tick();
    return chosenFrames(tiles(), chosen());
  });
  const places = createMemo((): Place[] => {
    props.tick();
    return [
      { kind: 'all' },
      { kind: 'picks' },
      { kind: 'recent' },
      ...folders(props.lib, made()).map((f): Place => ({ kind: 'folder', folder: f.folder })),
    ];
  });
  const cols = () => Math.max(2, Math.ceil((props.size.w - 2 * PAD + GAP) / (TILE_MAX + GAP)));
  const tileW = () => (props.size.w - 2 * PAD - (cols() - 1) * GAP) / cols();

  const goTo = (p: Place) => {
    setPlace(p);
    setChosen(new Set<string>());
    setAnchor(null);
    setMenu(null);
  };

  const tap = (t: Tile, event: MouseEvent) => {
    const how =
      selecting() || event.metaKey || event.ctrlKey ? 'toggle' : event.shiftKey ? 'range' : 'one';
    setChosen(select(tiles(), chosen(), anchor(), t.key, how));
    if (how !== 'range') setAnchor(t.key);
    setMenu(null);
    if (how === 'one') props.show(t.photo);
  };

  const act = (fn: (f: Photo[]) => void) => {
    fn(frames());
    setMenu(null);
    props.changed();
  };

  const doErase = () => {
    const { erased, kept } = erase(frames());
    setChosen(new Set<string>());
    setMenu(null);
    props.changed();
    props.toast(
      kept ? `ERASED ${erased} · ${kept} PROTECTED KEPT` : `ERASED ${chosenLabel(erased)}`,
    );
  };

  const newFolder = () => {
    const f = nextFolder(props.lib, made());
    setMade([...made(), f]);
    return f;
  };

  return (
    <div class="dk-col" style={{ width: `${props.size.w}px`, height: `${props.size.h}px` }}>
      <div class="dk-places">
        <For each={places()}>
          {(p) => (
            <button
              type="button"
              class="dk-place"
              aria-pressed={samePlace(p, place()) ? 'true' : 'false'}
              onClick={() => goTo(p)}
            >
              {placeLabel(p)}
              <span class="dk-count">{placeCount(props.lib, p)}</span>
            </button>
          )}
        </For>
        <button
          type="button"
          class="dk-place"
          onClick={() => goTo({ kind: 'folder', folder: newFolder() })}
        >
          + NEW FOLDER
        </button>
      </div>

      <div class="dk-sort">
        <span class="dk-seg">
          <For each={SORT_ORDERS}>
            {(o) => (
              <button
                type="button"
                aria-pressed={order() === o.v ? 'true' : 'false'}
                disabled={place().kind === 'recent'}
                onClick={() => setOrder(o.v)}
              >
                {o.label}
              </button>
            )}
          </For>
        </span>
        <button
          type="button"
          class="dk-select"
          aria-pressed={selecting() ? 'true' : 'false'}
          onClick={() => setSelecting(!selecting())}
        >
          SELECT
        </button>
      </div>

      <Show when={frames().length > 0}>
        <div class="dk-bar">
          <span class="dk-bar-count">{chosenLabel(frames().length)}</span>
          <Show when={frames().length === 1 && frames()[0].type !== 'movie'}>
            <button type="button" onClick={() => props.edit(frames()[0])}>
              EDIT
            </button>
          </Show>
          <button type="button" onClick={() => act(pick)}>
            PICK
          </button>
          <button type="button" onClick={() => act(reject)}>
            REJECT
          </button>
          <button
            type="button"
            aria-expanded={menu() === 'rate' ? 'true' : 'false'}
            onClick={() => setMenu(menu() === 'rate' ? null : 'rate')}
          >
            RATE
          </button>
          <button type="button" onClick={() => act(protect)}>
            PROTECT
          </button>
          <button
            type="button"
            aria-expanded={menu() === 'move' ? 'true' : 'false'}
            onClick={() => setMenu(menu() === 'move' ? null : 'move')}
          >
            MOVE TO FOLDER
          </button>
          <button type="button" class="dk-danger" onClick={() => setMenu('erase')}>
            ERASE
          </button>
        </div>
      </Show>

      <Show when={menu() === 'rate'}>
        <div class="dk-menu">
          <For each={[0, 1, 2, 3, 4, 5]}>
            {(r) => (
              <button type="button" onClick={() => act((f) => rate(f, r))}>
                {r === 0 ? 'NONE' : '★'.repeat(r)}
              </button>
            )}
          </For>
        </div>
      </Show>
      <Show when={menu() === 'move'}>
        <div class="dk-menu">
          <For each={folders(props.lib, made())}>
            {(f) => (
              <button type="button" onClick={() => act((fr) => moveTo(fr, f.folder))}>
                {folderName(f.folder)}
              </button>
            )}
          </For>
          <button type="button" onClick={() => act((fr) => moveTo(fr, newFolder()))}>
            + NEW FOLDER
          </button>
        </div>
      </Show>

      <div class="dk-grid">
        <For each={bands()}>
          {(band) => (
            <>
              <Show when={band.head}>
                <div class="dk-head">{band.head}</div>
              </Show>
              <div
                class="dk-tiles"
                style={{ 'grid-template-columns': `repeat(${cols()}, 1fr)`, gap: `${GAP}px` }}
              >
                <For each={band.tiles}>
                  {(t) => (
                    <TileView
                      tile={t}
                      tick={props.tick}
                      h={(tileW() * 2) / 3}
                      focused={
                        props.focused() === t.photo || t.frames.includes(props.focused() as Photo)
                      }
                      chosen={chosen().has(t.key)}
                      tap={(e) => tap(t, e)}
                    />
                  )}
                </For>
              </div>
            </>
          )}
        </For>
        <Show when={tiles().length === 0}>
          <div class="dk-empty">NO FRAMES</div>
        </Show>
      </div>

      <Show when={menu() === 'erase'}>
        <div class="dk-scrim" onClick={() => setMenu(null)}>
          <div class="dk-question" onClick={(e) => e.stopPropagation()}>
            <div class="dk-question-title">ERASE</div>
            <div class="dk-question-message">ERASE {chosenLabel(frames().length)}?</div>
            <div class="dk-question-answers">
              <button type="button" class="dk-safe" onClick={() => setMenu(null)}>
                CANCEL
              </button>
              <button type="button" onClick={doErase}>
                ERASE
              </button>
            </div>
          </div>
        </div>
      </Show>
    </div>
  );
}

function TileView(props: {
  tile: Tile;
  tick: () => number;
  h: number;
  focused: boolean;
  chosen: boolean;
  tap: (event: MouseEvent) => void;
}) {
  const t = () => props.tile;
  const p = () => t().photo;
  const html = createMemo(() => {
    props.tick();
    const v = t().version !== undefined ? p().versions?.[t().version ?? 0] : undefined;
    const shown = v ? { ...p(), developedUrl: v.developedUrl ?? p().developedUrl } : p();
    return sceneHtml(shown, 'position:absolute;inset:0');
  });
  const caption = () => {
    props.tick();
    const v = t().version !== undefined ? p().versions?.[t().version ?? 0] : undefined;
    return v ? `${fno(p())} · ${v.label}` : fno(p());
  };
  return (
    <button
      type="button"
      class={`dk-tile${props.focused ? ' focused' : ''}${props.chosen ? ' chosen' : ''}`}
      style={{ height: `${props.h}px` }}
      onClick={(e) => props.tap(e)}
    >
      <span class="dk-scene" innerHTML={html()} />
      <span class="dk-marks">
        <Show when={(props.tick(), p().picked)}>
          <span class="dk-mark pick" innerHTML={ICONS.check('#fff', 10)} />
        </Show>
        <Show when={(props.tick(), p().rejected)}>
          <span class="dk-mark reject" innerHTML={ICONS.x(9)} />
        </Show>
        <Show when={(props.tick(), p().protect)}>
          <span class="dk-mark" innerHTML={ICONS.key(11)} />
        </Show>
      </span>
      <span class="dk-badges">
        <Show when={props.chosen}>
          <span class="dk-check" innerHTML={ICONS.check('#fff', 11)} />
        </Show>
        <Show when={t().stack}>
          <span class="dk-badge">
            <span innerHTML={ICONS.stack('#fff', 13)} />
            {t().frames.length}
          </span>
        </Show>
        <Show when={(props.tick(), t().version === undefined && (p().versions?.length ?? 0) > 1)}>
          <span class="dk-badge">{(props.tick(), (p().versions?.length ?? 1) - 1)} V</span>
        </Show>
      </span>
      <span class="dk-caption">
        <span>{caption()}</span>
        <Show when={(props.tick(), p().rating > 0)}>
          <span class="dk-stars">{'★'.repeat(p().rating)}</span>
        </Show>
      </span>
    </button>
  );
}
