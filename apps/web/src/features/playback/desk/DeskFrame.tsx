/* A tablet or desktop window, as the concepts draw it: the title bar, the
   places at the left, the grid, a photo or the calendar in the middle, the
   inspector at the right and the legend along the foot. The editor takes
   the middle and the inspector's room while it is open. */
import type { JSX } from '@solidjs/web';
import { For, Show, createMemo, createSignal, onCleanup } from 'solid-js';

import type { Rect } from '../editor/screen';
import type { PlaybackEngine } from '../engine';
import { ICONS, histSvg, sceneHtml } from '../icons';
import { dateOf, dayOf, fmtDur, fno, hm, mb } from '../sample-card';
import { CUSTOM_SLOTS, type HintMap, type KeyCode, type Photo } from '../types';
import type { DeskLayout } from './layout';
import { Legend, hintItems, type LegendItem } from './Legend';
import {
  SORT_ORDERS,
  chosenFrames,
  chosenLabel,
  collection,
  days,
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
  type Place,
  type SortOrder,
  type Tile,
} from './library';

type View = 'grid' | 'photo' | 'calendar';

const place = (r: Rect): JSX.CSSProperties => ({
  left: `${r.x}px`,
  top: `${r.y}px`,
  width: `${r.w}px`,
  height: `${r.h}px`,
});

const WEEKDAYS = ['MONDAY', 'TUESDAY', 'WEDNESDAY', 'THURSDAY', 'FRIDAY', 'SATURDAY', 'SUNDAY'];
const MONTHS = ['JAN', 'FEB', 'MAR', 'APR', 'MAY', 'JUN', 'JUL', 'AUG', 'SEP', 'OCT', 'NOV', 'DEC'];
/** The sample SD card's month: November 2026, whose first day is a Sunday. */
const MONTH = { name: 'NOVEMBER 2026', index: 10, days: 30, first: 6 };
const weekday = (day: number) => (day - 1 + MONTH.first) % 7;
const dayTitle = (day: number) =>
  `${WEEKDAYS[weekday(day)].slice(0, 3)} ${day} ${MONTHS[MONTH.index]} 2026`;
/** The SD card's size, for its free space. */
const CARD_GB = 64;

const quality = (p: Photo) =>
  `${p.jpeg ? 'F' : ''}${p.jpeg && p.raw ? '+' : ''}${p.raw ? 'RAW' : ''}`;

export interface DeskFrameProps {
  engine: PlaybackEngine;
  tick: () => number;
  layout: DeskLayout;
  /** A desktop names the keyboard's keys; a touch window the camera's. */
  keyboard: boolean;
  hints: () => HintMap;
  editing: boolean;
  /** The title while editing. */
  editorTitle: string;
  /** Playback's single view in a pane. */
  photo: (r: Rect) => JSX.Element;
  /** A key for the screen that has the keys. */
  press: (k: KeyCode) => void;
  /** The frame's own keys, first; true when it took the key. */
  keys: (handler: ((k: KeyCode) => boolean) | null) => void;
  changed: () => void;
  edit: (p: Photo) => void;
}

