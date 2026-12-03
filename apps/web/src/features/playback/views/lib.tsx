/* LIB: the library's tabs: the thumbnail grid or filmstrip of every frame
   (ALL) and the picked ones, the days, and the playback menu. Its places are
   the kit's tabs across the top or its rail at the side, and the playback
   menu is the kit's Menu. The thumbnails, the filmstrip, the sessions and
   the calendar are 1079's drawings, in the theme's colors. */
import { For, Match, Show, Switch } from 'solid-js';
import type { JSX } from '@solidjs/web';

import { MenuView } from '../../../design/kit/menu';
import { Counter, GroupGlyph, TitleBar } from '../../../design/kit/pieces';
import { PlacesRail, PlacesTabs } from '../../../design/kit/places';
import type { Action, Menu, Places, Section, Setting } from '../../../design/kit/terms';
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

/** What heads the library: the tab's name, and at the right a count, how
 * frames are grouped, or the place in the menu. */
export interface LibHead {
  title: string;
  count: string;
  /** The group badge of the ALL tab. */
  stack: 'STACKED' | 'FLAT' | null;
  /** Where the cursor is in the menu: 3 of 15. */
  position: [number, number] | null;
}

/** A row of the playback menu: a setting (on or off, or one of a set of
 * values), or what OK does. */
export interface LibMenuRow extends ViewRow {
  setting?: 'on-off' | 'choices';
}

export type LibMenuEntry = { sec: string } | { row: LibMenuRow; i: number };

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
      entries: readonly LibMenuEntry[];
      /** The row the cursor is on; -1 while the keys are on the places. */
      cur: number;
      slide: boolean;
    };

export type LibChrome =
  | {
      kind: 'rail';
      active: number;
      focus: boolean;
      float: string;
    }
  | { kind: 'tbar'; active: number; focus: boolean; float: string; head: LibHead };

export interface LibModel {
  view: 'lib';
  left: number;
  width: number;
  title: LibHead | null;
  body: LibBody;
  chrome: LibChrome | null;
}

function Dot(props: { color: string }) {
  return (
    <span
      class="k-round"
      style={`display:inline-block;width:9px;height:9px;border-radius:50%;background:${props.color};box-shadow:0 1px 2px rgb(0 0 0 / .65),inset 0 0 0 1px rgb(255 255 255 / .22)`}
    />
  );
}

function Cell(props: { cell: LibCell }) {
  const c = () => props.cell;
  return (
    <div style={`position:relative;width:${c().w}px;height:${c().h}px`}>
      <Show when={c().layers}>
        <div
          style={`position:absolute;left:10px;top:-8px;width:${c().w - 20}px;height:${c().h}px;background:color-mix(in srgb,var(--k-ink) 24%,transparent)`}
        />
        <div
          style={`position:absolute;left:5px;top:-4px;width:${c().w - 10}px;height:${c().h}px;background:color-mix(in srgb,var(--k-ink) 38%,transparent)`}
        />
      </Show>
      <div style="position:absolute;inset:0;overflow:hidden">
        <Html html={c().scene} />
        <Show when={c().dim}>
          <div style="position:absolute;inset:0;background:var(--k-scrim)" />
        </Show>
      </div>
      <Show when={c().fold}>
        <div
          style={`position:absolute;right:0;top:0;border-style:solid;border-width:0 ${c().fold}px ${c().fold}px 0;border-color:transparent var(--k-ink) transparent transparent;filter:drop-shadow(0 0 1px #000)`}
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
              <div class="open k-round" />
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
                style={`${e.cls ? `--fx:0px;--fy:${e.hy}px;--fs:1;` : ''}position:absolute;left:${e.left}px;top:${e.y}px;width:${e.width}px;height:40px;display:flex;align-items:center;justify-content:space-between;font-size:17px;color:var(--k-ink-muted);letter-spacing:.5px`}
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
        style={`position:absolute;left:20px;top:${b().labelTop}px;width:${b().area.width - 40}px;display:flex;justify-content:space-between;font-size:17px;color:var(--k-ink-muted);letter-spacing:.5px`}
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
                    <div style="position:absolute;left:0;top:0;right:0;height:3px;background:var(--k-ink);opacity:.85" />
                  </Show>
                  <Show when={t.mark !== 'none'}>
                    <div style="position:absolute;right:3px;top:6px">
                      <Dot color={t.mark === 'pick' ? 'var(--k-pick)' : 'var(--k-reject)'} />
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
              <div class="sec" style={`position:absolute;top:${e.y}px;width:${b().area.width}px`}>
                {e.sec}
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
                      <div style="position:relative;width:48px;height:32px;overflow:hidden;background:var(--k-well);flex-shrink:0">
                        <Html html={scene} />
                      </div>
                    )}
                  </For>
                </div>
                <span style="flex:1;min-width:0;font-size:22px">{e.time}</span>
                <span style="font-size:18px;color:var(--k-ink-muted)">
                  {e.count}
                  <Show when={e.picked}>
                    {' · '}
                    <span style="color:var(--k-check)">{e.picked} PICK</span>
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
        style={`position:absolute;left:12px;top:${b().top}px;width:${cw()}px;display:grid;grid-template-columns:repeat(7,minmax(0,1fr));gap:4px;font-size:15px;color:var(--k-ink-muted);text-align:center;letter-spacing:1px`}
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
              style={`position:relative;height:${b().cellH}px;overflow:hidden;background:${c.inMonth ? 'var(--k-track)' : 'transparent'}`}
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

