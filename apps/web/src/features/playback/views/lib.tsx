/* LIB: the library's tabs: the thumbnail grid or filmstrip of every frame
   (ALL) and the picked ones, the days, and the playback menu, with the tab
   rail or bar beside or above them. */
import { For, Match, Show, Switch, createMemo } from 'solid-js';
import type { JSX } from '@solidjs/web';

import { MenuView } from '../../../design/kit/menu';
import { Counter, SectionHeader, TitleBar } from '../../../design/kit/pieces';
import { PlacesRail, PlacesTabs } from '../../../design/kit/places';
import type { Menu, Places } from '../../../design/kit/terms';
import { ICONS, LIBRARY_TABS } from '../icons';
import { Html, type ViewRow } from './parts';

/** Something drawn over a thumbnail, placed by its inline `pos` style. */
export interface LibOverlay {
  pos: string;
  badge?: boolean;
  aria?: string;
  /** Markup of an icon in front of the text. */
  icon?: string;
  /** Text inside its own span, after the icon. */
  span?: string;
  /** Bare text. */
  text?: string;
  /** A round mark of this color. */
  dot?: string;
  /** Markup of the pick or reject mark. */
  marks?: string;
  /** The empty circle of a frame nobody picked. */
  open?: boolean;
}

/** One thumbnail. */
export interface LibCell {
  w: number;
  h: number;
  /** The picture, as the engine draws it. */
  scene: string;
  /** Layers behind the thumbnail, for a stack. */
  layers: boolean;
  dim: boolean;
  /** The folded corner of a stack in a grid without layers; its size. */
  fold: number;
  overlays: readonly LibOverlay[];
}

/** An animated move from where an element was. */
export interface LibFlip {
  cls: string;
  fx: number;
  fy: number;
  fs: number;
}

export type LibGridEntry =
  | {
      head: { text: string; right: string };
      y: number;
      left: number;
      width: number;
      /** How far the heading moved since the last frame, and its class. */
      hy: number;
      cls: string;
    }
  | { cell: LibCell; i: number; x: number; y: number; flip: LibFlip | null };

export interface LibRing {
  x: number;
  y: number;
  w: number;
  h: number;
  dx: number;
  dy: number;
  rmv: boolean;
  /** Set while the ring follows a thumbnail that came from elsewhere. */
  from: { cls: string; fs: number } | null;
}

export interface LibArea {
  top: number;
  width: number;
  height: number;
}

export interface LibThumb {
  x: number;
  scene: string;
  cur: boolean;
  stack: boolean;
  mark: 'pick' | 'reject' | 'none';
}

export type LibBody =
  | { kind: 'empty'; top: number; width: number; lines: readonly string[] }
  | {
      kind: 'grid';
      area: LibArea;
      left: number;
      width: number;
      scroll: number;
      dy: number;
      entries: readonly LibGridEntry[];
      ring: LibRing | null;
    }
  | {
      kind: 'film';
      area: LibArea;
      pw: number;
      ph: number;
      cell: LibCell;
      /** The frame's facts beside it. */
      info: {
        left: number;
        width: number;
        no: string;
        when: string;
        detail: readonly { text: string; muted?: boolean; icon?: string }[];
        recipe: string;
        stars: string;
      };
      labelTop: number;
      label: { head: string; pos: string };
      stripTop: number;
      thumbs: readonly LibThumb[];
      /** The strip's offset and how far it moved since the last frame. */
      roll: { tx: number; d: number };
    }
  | {
      kind: 'sessions';
      area: LibArea;
      scroll: number;
      dy: number;
      entries: readonly (
        | { sec: string; y: number }
        | {
            i: number;
            y: number;
            focus: string;
            thumbs: readonly string[];
            time: string;
            count: string;
            picked: number;
          }
      )[];
    }
  | {
      kind: 'calendar';
      top: number;
      width: number;
      cellH: number;
      cells: readonly {
        /** Index of the day among those with frames. */
        day: number | null;
        inMonth: boolean;
        scene: string | null;
        date: number;
        count: number;
        focus: boolean;
      }[];
    }
  | {
      kind: 'menu';
      area: LibArea;
      scroll: number;
      dy: number;
      /** The menu's sections, their rows in order. */
      sections: readonly { title: string; rows: readonly ViewRow[] }[];
      cur: number;
      slide: boolean;
    };

