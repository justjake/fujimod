/* A tablet or desktop window, as the concepts draw it: the title bar, the
   places at the left, the thumbnails, a photo or the month in the middle,
   the inspector at the right and the legend along the foot. The editor
   takes the middle and the inspector's room while it is open. Every part is
   the camera's own or the design kit's, drawn at the concepts' density and
   scaled with the window. */
import type { JSX } from '@solidjs/web';
import { Show, createMemo, createSignal, onCleanup } from 'solid-js';

import type { Key } from '../../../design/kit/keys';
import { MenuView } from '../../../design/kit/menu';
import { LegendBar, Scope, Stars, TitleBar } from '../../../design/kit/pieces';
import type { Action, Item, Legend, Menu } from '../../../design/kit/terms';
import type { Rect } from '../editor/screen';
import type { PlaybackEngine } from '../engine';
import { histSvg, sceneHtml } from '../icons';
import { PLAYBACK_KEY, hintLegend } from '../legend';
import { SAMPLE_MONTH, dateOf, dayOf, fno, mb } from '../sample-card';
import { CUSTOM_SLOTS, type HintMap, type KeyCode, type Photo } from '../types';
import { MonthGrid, monthCells } from '../views/month';
import { Html } from '../views/parts';
import { createBrowser } from './browser';
import { EraseQuestion, SelectionBar, ThumbGrid } from './browse';
import type { DeskLayout } from './layout';
import {
  SORT_ORDERS,
  folderName,
  pick,
  placeCount,
  placeLabel,
  protect,
  rate,
  reject,
  samePlace,
  type Place,
} from './library';

type View = 'grid' | 'photo' | 'calendar';

const MONTHS = ['JAN', 'FEB', 'MAR', 'APR', 'MAY', 'JUN', 'JUL', 'AUG', 'SEP', 'OCT', 'NOV', 'DEC'];
const WEEKDAY_NAMES = ['MON', 'TUE', 'WED', 'THU', 'FRI', 'SAT', 'SUN'];
/** The SD card's size, for its free space. */
const CARD_GB = 64;
/** The grid's margin and gap, in the frame's pixels. */
const PAD = 16;
const GAP = 6;

const dayTitle = (date: number) =>
  `${WEEKDAY_NAMES[(date - 1 + SAMPLE_MONTH.lead) % 7]} ${date} ${MONTHS[SAMPLE_MONTH.index]} ${SAMPLE_MONTH.year}`;
const quality = (p: Photo) =>
  `${p.jpeg ? 'F' : ''}${p.jpeg && p.raw ? '+' : ''}${p.raw ? 'RAW' : ''}`;
const onOff = (on: boolean) => (on ? 'ON' : 'OFF');

const ICON_PATHS: Record<string, string> = {
  all: '<rect x="2" y="2" width="6" height="6"/><rect x="10" y="2" width="6" height="6"/><rect x="2" y="10" width="6" height="6"/><rect x="10" y="10" width="6" height="6"/>',
  picks: '<circle cx="9" cy="9" r="7"/><path d="M5.5 9.3l2.3 2.3 4.7-5"/>',
  recent: '<path d="M3 15l1-4 8-8 3 3-8 8z"/><path d="M10.5 4.5l3 3"/>',
  calendar:
    '<rect x="2" y="3.5" width="14" height="12.5" rx="1"/><path d="M2 7.5h14M6 2v3M12 2v3"/>',
  rejects: '<circle cx="9" cy="9" r="7"/><path d="M6.3 6.3l5.4 5.4M11.7 6.3l-5.4 5.4"/>',
  raw: '<path d="M3 5h12M3 9h12M3 13h12"/><circle cx="7" cy="5" r="1.6"/><circle cx="12" cy="9" r="1.6"/><circle cx="6" cy="13" r="1.6"/>',
  folder: '<path d="M2 4.5h5l1.5 2H16v8.5H2z"/>',
  add: '<path d="M9 3v12M3 9h12"/>',
};
const icon = (name: string) => () => (
  <svg
    viewBox="0 0 18 18"
    fill="none"
    stroke="currentColor"
    stroke-width="1.4"
    aria-hidden="true"
    innerHTML={ICON_PATHS[name]}
  />
);

/** The action of the item `id` in a menu, run. */
const runItem = (menu: Menu, id: string) => {
  const item = menu.sections
    .flatMap((s) => s.items)
    .find((i) => i.term === 'action' && i.id === id);
  if (item?.term === 'action') item.run();
};