export function DeskFrame(props: DeskFrameProps) {
  const lib = () => props.engine;
  const [view, setView] = createSignal<View>('grid');
  const [where, setWhere] = createSignal<Place>({ kind: 'all' });
  const [order, setOrder] = createSignal<SortOrder>('oldest');
  const [flat, setFlat] = createSignal(false);
  const [perRow, setPerRow] = createSignal(8);
  const [chosen, setChosen] = createSignal<Set<string>>(new Set());
  const [anchor, setAnchor] = createSignal<string | null>(null);
  const [selecting, setSelecting] = createSignal(false);
  const [menu, setMenu] = createSignal<'rate' | 'move' | 'erase' | null>(null);
  const [made, setMade] = createSignal<number[]>([]);
  const [tab, setTab] = createSignal(0);
  const [calDay, setCalDay] = createSignal(28);

  const focused = () => (props.tick(), lib().st.photo);
  const bands = createMemo(() => {
    props.tick();
    return collection(lib(), where(), order(), flat());
  });
  const tiles = createMemo(() => bands().flatMap((b) => b.tiles));
  const frames = createMemo(() => {
    props.tick();
    return chosenFrames(tiles(), chosen());
  });
  const allDays = createMemo(() => (props.tick(), days(lib())));
  const places = createMemo((): Place[] => {
    props.tick();
    return [
      { kind: 'all' },
      { kind: 'picks' },
      { kind: 'recent' },
      { kind: 'rejects' },
      ...folders(lib(), made()).map((f): Place => ({ kind: 'folder', folder: f.folder })),
    ];
  });

  const show = (p: Photo) => lib().focusPhoto(p);
  const goTo = (p: Place) => {
    setWhere(p);
    setView('grid');
    setChosen(new Set<string>());
    setAnchor(null);
    setMenu(null);
  };
  const newFolder = () => {
    const f = nextFolder(lib(), made());
    setMade([...made(), f]);
    return f;
  };
  /** What the bar and the keys act on: the chosen frames, or the one in focus. */
  const acting = (): Photo[] => {
    if (frames().length > 1) return frames();
    const f = focused();
    return f ? [f] : [];
  };
  const act = (fn: (f: Photo[]) => void, on = acting()) => {
    fn(on);
    setMenu(null);
    props.changed();
  };
  const doErase = () => {
    const { erased, kept } = erase(acting());
    setChosen(new Set<string>());
    setMenu(null);
    props.changed();
    lib().toast(
      kept ? `ERASED ${erased} · ${kept} PROTECTED KEPT` : `ERASED ${chosenLabel(erased)}`,
    );
  };

  const tap = (t: Tile, event: MouseEvent) => {
    const how =
      selecting() || event.metaKey || event.ctrlKey ? 'toggle' : event.shiftKey ? 'range' : 'one';
    setChosen(select(tiles(), chosen(), anchor(), t.key, how));
    if (how !== 'range') setAnchor(t.key);
    setMenu(null);
    if (how === 'one') show(t.photo);
  };

  let grid: HTMLDivElement | undefined;
  const reveal = () =>
    requestAnimationFrame(() =>
      grid?.querySelector('.dk-tile.focused')?.scrollIntoView({ block: 'nearest' }),
    );
  const step = (by: number) => {
    const list = tiles();
    const f = focused();
    const at = list.findIndex((t) => t.photo === f || (f !== null && t.frames.includes(f)));
    const next = list[Math.max(0, Math.min(list.length - 1, at + by))];
    if (!next) return;
    setChosen(new Set([next.key]));
    setAnchor(next.key);
    show(next.photo);
    reveal();
  };
  const cyclePlace = (by: number) => {
    const list = places();
    const at = list.findIndex((p) => samePlace(p, where()));
    goTo(list[(at + by + list.length) % list.length]);
  };

  const gridKey = (k: KeyCode): boolean => {
    const f = focused();
    switch (k) {
      case 'left':
        return (step(-1), true);
      case 'right':
        return (step(1), true);
      case 'up':
        return (step(-perRow()), true);
      case 'down':
        return (step(perRow()), true);
      case 'ok':
      case 'back':
      case 'play':
        return (setView('photo'), true);
      case 'ael':
        return (act(pick), true);
      case 'erase':
        return (act(reject), true);
      case 'eraseLong':
        return (setMenu('erase'), true);
      case 'fn':
        return (setFlat(!flat()), true);
      case 'q':
        if (f) props.edit(f);
        return true;
      case 'rl':
        return (setPerRow(Math.min(14, perRow() + 1)), true);
      case 'rr':
        return (setPerRow(Math.max(3, perRow() - 1)), true);
      case 'fl':
        return (cyclePlace(-1), true);
      case 'fr':
        return (cyclePlace(1), true);
      default:
        return false;
    }
  };
  const calendarKey = (k: KeyCode): boolean => {
    const move = (by: number) => setCalDay(Math.max(1, Math.min(MONTH.days, calDay() + by)));
    switch (k) {
      case 'left':
        return (move(-1), true);
      case 'right':
        return (move(1), true);
      case 'up':
        return (move(-7), true);
      case 'down':
        return (move(7), true);
      case 'ok':
        return (goTo({ kind: 'day', day: calDay() }), true);
      case 'back':
        return (setView('photo'), true);
      default:
        return false;
    }
  };
  props.keys((k) => {
    if (props.editing) return false;
    if (view() === 'grid') return gridKey(k);
    if (view() === 'calendar') return calendarKey(k);
    /* The rear dial out of a single photo returns to the grid, as it opens
       the library on the camera. */
    const st = lib().st;
    if (k === 'rl' && st.view === 'single' && !st.inGroup && (st.zoom?.z ?? 1) <= 1) {
      setView('grid');
      reveal();
      return true;
    }
    return false;
  });
  onCleanup(() => props.keys(null));

  const legend = (): LegendItem[] => {
    if (props.editing || view() === 'photo') return hintItems(props.hints());
    if (view() === 'calendar')
      return [
        { keys: ['left', 'right'], text: 'DAY' },
        { keys: ['up', 'down'], text: 'WEEK' },
        { keys: ['ok'], text: 'SHOW DAY' },
        { keys: ['back'], text: 'PHOTO' },
      ];
    return [
      { keys: ['left', 'right', 'up', 'down'], text: 'MOVE' },
      { keys: ['ok'], text: 'OPEN' },
      { keys: ['rl', 'rr'], text: 'GRID SIZE' },
      { keys: ['fl', 'fr'], text: 'PLACE' },
      { keys: ['ael'], text: 'PICK' },
      { keys: ['erase'], text: 'REJECT' },
      { keys: ['fn'], text: flat() ? 'STACKED VIEW' : 'FLAT VIEW' },
      { keys: ['q'], text: 'EDIT' },
      { keys: ['back'], text: 'PHOTO' },
    ];
  };

  const title = () => {
    if (props.editing) return 'RAW CONVERSION';
    if (view() === 'calendar') return 'CALENDAR';
    if (where().kind === 'all') return 'ALL PHOTOS';
    return placeLabel(where());
  };
  const subtitle = () => {
    props.tick();
    const f = focused();
    if (props.editing) return props.editorTitle;
    if (view() === 'photo' && f)
      return `${fno(f)} · DSCF${String(f.no).padStart(4, '0')}.${f.raw ? 'RAF' : 'JPG'} · ${f.ss} ${f.f} ${f.iso}`;
    if (view() === 'calendar')
      return `${MONTH.name} · ${allDays().length} DAYS · ${lib().live().length} FRAMES`;
    return `${tiles().length} ITEMS · ${placeCount(lib(), where())} FRAMES`;
  };

  return (
    <div class="dk-frame" style={{ 'font-size': `${16 * props.layout.k}px` }}>
      <Show when={props.layout.title}>
        {(r) => (
          <div class="dk-title" style={place(r())}>
            <span class="dk-title-name">{title()}</span>
            <span class="dk-title-sub">{subtitle()}</span>
            <span class="dk-title-tools">
              <Show when={!props.editing && view() === 'grid'}>
                <span class="dk-seg">
                  <button
                    type="button"
                    aria-pressed={flat() ? 'false' : 'true'}
                    onClick={() => setFlat(false)}
                  >
                    STACKED
                  </button>
                  <button
                    type="button"
                    aria-pressed={flat() ? 'true' : 'false'}
                    onClick={() => setFlat(true)}
                  >
                    FLAT
                  </button>
                </span>
                <span class="dk-seg">
                  <For each={SORT_ORDERS}>
                    {(o) => (
                      <button
                        type="button"
                        aria-pressed={order() === o.v ? 'true' : 'false'}
                        disabled={where().kind === 'recent'}
                        onClick={() => setOrder(o.v)}
                      >
                        {o.label}
                      </button>
                    )}
                  </For>
                </span>
                <span class="dk-stepper">
                  <button type="button" onClick={() => setPerRow(Math.min(14, perRow() + 1))}>
                    −
                  </button>
                  {perRow()} PER ROW
                  <button type="button" onClick={() => setPerRow(Math.max(3, perRow() - 1))}>
                    +
                  </button>
                </span>
                <button
                  type="button"
                  class="dk-toggle"
                  aria-pressed={selecting() ? 'true' : 'false'}
                  onClick={() => setSelecting(!selecting())}
                >
                  SELECT
                </button>
              </Show>
              <Show when={!props.editing && view() === 'photo'}>
                <button type="button" class="dk-toggle" onClick={() => setView('grid')}>
                  LIBRARY
                </button>
              </Show>
            </span>
          </div>
        )}
      </Show>

      <Show when={props.layout.sidebar}>
        {(r) => (
          <nav class="dk-side" style={place(r())}>
            <div class="dk-side-head">PLAYBACK</div>
            <SideRow
              icon="grid"
              label="ALL PHOTOS"
              count={String(placeCount(lib(), { kind: 'all' }))}
              on={!props.editing && view() !== 'calendar' && where().kind === 'all'}
              tap={() => goTo({ kind: 'all' })}
            />
            <SideRow
              icon="pick"
              label="PICKS"
              count={(props.tick(), String(placeCount(lib(), { kind: 'picks' })))}
              on={!props.editing && view() !== 'calendar' && where().kind === 'picks'}
              tap={() => goTo({ kind: 'picks' })}
            />
            <SideRow
              icon="edit"
              label="RECENT EDITS"
              count={(props.tick(), String(placeCount(lib(), { kind: 'recent' })))}
              on={!props.editing && view() !== 'calendar' && where().kind === 'recent'}
              tap={() => goTo({ kind: 'recent' })}
            />
            <SideRow
              icon="calendar"
              label="CALENDAR"
              count={`${allDays().length} DAYS`}
              on={!props.editing && (view() === 'calendar' || where().kind === 'day')}
              tap={() => {
                setView('calendar');
                setMenu(null);
              }}
            />
            <SideRow
              icon="reject"
              label="REJECTS"
              count={(props.tick(), String(placeCount(lib(), { kind: 'rejects' })))}
              on={!props.editing && view() !== 'calendar' && where().kind === 'rejects'}
              tap={() => goTo({ kind: 'rejects' })}
            />
            <SideRow
              icon="raw"
              label="RAW CONVERSION"
              on={props.editing}
              tap={() => {
                const f = focused();
                if (f && !props.editing) props.edit(f);
              }}
            />
            <div class="dk-side-head">
              SD CARD
              <span>{(props.tick(), (CARD_GB - mb(lib().live()) / 1000).toFixed(1))} GB FREE</span>
            </div>
            <For each={(props.tick(), folders(lib(), made()))}>
              {(f) => (
                <SideRow
                  icon="folder"
                  label={folderName(f.folder)}
                  count={String(f.count)}
                  on={
                    !props.editing &&
                    view() !== 'calendar' &&
                    samePlace(where(), { kind: 'folder', folder: f.folder })
                  }
                  tap={() => goTo({ kind: 'folder', folder: f.folder })}
                />
              )}
            </For>
            <SideRow
              icon="add"
              label="NEW FOLDER"
              tap={() => goTo({ kind: 'folder', folder: newFolder() })}
            />
            <div class="dk-side-head">CUSTOM SETTINGS</div>
            <For each={CUSTOM_SLOTS}>
              {(slot) => (
                <div class="dk-side-row dk-slot">
                  <span class="dk-slot-badge">{slot}</span>
                  <span class={lib().liveSlots[slot] ? '' : 'dk-dim'}>
                    {lib().liveSlots[slot] || '—'}
                  </span>
                </div>
              )}
            </For>
          </nav>
        )}
      </Show>

      <Show when={!props.editing ? props.layout.center : null}>
        {(r) => (
          <div class="dk-center" style={place(r())}>
            <Show when={view() === 'grid'}>
              <Show when={frames().length > 1 || selecting()}>
                <div class="dk-bar">
                  <span class="dk-bar-count">
                    {frames().length ? chosenLabel(frames().length) : 'CHOOSE FRAMES'}
                  </span>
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
                    RATING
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
              <Show when={menu() === 'rate' || menu() === 'move'}>
                <div class="dk-menu">
                  <Show when={menu() === 'rate'}>
                    <For each={[0, 1, 2, 3, 4, 5]}>
                      {(n) => (
                        <button type="button" onClick={() => act((f) => rate(f, n))}>
                          {n === 0 ? 'NONE' : '★'.repeat(n)}
                        </button>
                      )}
                    </For>
                  </Show>
                  <Show when={menu() === 'move'}>
                    <For each={folders(lib(), made())}>
                      {(f) => (
                        <button type="button" onClick={() => act((fr) => moveTo(fr, f.folder))}>
                          {folderName(f.folder)}
                        </button>
                      )}
                    </For>
                    <button type="button" onClick={() => act((fr) => moveTo(fr, newFolder()))}>
                      + NEW FOLDER
                    </button>
                  </Show>
                </div>
              </Show>
              <div class="dk-grid" ref={(el) => (grid = el)}>
                <For each={bands()}>
                  {(band) => (
                    <>
                      <Show when={band.head}>
                        <div class="dk-head">
                          <span>{band.head}</span>
                          <span>{band.tiles.reduce((n, t) => n + t.frames.length, 0)}</span>
                        </div>
                      </Show>
                      <div
                        class="dk-tiles"
                        style={{ 'grid-template-columns': `repeat(${perRow()}, minmax(0, 1fr))` }}
                      >
                        <For each={band.tiles}>
                          {(t) => (
                            <GridTile
                              tile={t}
                              tick={props.tick}
                              focused={
                                focused() === t.photo ||
                                (focused() !== null && t.frames.includes(focused() as Photo))
                              }
                              chosen={chosen().has(t.key) && (frames().length > 1 || selecting())}
                              tap={(e) => tap(t, e)}
                              open={() => {
                                show(t.photo);
                                setView('photo');
                              }}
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
            </Show>
            <Show when={view() === 'photo'}>{props.photo({ x: 0, y: 0, w: r().w, h: r().h })}</Show>
            <Show when={view() === 'calendar'}>
              <Calendar
                lib={allDays()}
                day={calDay()}
                choose={setCalDay}
                open={(day) => goTo({ kind: 'day', day })}
              />
            </Show>
          </div>
        )}
      </Show>

      <Show when={!props.editing ? props.layout.inspector : null}>
        {(r) => (
          <aside class="dk-inspector" style={place(r())}>
            <Show
              when={view() !== 'calendar'}
              fallback={
                <DayInspector
                  day={calDay()}
                  photos={allDays().find((d) => d.day === calDay())?.photos ?? []}
                  engine={lib()}
                  open={() => goTo({ kind: 'day', day: calDay() })}
                />
              }
            >
              <Show when={focused()}>
                {(f) => (
                  <FrameInspector
                    photo={f()}
                    tick={props.tick}
                    pages={(props.tick(), lib().infoPages(f()))}
                    tab={tab()}
                    setTab={setTab}
                    act={(fn) => act(fn, [f()])}
                    edit={() => props.edit(f())}
                  />
                )}
              </Show>
            </Show>
          </aside>
        )}
      </Show>

      <div class="dk-foot" style={place(props.layout.legend)}>
        <Legend items={legend()} keyboard={props.keyboard} press={props.press} />
      </div>

      <Show when={menu() === 'erase'}>
        <div class="dk-scrim" onClick={() => setMenu(null)}>
          <div class="dk-question" onClick={(e) => e.stopPropagation()}>
            <div class="dk-question-title">ERASE</div>
            <div class="dk-question-message">ERASE {chosenLabel(acting().length)}?</div>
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

const SIDE_ICONS: Record<string, string> = {
  grid: '<rect x="2" y="2" width="6" height="6"/><rect x="10" y="2" width="6" height="6"/><rect x="2" y="10" width="6" height="6"/><rect x="10" y="10" width="6" height="6"/>',
  pick: '<circle cx="9" cy="9" r="7"/><path d="M5.5 9.3l2.3 2.3 4.7-5"/>',
  edit: '<path d="M3 15l1-4 8-8 3 3-8 8z"/><path d="M10.5 4.5l3 3"/>',
  calendar:
    '<rect x="2" y="3.5" width="14" height="12.5" rx="1"/><path d="M2 7.5h14M6 2v3M12 2v3"/>',
  reject: '<circle cx="9" cy="9" r="7"/><path d="M6.3 6.3l5.4 5.4M11.7 6.3l-5.4 5.4"/>',
  raw: '<path d="M3 5h12M3 9h12M3 13h12"/><circle cx="7" cy="5" r="1.6"/><circle cx="12" cy="9" r="1.6"/><circle cx="6" cy="13" r="1.6"/>',
  folder: '<path d="M2 4.5h5l1.5 2H16v8.5H2z"/>',
  add: '<path d="M9 3v12M3 9h12"/>',
};

function SideRow(props: {
  icon: string;
  label: string;
  count?: string;
  on?: boolean;
  tap: () => void;
}) {
  return (
    <button type="button" class={`dk-side-row${props.on ? ' on' : ''}`} onClick={() => props.tap()}>
      <svg
        viewBox="0 0 18 18"
        fill="none"
        stroke="currentColor"
        stroke-width="1.4"
        aria-hidden="true"
        innerHTML={SIDE_ICONS[props.icon]}
      />
      <span class="dk-side-label">{props.label}</span>
      <Show when={props.count}>
        <span class="dk-side-count">{props.count}</span>
      </Show>
    </button>
  );
}

function GridTile(props: {
  tile: Tile;
  tick: () => number;
  focused: boolean;
  chosen: boolean;
  tap: (e: MouseEvent) => void;
  open: () => void;
}) {
  const t = () => props.tile;
  const p = () => t().photo;
  const html = createMemo(() => {
    props.tick();
    const v = t().version !== undefined ? p().versions?.[t().version ?? 0] : undefined;
    return sceneHtml(
      v ? { ...p(), developedUrl: v.developedUrl ?? p().developedUrl } : p(),
      'position:absolute;inset:0',
    );
  });
  return (
    <button
      type="button"
      class={`dk-tile${props.focused ? ' focused' : ''}${props.chosen ? ' chosen' : ''}`}
      onClick={(e) => props.tap(e)}
      onDblClick={() => props.open()}
    >
      <span class="dk-scene" innerHTML={html()} />
      <span class="dk-marks">
        <Show when={(props.tick(), p().picked)}>
          <span class="dk-dot pick" />
        </Show>
        <Show when={(props.tick(), p().rejected)}>
          <span class="dk-dot reject" innerHTML={ICONS.x(7)} />
        </Show>
        <Show when={(props.tick(), p().protect)}>
          <span class="dk-key-mark" innerHTML={ICONS.key(10)} />
        </Show>
      </span>
      <span class="dk-badges">
        <Show when={props.chosen}>
          <span class="dk-check" innerHTML={ICONS.check('#fff', 10)} />
        </Show>
        <Show when={t().stack}>
          <span class="dk-badge">
            <span innerHTML={ICONS.stack('#fff', 12)} />
            {t().frames.length}
          </span>
        </Show>
        <Show when={p().type === 'movie'}>
          <span class="dk-badge">MOV {fmtDur(p().dur)}</span>
        </Show>
        <Show when={t().version !== undefined}>
          <span class="dk-badge">{p().versions?.[t().version ?? 0]?.label}</span>
        </Show>
        <Show when={(props.tick(), t().version === undefined && (p().versions?.length ?? 0) > 1)}>
          <span class="dk-badge">{(props.tick(), (p().versions?.length ?? 1) - 1)} V</span>
        </Show>
      </span>
    </button>
  );
}

function FrameInspector(props: {
  photo: Photo;
  tick: () => number;
  pages: readonly { name: string; rows: readonly (readonly [string, string])[] }[];
  tab: number;
  setTab: (i: number) => void;
  act: (fn: (f: Photo[]) => void) => void;
  edit: () => void;
}) {
  const p = () => props.photo;
  const onOff = (on: boolean) => (on ? 'ON' : 'OFF');
  return (
    <div class="dk-insp">
      <div
        class="dk-insp-photo"
        innerHTML={(props.tick(), sceneHtml(p(), 'position:absolute;inset:0'))}
      />
      <div class="dk-insp-head">
        <span class="dk-insp-no">{(props.tick(), fno(p()))}</span>
        <span class="dk-stars-row">
          <For each={[1, 2, 3, 4, 5]}>
            {(n) => (
              <button
                type="button"
                class={(props.tick(), p().rating >= n ? 'on' : '')}
                onClick={() => props.act((f) => rate(f, p().rating === n ? 0 : n))}
              >
                ★
              </button>
            )}
          </For>
        </span>
      </div>
      <div class="dk-insp-sub">
        <span>{dateOf(p())}</span>
        <span>
          {quality(p())} · 3:2 L · {mb([p()])} MB
        </span>
      </div>
      <div class="dk-insp-hist" innerHTML={histSvg(p(), 296, 88)} />
      <div class="dk-insp-exp">
        <span>{p().ss}</span>
        <span>{p().f}</span>
        <span>{p().iso}</span>
        <span>{p().ev}</span>
      </div>
      <div class="dk-tabs">
        <For each={props.pages}>
          {(page, i) => (
            <button
              type="button"
              aria-pressed={props.tab === i() ? 'true' : 'false'}
              onClick={() => props.setTab(i())}
            >
              {page.name}
            </button>
          )}
        </For>
      </div>
      <div class="dk-facts">
        <For each={props.pages[props.tab]?.rows ?? []}>
          {([name, value]) => (
            <div class="dk-fact">
              <span>{name}</span>
              <span>{value}</span>
            </div>
          )}
        </For>
      </div>
      <div class="dk-side-head">Q · THIS FRAME</div>
      <button type="button" class="dk-action" onClick={() => props.act(pick)}>
        <span>PICK</span>
        <span>{(props.tick(), onOff(p().picked))}</span>
      </button>
      <button type="button" class="dk-action" onClick={() => props.act(protect)}>
        <span>PROTECT</span>
        <span>{(props.tick(), onOff(p().protect))}</span>
      </button>
      <button type="button" class="dk-action" onClick={() => props.act(reject)}>
        <span>MARK REJECT</span>
        <span>{(props.tick(), onOff(p().rejected))}</span>
      </button>
      <Show when={p().type !== 'movie'}>
        <button type="button" class="dk-action" onClick={() => props.edit()}>
          <span>RAW CONVERSION</span>
          <span>{p().recipe || p().film} ›</span>
        </button>
      </Show>
    </div>
  );
}

function Calendar(props: {
  lib: { day: number; photos: Photo[] }[];
  day: number;
  choose: (day: number) => void;
  open: (day: number) => void;
}) {
  const cells = () => {
    const lead = MONTH.first;
    const out: (number | null)[] = Array.from({ length: lead }, () => null);
    for (let d = 1; d <= MONTH.days; d++) out.push(d);
    while (out.length % 7) out.push(null);
    return out;
  };
  const photosOf = (day: number) => props.lib.find((d) => d.day === day)?.photos ?? [];
  const total = () => props.lib.reduce((n, d) => n + d.photos.length, 0);
  return (
    <div class="dk-cal">
      <div class="dk-months">
        <span class="dk-year">2026</span>
        <For each={MONTHS}>
          {(m, i) => (
            <span class={`dk-month${i() === MONTH.index ? ' on' : ''}`}>
              {m}
              <small>{i() === MONTH.index ? total() : '–'}</small>
            </span>
          )}
        </For>
      </div>
      <div class="dk-weekdays">
        <For each={WEEKDAYS}>{(d) => <span>{d.slice(0, 2)}</span>}</For>
      </div>
      <div class="dk-days" style={{ 'grid-template-rows': `repeat(${cells().length / 7}, 1fr)` }}>
        <For each={cells()}>
          {(d) => (
            <Show when={d} fallback={<span />}>
              {(day) => {
                const photos = () => photosOf(day());
                const cover = () => photos().find((p) => p.picked) ?? photos()[0];
                return (
                  <button
                    type="button"
                    class={`dk-day${props.day === day() ? ' focused' : ''}${photos().length ? ' has' : ''}`}
                    onClick={() => props.choose(day())}
                    onDblClick={() => photos().length && props.open(day())}
                  >
                    <Show when={cover()}>
                      {(c) => (
                        <span
                          class="dk-scene"
                          innerHTML={sceneHtml(c(), 'position:absolute;inset:0')}
                        />
                      )}
                    </Show>
                    <span class="dk-day-no">{day()}</span>
                    <Show when={photos().length}>
                      <span class="dk-day-count">{photos().length}</span>
                    </Show>
                  </button>
                );
              }}
            </Show>
          )}
        </For>
      </div>
    </div>
  );
}

function DayInspector(props: {
  day: number;
  photos: Photo[];
  engine: PlaybackEngine;
  open: () => void;
}) {
  const unique = (xs: string[]) => [...new Set(xs.filter(Boolean))].join(' · ') || '—';
  const sessions = () =>
    props.engine.M.filter((s) => s.photos.some((p) => dayOf(p.abs) === props.day));
  return (
    <div class="dk-insp">
      <div class="dk-insp-day">{dayTitle(props.day)}</div>
      <div class="dk-insp-sub">
        <span>
          {props.photos.length} FRAMES · {sessions().length}{' '}
          {sessions().length === 1 ? 'SESSION' : 'SESSIONS'} ·{' '}
          {props.photos.filter((p) => p.picked).length} PICKS ·{' '}
          {props.photos.filter((p) => p.rejected).length} REJECTS
        </span>
      </div>
      <For each={sessions()}>
        {(s) => (
          <>
            <div class="dk-head">
              <span>
                {hm(s.start)} – {hm(s.end)}
              </span>
              <span>{s.count}</span>
            </div>
            <div class="dk-mini">
              <For each={s.photos.slice(0, 12)}>
                {(p) => (
                  <span
                    class="dk-mini-tile"
                    innerHTML={sceneHtml(p, 'position:absolute;inset:0')}
                  />
                )}
              </For>
            </div>
          </>
        )}
      </For>
      <Show when={props.photos.length}>
        <div class="dk-side-head">ON THIS DAY</div>
        <div class="dk-facts">
          <div class="dk-fact">
            <span>FILM SIMULATIONS</span>
            <span>{unique(props.photos.map((p) => p.film))}</span>
          </div>
          <div class="dk-fact">
            <span>RECIPES</span>
            <span>{unique(props.photos.map((p) => p.recipe))}</span>
          </div>
          <div class="dk-fact">
            <span>LENS</span>
            <span>{unique(props.photos.map((p) => p.lens))}</span>
          </div>
          <div class="dk-fact">
            <span>SIZE</span>
            <span>{(mb(props.photos) / 1000).toFixed(1)} GB</span>
          </div>
        </div>
        <div class="dk-side-head">Q · THIS DAY</div>
        <button type="button" class="dk-action" onClick={() => props.open()}>
          <span>SHOW DAY</span>
          <span>{props.photos.length} ›</span>
        </button>
      </Show>
    </div>
  );
}