/** What is at the right of the title bar, or of the tabs: a count, with the
 * stacked or flat switch when the tab has one (`group` is null when the tab
 * would, but the options keep it in the Fn key), or a position. */
export type LibRight =
  | { note: string; group?: { stacked: boolean } | null }
  | { at: number; of: number };

export type LibChrome =
  | {
      kind: 'rail';
      active: number;
      focus: boolean;
      /** The rail lies over the screen, and has just come in. */
      float: boolean;
      enter: boolean;
      /** How far the current tab's plate moved from the last one. */
      shift: number;
    }
  | {
      kind: 'tbar';
      active: number;
      focus: boolean;
      float: boolean;
      enter: boolean;
      right: LibRight;
    };

export interface LibModel {
  view: 'lib';
  left: number;
  width: number;
  title: { t: string; right: LibRight } | null;
  body: LibBody;
  chrome: LibChrome | null;
}

function Dot(props: { color: string }) {
  return (
    <span
      style={`display:inline-block;width:9px;height:9px;border-radius:50%;background:${props.color};box-shadow:0 1px 2px rgba(0,0,0,.65),inset 0 0 0 1px rgba(255,255,255,.22)`}
    />
  );
}

function Cell(props: { cell: LibCell }) {
  const c = () => props.cell;
  return (
    <div style={`position:relative;width:${c().w}px;height:${c().h}px`}>
      <Show when={c().layers}>
        <div
          style={`position:absolute;left:10px;top:-8px;width:${c().w - 20}px;height:${c().h}px;background:#3b3b3b`}
        />
        <div
          style={`position:absolute;left:5px;top:-4px;width:${c().w - 10}px;height:${c().h}px;background:#5a5a5a`}
        />
      </Show>
      <div style="position:absolute;inset:0;overflow:hidden">
        <Html html={c().scene} />
        <Show when={c().dim}>
          <div style="position:absolute;inset:0;background:rgba(0,0,0,.52)" />
        </Show>
      </div>
      <Show when={c().fold}>
        <div
          style={`position:absolute;right:0;top:0;border-style:solid;border-width:0 ${c().fold}px ${c().fold}px 0;border-color:transparent #fff transparent transparent;filter:drop-shadow(0 0 1px #000)`}
        />
      </Show>
      <For each={c().overlays}>
        {(o) => (
          <div
            class={o.badge ? 'badge' : undefined}
            aria-label={o.aria}
            style={`position:absolute;${o.pos}`}
          >
            <Show when={o.icon}>{(icon) => <Html html={icon()} />}</Show>
            <Show when={o.span !== undefined}>
              <span>{o.span}</span>
            </Show>
            {o.text}
            <Show when={o.dot}>{(color) => <Dot color={color()} />}</Show>
            <Show when={o.marks}>{(m) => <Html html={m()} />}</Show>
            <Show when={o.open}>
              <div class="open" />
            </Show>
          </div>
        )}
      </For>
    </div>
  );
}

/** A list that scrolls inside its area, eased from the last frame's offset. */
function Scrolled(props: {
  left: number;
  width: number;
  scroll: number;
  dy: number;
  children: JSX.Element;
}) {
  return (
    <div
      class={`sc${props.dy ? ' scrolly' : ''}`}
      style={`${props.dy ? `--dy:${props.dy}px;` : ''}position:absolute;left:${props.left}px;top:${-props.scroll}px;width:${props.width}px`}
    >
      {props.children}
    </div>
  );
}

function Area(props: { area: LibArea; children: JSX.Element }) {
  return (
    <div
      style={`position:absolute;left:0;top:${props.area.top}px;width:${props.area.width}px;height:${props.area.height}px;overflow:hidden`}
    >
      {props.children}
    </div>
  );
}