export interface DeskFrameProps {
  engine: PlaybackEngine;
  tick: () => number;
  layout: DeskLayout;
  /** A desktop names the keyboard's keys; a touch window the camera's. */
  keyboard: boolean;
  hints: () => HintMap;
  editing: boolean;
  /** The frame being converted, for the title. */
  editorTitle: string;
  /** Playback's single view in a pane. */
  photo: (r: Rect) => JSX.Element;
  /** A key for whatever has the keys. */
  press: (k: KeyCode) => void;
  /** The frame's own keys, ahead of playback's; true when it took the key. */
  keys: (handler: ((k: KeyCode) => boolean) | null) => void;
  changed: () => void;
  edit: (p: Photo) => void;
}

export function DeskFrame(props: DeskFrameProps) {
  const lib = props.engine;
  const focused = () => (props.tick(), lib.st.photo);
  const b = createBrowser({
    lib,
    tick: props.tick,
    focused,
    show: (p) => lib.focusPhoto(p),
    changed: props.changed,
    toast: (text) => lib.toast(text, 2200),
    order: 'oldest',
  });
  const [view, setView] = createSignal<View>('grid');
  const [perRow, setPerRow] = createSignal(8);
  const [tab, setTab] = createSignal(0);
  const [calDay, setCalDay] = createSignal(28);

  /* The frame is drawn at the concepts' 1600-pixel width and scaled. */
  const k = () => props.layout.k;
  const size = () => ({
    w: props.layout.legend.w / k(),
    h: (props.layout.legend.y + props.layout.legend.h) / k(),
  });
  const at = (r: Rect): JSX.CSSProperties => ({
    left: `${r.x / k()}px`,
    top: `${r.y / k()}px`,
    width: `${r.w / k()}px`,
    height: `${r.h / k()}px`,
  });

  const goTo = (p: Place) => {
    b.goTo(p);
    setView('grid');
  };
  const places = createMemo((): Place[] => [
    { kind: 'all' },
    { kind: 'picks' },
    { kind: 'recent' },
    { kind: 'rejects' },
    ...b.folders().map((f): Place => ({ kind: 'folder', folder: f.folder })),
  ]);
  const cyclePlace = (by: number) => {
    const list = places();
    const i = list.findIndex((p) => samePlace(p, b.place()));
    goTo(list[(i + by + list.length) % list.length]);
  };
  const cells = createMemo(() => {
    props.tick();
    return monthCells(lib.live(), calDay());
  });
  const dayCount = () => cells().filter((c) => c.count).length;

  let grid: HTMLDivElement | undefined;
  const reveal = () =>
    requestAnimationFrame(() =>
      grid?.querySelector('.dk-tile[data-focused]')?.scrollIntoView({ block: 'nearest' }),
    );
  const step = (by: number) => {
    b.step(by);
    reveal();
  };

  const gridKey = (key: KeyCode): boolean => {
    const f = focused();
    switch (key) {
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
        return (b.act(pick), true);
      case 'erase':
        return (b.act(reject), true);
      case 'eraseLong':
        return (b.setMenu('erase'), true);
      case 'fn':
        return (b.setFlat(!b.flat()), true);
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
  const calendarKey = (key: KeyCode): boolean => {
    const move = (by: number) => setCalDay(Math.max(1, Math.min(SAMPLE_MONTH.days, calDay() + by)));
    switch (key) {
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
  props.keys((key) => {
    if (props.editing) return false;
    if (view() === 'grid') return gridKey(key);
    if (view() === 'calendar') return calendarKey(key);
    /* The rear dial out of a single photo returns to the thumbnails, as it
       opens the library on the camera. */
    const st = lib.st;
    if (key === 'rl' && st.view === 'single' && !st.inGroup && (st.zoom?.z ?? 1) <= 1) {
      setView('grid');
      reveal();
      return true;
    }
    return false;
  });
  onCleanup(() => props.keys(null));

  const legend = (): Legend => {
    if (props.editing || view() === 'photo') return hintLegend(props.hints());
    if (view() === 'calendar')
      return [
        { cap: 'left-right', label: 'DAY' },
        { cap: 'up-down', label: 'WEEK' },
        { cap: 'ok', label: 'SHOW DAY' },
        { cap: 'back', label: 'PHOTO' },
      ];
    return [
      { cap: 'pad', label: 'MOVE' },
      { cap: 'ok', label: 'OPEN' },
      { cap: 'rear', label: 'GRID SIZE' },
      { cap: 'front', label: 'PLACE' },
      { cap: 'ael', label: 'PICK' },
      { cap: 'erase', label: 'REJECT' },
      { cap: 'fn', label: b.flat() ? 'STACKED VIEW' : 'FLAT VIEW' },
      { cap: 'q', label: 'EDIT' },
      { cap: 'back', label: 'PHOTO' },
    ];
  };
  const send = (key: Key) => props.press(PLAYBACK_KEY[key]);

  const title = () => {
    if (props.editing) return 'RAW CONVERSION';
    if (view() === 'calendar') return 'CALENDAR';
    return b.place().kind === 'all' ? 'ALL PHOTOS' : placeLabel(b.place());
  };
  const note = () => {
    props.tick();
    const f = focused();
    if (props.editing) return props.editorTitle;
    if (view() === 'photo' && f)
      return `${fno(f)} · DSCF${String(f.no).padStart(4, '0')}.${f.raw ? 'RAF' : 'JPG'} · ${f.ss} ${f.f} ${f.iso}`;
    if (view() === 'calendar')
      return `${SAMPLE_MONTH.name} ${SAMPLE_MONTH.year} · ${dayCount()} DAYS · ${lib.live().length} FRAMES`;
    return `${b.tiles().length} ITEMS · ${placeCount(lib, b.place())} FRAMES`;
  };

  /* The places, as a menu at the left: the current one has the focus. */
  const placeAction = (id: string, name: string, label: string, place: Place): Action => ({
    term: 'action',
    id,
    label,
    icon: icon(name),
    detail: String(placeCount(lib, place)),
    follows: 'done',
    run: () => goTo(place),
  });
  const sideMenu = createMemo((): Menu => {
    props.tick();
    const playback: Item[] = [
      placeAction('all', 'all', 'ALL PHOTOS', { kind: 'all' }),
      placeAction('picks', 'picks', 'PICKS', { kind: 'picks' }),
      placeAction('recent', 'recent', 'RECENT EDITS', { kind: 'recent' }),
      {
        term: 'action',
        id: 'calendar',
        label: 'CALENDAR',
        icon: icon('calendar'),
        detail: `${dayCount()} DAYS`,
        follows: 'done',
        run: () => {
          setView('calendar');
          b.setMenu(null);
        },
      },
      placeAction('rejects', 'rejects', 'REJECTS', { kind: 'rejects' }),
      {
        term: 'action',
        id: 'raw',
        label: 'RAW CONVERSION',
        icon: icon('raw'),
        follows: 'opens',
        run: () => {
          const f = focused();
          if (f && !props.editing) props.edit(f);
        },
      },
    ];
    const card: Item[] = [
      ...b.folders().map((f): Item =>
        placeAction(`folder:${f.folder}`, 'folder', folderName(f.folder), {
          kind: 'folder',
          folder: f.folder,
        }),
      ),
      {
        term: 'action',
        id: 'new-folder',
        label: 'NEW FOLDER',
        icon: icon('add'),
        follows: 'done',
        run: () => goTo({ kind: 'folder', folder: b.newFolder() }),
      },
    ];
    const slots: Item[] = CUSTOM_SLOTS.map((slot) => ({
      term: 'fact',
      label: slot,
      value: lib.liveSlots[slot] || '—',
      dim: !lib.liveSlots[slot],
    }));
    return {
      title: '',
      sections: [
        { title: 'PLAYBACK', items: playback },
        {
          title: 'SD CARD',
          note: `${(CARD_GB - mb(lib.live()) / 1000).toFixed(1)} GB FREE`,
          items: card,
        },
        { title: 'CUSTOM SETTINGS', items: slots },
      ],
    };
  });
  const sideFocus = () => {
    if (props.editing) return 'raw';
    if (view() === 'calendar' || b.place().kind === 'day') return 'calendar';
    const p = b.place();
    return p.kind === 'folder' ? `folder:${p.folder}` : p.kind;
  };

  return (
    <div
      class="dk-frame"
      style={{
        width: `${size().w}px`,
        height: `${size().h}px`,
        transform: `scale(${k()})`,
      }}
    >
      <Show when={props.layout.title}>
        {(r) => (
          <div class="dk-part k-room-desk" style={at(r())}>
            <TitleBar title={title()}>
              <span class="k-title-note dk-title-note">{note()}</span>
              <span class="dk-tools">
                <Show when={!props.editing && view() === 'grid'}>
                  <Scope
                    names={['STACKED', 'FLAT']}
                    index={b.flat() ? 1 : 0}
                    tap={(i) => b.setFlat(i === 1)}
                  />
                  <Scope
                    names={SORT_ORDERS.map((o) => o.label)}
                    index={SORT_ORDERS.findIndex((o) => o.v === b.order())}
                    tap={(i) => b.place().kind !== 'recent' && b.setOrder(SORT_ORDERS[i].v)}
                  />
                  <Scope
                    names={['−', `${perRow()} PER ROW`, '+']}
                    index={-1}
                    tap={(i) => {
                      if (i === 0) setPerRow(Math.min(14, perRow() + 1));
                      if (i === 2) setPerRow(Math.max(3, perRow() - 1));
                    }}
                  />
                  <Scope
                    names={['SELECT']}
                    index={b.selecting() ? 0 : -1}
                    tap={() => b.setSelecting(!b.selecting())}
                  />
                </Show>
                <Show when={!props.editing && view() === 'photo'}>
                  <Scope names={['LIBRARY']} index={-1} tap={() => setView('grid')} />
                </Show>
              </span>
            </TitleBar>
          </div>
        )}
      </Show>

      <Show when={props.layout.sidebar}>
        {(r) => (
          <div class="dk-part dk-side" style={at(r())}>
            <MenuView
              menu={sideMenu()}
              focus={sideFocus()}
              scroll={0}
              legend={[]}
              room="desk"
              untitled
              tap={(id) => runItem(sideMenu(), id)}
            />
          </div>
        )}
      </Show>

      <Show when={!props.editing ? props.layout.center : null}>
        {(r) => (
          <div class="dk-part dk-center" style={at(r())}>
            <Show when={view() === 'grid'}>
              <SelectionBar browser={b} />
              <div class="dk-grid" ref={(el) => (grid = el)}>
                <ThumbGrid
                  browser={b}
                  width={r().w / k() - 2 * PAD}
                  cols={perRow()}
                  gap={GAP}
                  open={(p) => {
                    lib.focusPhoto(p);
                    setView('photo');
                  }}
                />
              </div>
            </Show>
            <Show when={view() === 'photo'}>
              {props.photo({ x: 0, y: 0, w: r().w / k(), h: r().h / k() })}
            </Show>
            <Show when={view() === 'calendar'}>
              <div class="dk-cal">
                <div class="dk-months">
                  <span class="dk-year">{SAMPLE_MONTH.year}</span>
                  <Scope names={MONTHS} index={SAMPLE_MONTH.index} />
                </div>
                <MonthGrid
                  cells={cells()}
                  cellH={Math.floor((r().h / k() - 2 * PAD - 48 - 24 - 5 * 4) / 6)}
                  tap={setCalDay}
                  open={(day) => goTo({ kind: 'day', day })}
                />
              </div>
            </Show>
          </div>
        )}
      </Show>

      <Show when={!props.editing ? props.layout.inspector : null}>
        {(r) => (
          <div class="dk-part dk-inspector" style={at(r())}>
            <Show
              when={view() !== 'calendar'}
              fallback={
                <DayInspector
                  engine={lib}
                  tick={props.tick}
                  date={calDay()}
                  open={() => goTo({ kind: 'day', day: calDay() })}
                />
              }
            >
              <Show when={focused()}>
                {(f) => (
                  <FrameInspector
                    engine={lib}
                    tick={props.tick}
                    photo={f()}
                    tab={tab()}
                    setTab={setTab}
                    act={(fn) => b.act(fn, [f()])}
                    edit={() => props.edit(f())}
                  />
                )}
              </Show>
            </Show>
          </div>
        )}
      </Show>

      <div class="dk-part dk-foot k-room-desk" style={at(props.layout.legend)}>
        <LegendBar legend={legend()} keyboard={props.keyboard} send={send} foot />
      </div>

      <EraseQuestion browser={b} />
    </div>
  );
}

/** The inspector's head: the picture, its number and stars, when and how
 * big, its histogram and exposure. */
function FrameHead(props: { photo: Photo; tick: () => number }) {
  const p = () => (props.tick(), props.photo);
  return (
    <div class="dk-insp-head">
      <div class="dk-insp-photo">
        <Html html={sceneHtml(p(), 'inset:0')} />
      </div>
      <div class="dk-insp-line">
        <span class="dk-insp-no">{fno(p())}</span>
        <Stars count={p().rating} max={5} />
      </div>
      <div class="dk-insp-line dk-insp-sub">
        <span>{dateOf(p())}</span>
        <span>
          {quality(p())} · 3:2 L · {mb([p()])} MB
        </span>
      </div>
      <div class="histbox dk-insp-hist">
        <Html html={histSvg(p(), 293, 88)} />
      </div>
      <div class="dk-insp-exp">
        <span>{p().ss}</span>
        <span>{p().f}</span>
        <span>{p().iso}</span>
        <span>{p().ev}</span>
      </div>
    </div>
  );
}

function FrameInspector(props: {
  engine: PlaybackEngine;
  tick: () => number;
  photo: Photo;
  tab: number;
  setTab: (i: number) => void;
  act: (fn: (frames: Photo[]) => void) => void;
  edit: () => void;
}) {
  const menu = createMemo((): Menu => {
    props.tick();
    const p = props.photo;
    const pages = props.engine.infoPages(p);
    const page = pages[Math.min(props.tab, pages.length - 1)];
    const actions: Item[] = [
      {
        term: 'action',
        id: 'pick',
        label: 'PICK',
        detail: onOff(p.picked),
        follows: 'done',
        run: () => props.act(pick),
      },
      {
        term: 'action',
        id: 'rating',
        label: 'RATING',
        detail: p.rating ? '★'.repeat(p.rating) : 'NONE',
        follows: 'done',
        run: () => props.act((f) => rate(f, (p.rating + 1) % 6)),
      },
      {
        term: 'action',
        id: 'protect',
        label: 'PROTECT',
        detail: onOff(p.protect),
        follows: 'done',
        run: () => props.act(protect),
      },
      {
        term: 'action',
        id: 'reject',
        label: 'MARK REJECT',
        detail: onOff(p.rejected),
        follows: 'done',
        run: () => props.act(reject),
      },
    ];
    if (p.type !== 'movie')
      actions.push({
        term: 'action',
        id: 'raw',
        label: 'RAW CONVERSION',
        detail: p.recipe || p.film,
        follows: 'opens',
        run: () => props.edit(),
      });
    return {
      title: '',
      scope: { names: pages.map((x) => x.name), index: props.tab, set: props.setTab },
      sections: [
        { items: page.rows.map(([label, value]): Item => ({ term: 'fact', label, value })) },
        { title: 'Q · THIS FRAME', items: actions },
      ],
    };
  });
  return (
    <div class="dk-insp">
      <FrameHead photo={props.photo} tick={props.tick} />
      <div class="dk-insp-menu">
        <MenuView
          menu={menu()}
          focus={null}
          scroll={0}
          legend={[]}
          room="desk"
          tapScope={props.setTab}
          tap={(id) => runItem(menu(), id)}
        />
      </div>
    </div>
  );
}

function DayInspector(props: {
  engine: PlaybackEngine;
  tick: () => number;
  date: number;
  open: () => void;
}) {
  const photos = () => (
    props.tick(),
    props.engine.live().filter((p) => dayOf(p.abs) === props.date)
  );
  const sessions = () =>
    props.engine.M.filter((s) => s.photos.some((p) => dayOf(p.abs) === props.date)).length;
  /** The first of the values, and how many others. */
  const unique = (xs: string[]) => {
    const set = [...new Set(xs.filter(Boolean))];
    return set.length > 1 ? `${set[0]} +${set.length - 1}` : (set[0] ?? '—');
  };
  const menu = (): Menu => {
    const ps = photos();
    const facts: Item[] = [
      { term: 'fact', label: 'FRAMES', value: String(ps.length) },
      { term: 'fact', label: 'SESSIONS', value: String(sessions()) },
      { term: 'fact', label: 'PICKS', value: String(ps.filter((p) => p.picked).length) },
      { term: 'fact', label: 'REJECTS', value: String(ps.filter((p) => p.rejected).length) },
      { term: 'fact', label: 'FILM SIMULATIONS', value: unique(ps.map((p) => p.film)) },
      { term: 'fact', label: 'RECIPES', value: unique(ps.map((p) => p.recipe)) },
      { term: 'fact', label: 'LENS', value: unique(ps.map((p) => p.lens)) },
      { term: 'fact', label: 'SIZE', value: `${(mb(ps) / 1000).toFixed(1)} GB` },
    ];
    const show: Item[] = ps.length
      ? [
          {
            term: 'action',
            id: 'show',
            label: 'SHOW DAY',
            detail: String(ps.length),
            follows: 'opens',
            run: props.open,
          },
        ]
      : [];
    return {
      title: dayTitle(props.date),
      sections: [{ items: facts }, { title: 'Q · THIS DAY', items: show }],
    };
  };
  const cover = () => photos().find((p) => p.picked) ?? photos()[0];
  return (
    <div class="dk-insp">
      <div class="dk-insp-head">
        <div class="dk-insp-photo">
          <Show when={cover()}>{(c) => <Html html={sceneHtml(c(), 'inset:0')} />}</Show>
        </div>
      </div>
      <div class="dk-insp-menu">
        <MenuView
          menu={menu()}
          focus={null}
          scroll={0}
          legend={[]}
          room="desk"
          tap={(id) => runItem(menu(), id)}
        />
      </div>
    </div>
  );
}