const nothing = () => {};

/** The playback menu's rows as a Menu: its settings with their values, and
 * what OK does. A row's id is its index, for touch to find it by. */
function menuOf(entries: readonly LibMenuEntry[]): Menu {
  const sections: Section[] = [];
  let open: Section | undefined;
  for (const entry of entries) {
    if ('sec' in entry) {
      open = { title: entry.sec, items: [] };
      sections.push(open);
      continue;
    }
    if (!open) {
      open = { items: [] };
      sections.push(open);
    }
    const { row } = entry;
    const id = String(entry.i);
    if (row.setting) {
      const setting: Setting = {
        term: 'setting',
        id,
        label: row.label,
        value:
          row.setting === 'on-off'
            ? { kind: 'on-off', on: row.value === 'ON' }
            : { kind: 'choices', choices: [{ name: row.value ?? '' }], index: 0 },
        disabled: row.dim,
        set: nothing,
      };
      open.items.push(setting);
      continue;
    }
    const action: Action = {
      term: 'action',
      id,
      label: row.label,
      detail: row.value || undefined,
      follows: row.cls === 'danger' ? 'destroys' : row.noChev ? 'done' : 'opens',
      disabled: row.dim,
      run: nothing,
    };
    open.items.push(action);
  }
  return { title: '', sections };
}

function MenuBody(props: { body: Extract<LibBody, { kind: 'menu' }> }) {
  const b = () => props.body;
  /* One Menu per drawing: the kit finds a row's index by its item. */
  const menu = menuOf(b().entries);
  return (
    <Area area={b().area}>
      <MenuView
        bare
        menu={menu}
        focus={b().cur < 0 ? null : String(b().cur)}
        scroll={b().scroll}
        eased={b().dy}
        moved={b().slide}
        legend={[]}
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
            style={`position:absolute;left:40px;top:${e().top + 130}px;width:${e().width - 80}px;text-align:center;font-size:22px;color:var(--k-ink-muted);line-height:1.4`}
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

/** What the heading shows at its right. */
function HeadNote(props: { head: LibHead }) {
  return (
    <>
      <Show when={props.head.stack}>
        {(stack) => (
          <span class="k-badge" data-t="grp">
            <GroupGlyph size={14} />
            {stack()}
          </span>
        )}
      </Show>
      <Show when={props.head.count}>
        <span>{props.head.count}</span>
      </Show>
      <Show when={props.head.position}>
        {(position) => <Counter at={position()[0]} of={position()[1]} />}
      </Show>
    </>
  );
}

/** The tabs as the kit's Places; a tap is resolved by the engine from the
 * place's `data-place`. */
function placesOf(active: number): Places {
  return {
    places: LIBRARY_TABS.map((tab, i) => ({
      name: tab.name,
      icon: () => <span innerHTML={tab.svg} />,
      apart: i === 3,
    })),
    index: active,
    set: nothing,
  };
}

function Chrome(props: { chrome: LibChrome }) {
  return (
    <Switch>
      <Match when={props.chrome.kind === 'rail' && (props.chrome as RailChrome)}>
        {(r) => (
          <div class={`pb-places pb-places-rail${r().float ? ` ${r().float}` : ''}`}>
            <PlacesRail places={placesOf(r().active)} room="full" focus={r().focus} />
          </div>
        )}
      </Match>
      <Match when={props.chrome.kind === 'tbar' && (props.chrome as TbarChrome)}>
        {(t) => (
          <div class={`pb-places pb-places-tabs${t().float ? ` ${t().float}` : ''}`}>
            <PlacesTabs
              places={placesOf(t().active)}
              focus={t().focus}
              note={<HeadNote head={t().head} />}
            />
          </div>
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
            {(head) => (
              <TitleBar title={head().title}>
                <HeadNote head={head()} />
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