function GridBody(props: { body: Extract<LibBody, { kind: 'grid' }> }) {
  const b = () => props.body;
  return (
    <Area area={b().area}>
      <Scrolled left={b().left} width={b().width} scroll={b().scroll} dy={b().dy}>
        <For each={b().entries}>
          {(e) =>
            'head' in e ? (
              <div
                class={e.cls || undefined}
                style={`${e.cls ? `--fx:0px;--fy:${e.hy}px;--fs:1;` : ''}position:absolute;left:${e.left}px;top:${e.y}px;width:${e.width}px;height:40px;display:flex;align-items:center;justify-content:space-between;font-size:17px;color:#a0a0a0;letter-spacing:.5px`}
              >
                <span>{e.head.text}</span>
                <span>{e.head.right}</span>
              </div>
            ) : (
              <div
                data-i={e.i}
                class={e.flip?.cls}
                style={`${e.flip ? `--fx:${e.flip.fx}px;--fy:${e.flip.fy}px;--fs:${e.flip.fs};` : ''}position:absolute;left:${e.x}px;top:${e.y}px`}
              >
                <Cell cell={e.cell} />
              </div>
            )
          }
        </For>
        <Show when={b().ring}>
          {(r) => (
            <div
              class={`ring${r().from ? ` ${r().from?.cls}` : ''}${r().rmv ? ' rmv' : ''}`}
              style={`left:${r().x - 5}px;top:${r().y - 5}px;right:auto;bottom:auto;width:${r().w + 10}px;height:${r().h + 10}px;${r().from ? `transform-origin:5px 5px;--fx:${r().dx}px;--fy:${r().dy}px;--fs:${r().from?.fs};` : `--fx:${r().dx}px;--fy:${r().dy}px;`}z-index:3`}
            />
          )}
        </Show>
      </Scrolled>
    </Area>
  );
}

function FilmBody(props: { body: Extract<LibBody, { kind: 'film' }> }) {
  const b = () => props.body;
  return (
    <Area area={b().area}>
      <div style={`position:absolute;left:20px;top:16px;width:${b().pw}px;height:${b().ph}px`}>
        <Cell cell={b().cell} />
      </div>
      <div
        class="info"
        style={`position:absolute;left:${b().info.left}px;top:14px;width:${b().info.width}px;display:flex;flex-direction:column;gap:8px;font-size:19px`}
      >
        <div style="font-size:24px">{b().info.no}</div>
        <div class="muted">{b().info.when}</div>
        <For each={b().info.detail}>
          {(d) => (
            <div
              class={d.muted ? 'muted' : undefined}
              style={d.icon ? 'display:flex;align-items:center;gap:8px' : undefined}
            >
              <Show when={d.icon}>{(icon) => <Html html={icon()} />}</Show>
              {d.icon ? <span>{d.text}</span> : d.text}
            </div>
          )}
        </For>
        <div class="muted" style="font-size:18px">
          {b().info.recipe}
        </div>
        <Show when={b().info.stars}>{(s) => <Html html={s()} />}</Show>
      </div>
      <div
        style={`position:absolute;left:20px;top:${b().labelTop}px;width:${b().area.width - 40}px;display:flex;justify-content:space-between;font-size:17px;color:#a0a0a0;letter-spacing:.5px`}
      >
        <span>{b().label.head}</span>
        <span>{b().label.pos}</span>
      </div>
      <div
        class="rollbox"
        style={`left:0;top:${b().stripTop - 10}px;width:${b().area.width}px;height:72px`}
      >
        <div style={`position:absolute;left:0;top:0;transform:translateX(${b().roll.tx}px)`}>
          <div class={b().roll.d ? 'rollmv' : ''} style={`position:relative;--rx:${b().roll.d}px`}>
            <For each={b().thumbs}>
              {(t, j) => (
                <div
                  data-i={j()}
                  class={`rth${t.cur ? ' cur' : ''}`}
                  style={`left:${t.x}px;width:84px;height:56px`}
                >
                  <Html html={t.scene} />
                  <Show when={t.stack}>
                    <div style="position:absolute;left:0;top:0;right:0;height:3px;background:#fff;opacity:.85" />
                  </Show>
                  <Show when={t.mark !== 'none'}>
                    <div style="position:absolute;right:3px;top:6px">
                      <Dot color={t.mark === 'pick' ? '#26ba7b' : '#e0444e'} />
                    </div>
                  </Show>
                </div>
              )}
            </For>
          </div>
        </div>
      </div>
    </Area>
  );
}

function SessionsBody(props: { body: Extract<LibBody, { kind: 'sessions' }> }) {
  const b = () => props.body;
  return (
    <Area area={b().area}>
      <Scrolled left={0} width={b().area.width} scroll={b().scroll} dy={b().dy}>
        <For each={b().entries}>
          {(e) =>
            'sec' in e ? (
              <div style={`position:absolute;top:${e.y}px;width:${b().area.width}px`}>
                <SectionHeader title={e.sec} />
              </div>
            ) : (
              <div
                data-i={e.i}
                class={`row${e.focus}`}
                style={`position:absolute;top:${e.y}px;width:${b().area.width}px;gap:14px;padding-left:18px;height:62px`}
              >
                <div style="display:flex;gap:4px;width:152px;flex-shrink:0">
                  <For each={e.thumbs}>
                    {(scene) => (
                      <div style="position:relative;width:48px;height:32px;overflow:hidden;background:#111;flex-shrink:0">
                        <Html html={scene} />
                      </div>
                    )}
                  </For>
                </div>
                <span style="flex:1;min-width:0;font-size:22px">{e.time}</span>
                <span style="font-size:18px;color:#a0a0a0">
                  {e.count}
                  <Show when={e.picked}>
                    {' · '}
                    <span style="color:#3ec7b5">{e.picked} PICK</span>
                  </Show>
                </span>
                <Html html={ICONS.chev} />
              </div>
            )
          }
        </For>
      </Scrolled>
    </Area>
  );
}

const WEEKDAYS = ['MO', 'TU', 'WE', 'TH', 'FR', 'SA', 'SU'];

function CalendarBody(props: { body: Extract<LibBody, { kind: 'calendar' }> }) {
  const b = () => props.body;
  const cw = () => b().width - 24;
  return (
    <>
      <div
        style={`position:absolute;left:12px;top:${b().top}px;width:${cw()}px;display:grid;grid-template-columns:repeat(7,minmax(0,1fr));gap:4px;font-size:15px;color:#9a9a9a;text-align:center;letter-spacing:1px`}
      >
        <For each={WEEKDAYS}>{(d) => <div>{d}</div>}</For>
      </div>
      <div
        style={`position:absolute;left:12px;top:${b().top + 24}px;width:${cw()}px;display:grid;grid-template-columns:repeat(7,minmax(0,1fr));gap:4px`}
      >
        <For each={b().cells}>
          {(c) => (
            <div
              data-day={c.day ?? undefined}
              style={`position:relative;height:${b().cellH}px;overflow:hidden;background:${c.inMonth ? '#242424' : 'transparent'}`}
            >
              <Show when={c.scene}>{(scene) => <Html html={scene()} />}</Show>
              <Show when={c.inMonth}>
                <div class={`daynum ${c.count ? 'has' : 'empty'}`}>{c.date}</div>
              </Show>
              <Show when={c.count}>
                <div style="position:absolute;right:4px;bottom:4px" class="badge">
                  {c.count}
                </div>
              </Show>
              <Show when={c.focus}>
                <div class="ring" style="left:0;top:0;right:0;bottom:0" />
              </Show>
            </div>
          )}
        </For>
      </div>
    </>
  );
}

/** The playback menu's rows, as the kit's menu: each opens something, or is
 * done where it is. OK and taps are the engine's. */
function menuOf(sections: Extract<LibBody, { kind: 'menu' }>['sections']): Menu {
  let i = 0;
  return {
    title: 'PLAYBACK MENU',
    sections: sections.map((section) => ({
      title: section.title,
      items: section.rows.map((row) => ({
        term: 'action' as const,
        id: `row-${i++}`,
        label: row.label,
        detail: row.value,
        quiet: row.cls === 'muted',
        warns: row.cls === 'danger',
        follows: row.noChev ? ('done' as const) : ('opens' as const),
        disabled: row.dim,
        run: () => {},
      })),
    })),
  };
}

function MenuBody(props: { body: Extract<LibBody, { kind: 'menu' }> }) {
  const b = () => props.body;
  const menu = createMemo(() => menuOf(b().sections));
  return (
    <Area area={b().area}>
      <MenuView
        menu={menu()}
        focus={b().cur >= 0 ? `row-${b().cur}` : null}
        scroll={b().scroll}
        legend={[]}
        untitled
        still
        eased={b().dy}
        moved={b().slide}
      />
    </Area>
  );
}

function Body(props: { body: LibBody }) {
  const b = () => props.body;
  const as = <K extends LibBody['kind']>(kind: K) =>
    b().kind === kind ? (b() as Extract<LibBody, { kind: K }>) : undefined;
  return (
    <>
      <Show when={as('empty')}>
        {(e) => (
          <div
            style={`position:absolute;left:40px;top:${e().top + 130}px;width:${e().width - 80}px;text-align:center;font-size:22px;color:#bbb;line-height:1.4`}
          >
            <For each={e().lines}>
              {(line, i) => (
                <>
                  {i() ? <br /> : null}
                  {line}
                </>
              )}
            </For>
          </div>
        )}
      </Show>
      <Show when={as('grid')}>{(g) => <GridBody body={g()} />}</Show>
      <Show when={as('film')}>{(f) => <FilmBody body={f()} />}</Show>
      <Show when={as('sessions')}>{(s) => <SessionsBody body={s()} />}</Show>
      <Show when={as('calendar')}>{(c) => <CalendarBody body={c()} />}</Show>
      <Show when={as('menu')}>{(m) => <MenuBody body={m()} />}</Show>
    </>
  );
}

type RailChrome = Extract<LibChrome, { kind: 'rail' }>;
type TbarChrome = Extract<LibChrome, { kind: 'tbar' }>;

const PLACES: Places['places'] = LIBRARY_TABS.map((tab, i) => ({
  name: tab.name,
  icon: () => <span innerHTML={tab.svg} />,
  apart: i === 3,
}));

/** The library's tabs, the current one `index`. A tap is the engine's. */
const placesAt = (index: number): Places => ({ places: PLACES, index, set: () => {} });

/** At the right of the title bar or the tabs. */
function Right(props: { right: LibRight }) {
  const counter = () => ('at' in props.right ? props.right : undefined);
  const note = () => ('note' in props.right ? props.right : undefined);
  return (
    <>
      <Show when={counter()}>{(c) => <Counter at={c().at} of={c().of} />}</Show>
      <Show when={note()}>
        {(n) => (
          <Show
            when={n().group !== undefined}
            fallback={<span class="k-title-note">{n().note}</span>}
          >
            <span style="display:inline-flex;align-items:center">
              <Show when={n().group}>
                {(g) => (
                  <span
                    data-t="grp"
                    style={`display:inline-flex;align-items:center;gap:5px;padding:1px 8px;border:1px solid ${g().stacked ? '#666' : '#ddd'};border-radius:4px;font-size:14px;color:${g().stacked ? '#ccc' : '#fff'};margin-right:10px;letter-spacing:.6px;cursor:pointer`}
                  >
                    <Html html={ICONS.stack(g().stacked ? '#ccc' : '#fff', 13)} />
                    {g().stacked ? 'STACKED' : 'FLAT'}
                  </span>
                )}
              </Show>
              <span class="k-title-note">{n().note}</span>
            </span>
          </Show>
        )}
      </Show>
    </>
  );
}

function Chrome(props: { chrome: LibChrome }) {
  return (
    <Switch>
      <Match when={props.chrome.kind === 'rail' && (props.chrome as RailChrome)}>
        {(r) => (
          <PlacesRail
            places={placesAt(r().active)}
            room="full"
            focus={r().focus}
            float={r().float}
            enter={r().enter}
            shift={r().shift}
          />
        )}
      </Match>
      <Match when={props.chrome.kind === 'tbar' && (props.chrome as TbarChrome)}>
        {(t) => (
          <PlacesTabs
            places={placesAt(t().active)}
            focus={t().focus}
            float={t().float}
            enter={t().enter}
            note={<Right right={t().right} />}
          />
        )}
      </Match>
    </Switch>
  );
}

export function LibView(props: { model: LibModel }) {
  const m = () => props.model;
  return (
    <>
      <div class="main" style={`left:${m().left}px;width:${m().width}px`}>
        <div class="tabbody">
          <Show when={m().title}>
            {(t) => (
              <TitleBar title={t().t}>
                <Right right={t().right} />
              </TitleBar>
            )}
          </Show>
          <Body body={m().body} />
        </div>
      </div>
      <Show when={m().chrome}>{(c) => <Chrome chrome={c()} />}</Show>
    </>
  );
}
