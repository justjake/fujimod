/* A Menu: its drawing, and the screen that moves the focus through it. */
import { For, Match, Show, Switch, createSignal } from 'solid-js';

import type { Key } from './keys';
import { CheckGlyph, Chevron, EditedDot, LegendBar, Stars } from './pieces';
import type { Presentation, Screen, Screens } from './screens';
import { focusable, type Item, type Legend, type Menu, type Setting } from './terms';
import { SliderValue, StripValue } from './values';

/** The room a menu has: the full screen (a page or a sheet), or a narrow
 * column beside a picture, which uses the smaller tier and draws a Setting's
 * value as a control on its row. */
export type Room = 'full' | 'column';

const METRICS: Record<Room, { title: number; legend: number; section: number; row: number }> = {
  full: { title: 48, legend: 44, section: 34, row: 57 },
  column: { title: 40, legend: 36, section: 28, row: 50 },
};

/** The rows' room on the camera's screen. */
const roomOf = (room: Room) => 480 - METRICS[room].title - METRICS[room].legend;

/** Each item's top and height, and the sections' headers, in order. */
function layout(menu: Menu, room: Room) {
  const { section: SECTION, row: ROW } = METRICS[room];
  const rows: { item: Item; top: number; height: number }[] = [];
  const heads: { title: string; note?: string; top: number }[] = [];
  let y = 0;
  for (const section of menu.sections) {
    if (section.title !== undefined) {
      heads.push({ title: section.title, note: section.note, top: y });
      y += SECTION;
    }
    for (const item of section.items) {
      const height =
        item.term === 'setting' && item.value.kind === 'figure' ? item.value.rows * ROW : ROW;
      rows.push({ item, top: y, height });
      y += height;
    }
  }
  return { rows, heads, height: y };
}

/** How a Setting's value is drawn in a room: as words (with a chevron when
 * it opens a panel), or as a control on the row. */
function drawing(item: Item, room: Room): 'words' | 'slider' | 'strip' | 'figure' {
  if (item.term !== 'setting') return 'words';
  const v = item.value;
  if (v.kind === 'figure') return 'figure';
  if (room !== 'column') return 'words';
  if (v.kind === 'steps') return 'slider';
  if (v.kind === 'choices' && (v.choices.some((c) => c.art) || v.choices.length <= 8))
    return 'strip';
  return 'words';
}

/** A row with artwork or a control takes the ring; only a plain text row
 * takes the accent stripe. */
const ringed = (item: Item, room: Room) =>
  (item.term !== 'fact' && item.icon !== undefined) || drawing(item, room) !== 'words';

export const itemId = (item: Item) => (item.term === 'fact' ? `fact:${item.label}` : item.id);

/** A Setting's value as words. */
function valueName(setting: Setting): string {
  const v = setting.value;
  switch (v.kind) {
    case 'choices':
      return v.choices[v.index]?.name ?? '';
    case 'steps':
      return String(v.steps[v.index]);
    case 'on-off':
      return v.on ? 'ON' : 'OFF';
    case 'text':
      return v.text;
    case 'rating':
      return v.count ? '' : 'NONE';
    case 'figure':
      return '';
  }
}

/** What a row shows at its right. Rows are keyed by their item, so a
 * changed item draws a new row. */
function RowValue(props: { item: Item; room: Room }) {
  return (
    <Switch>
      <Match
        when={
          drawing(props.item, props.room) === 'slider' &&
          props.item.term === 'setting' &&
          props.item.value.kind === 'steps' &&
          props.item
        }
      >
        {(setting) => {
          const v = () => setting().value as Extract<Setting['value'], { kind: 'steps' }>;
          return (
            <>
              <SliderValue
                count={v().steps.length}
                index={v().index}
                zero={v().zero ?? 0}
                set={(i) => !setting().disabled && setting().set(i)}
              />
              <span class="k-row-number">{valueName(setting())}</span>
            </>
          );
        }}
      </Match>
      <Match
        when={
          drawing(props.item, props.room) === 'strip' &&
          props.item.term === 'setting' &&
          props.item.value.kind === 'choices' &&
          props.item
        }
      >
        {(setting) => {
          const v = () => setting().value as Extract<Setting['value'], { kind: 'choices' }>;
          return (
            <StripValue
              choices={v().choices}
              index={v().index}
              set={(i) => !setting().disabled && setting().set(i)}
            />
          );
        }}
      </Match>
      <Match when={props.item.term === 'fact' && props.item}>
        {(fact) => <span>{fact().value}</span>}
      </Match>
      <Match when={props.item.term === 'action' && props.item}>
        {(action) => (
          <>
            <Show when={action().detail}>
              <span
                class="k-detail"
                data-quiet={action().quiet ? '' : undefined}
                data-current={action().current ? '' : undefined}
                data-warns={action().warns ? '' : undefined}
              >
                {action().detail}
                {action().current ? ' ✓' : ''}
              </span>
            </Show>
            <Show when={action().checked}>
              <span class="k-check k-round">
                <CheckGlyph size={18} />
              </span>
            </Show>
            <Show when={action().follows === 'opens'}>
              <Chevron />
            </Show>
          </>
        )}
      </Match>
      <Match when={props.item.term === 'setting' && props.item}>
        {(setting) => {
          const v = () => setting().value;
          const rating = () => {
            const value = v();
            return value.kind === 'rating' && value.count > 0 ? value : undefined;
          };
          return (
            <>
              <Show when={rating()}>{(r) => <Stars count={r().count} max={r().max} />}</Show>
              <span>{valueName(setting())}</span>
              <Show when={v().kind === 'choices' || v().kind === 'steps'}>
                <Chevron />
              </Show>
            </>
          );
        }}
      </Match>
    </Switch>
  );
}

/** An Editor's row: its drawing across its rows, its name at the top. */
function FigureRow(props: {
  setting: Setting;
  focused: boolean;
  inside: boolean;
  height: number;
  touch?: () => void;
}) {
  const v = () => props.setting.value as Extract<Setting['value'], { kind: 'figure' }>;
  return (
    <div
      class="k-row k-row-figure"
      aria-label={props.setting.label}
      data-focus={props.focused ? '' : undefined}
      data-inside={props.inside ? '' : undefined}
      data-ring=""
      style={{ height: `${props.height}px` }}
      onPointerDown={() => props.touch?.()}
    >
      <span class="k-figure-name">{props.setting.label}</span>
      <div class="k-figure">{v().draw({ focused: props.focused, inside: props.inside })}</div>
    </div>
  );
}

function Row(props: {
  item: Item;
  /** Its place among the menu's items, for touch to find it by. */
  index: number;
  room: Room;
  focused: boolean;
  tap?: () => void;
  touch?: () => void;
}) {
  const icon = () => (props.item.term === 'fact' ? undefined : props.item.icon);
  /* In a column a Setting with artwork shows the artwork for its name. */
  const named = () => props.room !== 'column' || !icon() || props.item.term !== 'setting';
  return (
    <div
      class="k-row"
      aria-label={props.item.label}
      data-i={props.index}
      data-focus={props.focused ? '' : undefined}
      data-ring={ringed(props.item, props.room) ? '' : undefined}
      data-control={drawing(props.item, props.room) !== 'words' ? '' : undefined}
      onPointerDown={() => props.touch?.()}
      data-dim={props.item.term !== 'fact' && props.item.disabled ? '' : undefined}
      data-destroys={
        props.item.term === 'action' && props.item.follows === 'destroys' ? '' : undefined
      }
      data-fact={props.item.term === 'fact' ? '' : undefined}
      onClick={() => props.tap?.()}
    >
      <span class="k-row-label">
        <Show when={icon()}>{(draw) => <span class="k-row-icon">{draw()()}</span>}</Show>
        <Show when={named()}>{props.item.label}</Show>
        <Show when={props.item.term === 'setting' && props.item.edited}>
          <EditedDot />
        </Show>
      </span>
      <span class="k-row-value">
        <RowValue item={props.item} room={props.room} />
      </span>
    </div>
  );
}

/** Dragging the rows: the scroll follows the finger while it is down, and
 * `end` gets where it stopped. A drag is not a tap. */
function createDrag(scroll: () => number, end: (scroll: number) => void, content: () => number) {
  const [offset, setOffset] = createSignal(0);
  let dragged = false;
  let element: HTMLElement | undefined;
  const limit = (to: number) =>
    Math.max(0, Math.min(Math.max(0, content() - (element?.clientHeight ?? 0)), to));
  const attach = (el: HTMLElement) => {
    element = el;
    let start: { y: number; id: number; scale: number } | null = null;
    el.addEventListener('pointerdown', (event) => {
      const box = el.getBoundingClientRect();
      start = { y: event.clientY, id: event.pointerId, scale: box.height / el.clientHeight || 1 };
      dragged = false;
    });
    el.addEventListener('pointermove', (event) => {
      if (!start || event.pointerId !== start.id) return;
      const dy = (event.clientY - start.y) / start.scale;
      if (!dragged && Math.abs(dy) < 8) return;
      dragged = true;
      setOffset(dy);
    });
    const finish = (event: PointerEvent) => {
      if (!start || event.pointerId !== start.id) return;
      start = null;
      if (dragged) end(limit(scroll() - offset()));
      setOffset(0);
    };
    el.addEventListener('pointerup', finish);
    el.addEventListener('pointercancel', finish);
    /* The click that ends a drag is not a tap. */
    el.addEventListener(
      'click',
      (event) => {
        if (dragged) event.stopPropagation();
        dragged = false;
      },
      true,
    );
  };
  return {
    attach,
    scroll: () => limit(scroll() - offset()),
  };
}

/** A Menu's drawing: a title bar, its sections and rows scrolled to keep
 * the focus in view, and its Legend as a footer. */
export function MenuView(props: {
  menu: Menu;
  focus: string | null;
  scroll: number;
  legend: Legend;
  /** At the title's right when the menu has no scope: "3/12". */
  counter?: [number, number];
  /** Sized to its rows, as in a dialog, rather than filling its room. */
  fit?: boolean;
  /** A note at the title's right, before the counter. */
  note?: string;
  send?: (key: Key) => void;
  /** A tap on an item that can take the focus. */
  tap?: (id: string) => void;
  /** A tap on one of the scope's names. */
  tapScope?: (index: number) => void;
  /** A drag on the rows ended at this scroll. */
  scrolled?: (scroll: number) => void;
  /** A finger came down on an item that can take the focus. */
  touch?: (id: string) => void;
  room?: Room;
  /** The Editor the keys are inside. */
  inside?: string | null;
  /** How far the rows moved since the last drawing, for a theme to ease. */
  eased?: number;
  /** The focus moved from another row. */
  moved?: boolean;
  /** The screen draws the title bar itself. */
  untitled?: boolean;
  /** The screen's own touch handling scrolls the rows; no drag here. */
  still?: boolean;
}) {
  const room = () => props.room ?? 'full';
  const laid = () => layout(props.menu, room());
  const drag = createDrag(
    () => props.scroll,
    (to) => props.scrolled?.(to),
    () => laid().height,
  );
  return (
    <div
      class={`k-menu k-room-${room()} ${props.fit ? 'k-menu-fit' : ''}`}
      data-moved={props.moved ? '' : undefined}
    >
      <Show when={!props.untitled}>
        <div class="k-title">
          <span class="k-title-lead">
            <span class="k-title-group">
              <Show when={props.menu.badge}>
                <span class="k-title-badge">{props.menu.badge}</span>
              </Show>
              <span class="k-title-text">{props.menu.title}</span>
              <Show when={props.menu.scope}>
                {(scope) => (
                  <span class="k-scope">
                    <For each={scope().names}>
                      {(name, i) => (
                        <span
                          data-scope={i()}
                          data-on={i() === scope().index ? '' : undefined}
                          onClick={() => props.tapScope?.(i())}
                        >
                          {name}
                        </span>
                      )}
                    </For>
                  </span>
                )}
              </Show>
            </span>
          </span>
          <Show when={props.note}>
            <span class="k-title-note">{props.note}</span>
          </Show>
          <Show when={props.counter}>
            {(counter) => (
              <span class="k-counter">
                <b>{counter()[0]}</b>
                <i>/{counter()[1]}</i>
              </span>
            )}
          </Show>
        </div>
      </Show>
      <div
        class="k-rows"
        style={props.fit ? { height: `${laid().height}px` } : undefined}
        ref={(el) => {
          if (!props.still) drag.attach(el);
        }}
      >
        <div
          class="k-rows-inner"
          data-scroll=""
          data-eased={props.eased ? '' : undefined}
          style={{
            transform: `translateY(${-drag.scroll()}px)`,
            '--k-scroll': `${drag.scroll()}px`,
            ...(props.eased ? { '--dy': `${props.eased}px` } : {}),
          }}
        >
          <For each={props.menu.sections}>
            {(section) => (
              <>
                <Show when={section.title !== undefined}>
                  <div class="k-section">
                    <span>{section.title}</span>
                    <span>{section.note}</span>
                  </div>
                </Show>
                <For each={section.items}>
                  {(item) => (
                    <Show
                      when={item.term === 'setting' && item.value.kind === 'figure' && item}
                      fallback={
                        <Row
                          item={item}
                          index={laid().rows.findIndex((r) => itemId(r.item) === itemId(item))}
                          room={room()}
                          focused={itemId(item) === props.focus}
                          tap={focusable(item) ? () => props.tap?.(itemId(item)) : undefined}
                          touch={focusable(item) ? () => props.touch?.(itemId(item)) : undefined}
                        />
                      }
                    >
                      {(figure) => (
                        <FigureRow
                          setting={figure()}
                          focused={itemId(item) === props.focus}
                          inside={props.inside === itemId(item)}
                          height={
                            laid().rows.find((r) => itemId(r.item) === itemId(item))?.height ??
                            METRICS[room()].row
                          }
                          touch={() => props.touch?.(itemId(item))}
                        />
                      )}
                    </Show>
                  )}
                </For>
              </>
            )}
          </For>
        </div>
        <Show when={laid().height === 0}>
          <div class="k-row" data-dim="">
            NONE
          </div>
        </Show>
      </div>
      <Show when={props.legend.length}>
        <LegendBar legend={props.legend} send={props.send} />
      </Show>
    </div>
  );
}

/** The rows' scroll that keeps the focused item in view, moving from
 * `scroll` only as far as it must, with a row of context where there is
 * one. */
export function followFocus(
  menu: Menu,
  focus: string | null,
  scroll: number,
  room: Room = 'full',
): number {
  const { section: SECTION, row: ROW } = METRICS[room];
  const ROOM = roomOf(room);
  const laid = layout(menu, room);
  const row = laid.rows.find((r) => itemId(r.item) === focus);
  const max = Math.max(0, laid.height - ROOM);
  if (!row) return Math.min(scroll, max);
  let next = scroll;
  if (row.top - SECTION < next) next = row.top - SECTION;
  if (row.top + row.height + ROW / 2 > next + ROOM) next = row.top + row.height + ROW / 2 - ROOM;
  /* A row taller than the room shows its top. */
  if (row.height > ROOM - ROW) next = Math.min(next, row.top);
  return Math.max(0, Math.min(max, next));
}

/** The items the rows show whole at `scroll`, as followFocus keeps them. */
export function visibleAt(menu: Menu, scroll: number, room: Room = 'full'): Item[] {
  const { section: SECTION, row: ROW } = METRICS[room];
  const ROOM = roomOf(room);
  return layout(menu, room)
    .rows.filter(
      (r) => Math.max(0, r.top - SECTION) >= scroll && r.top + r.height + ROW / 2 <= scroll + ROOM,
    )
    .map((r) => r.item);
}

/** Steps a Setting by one; false when it has no steps. */
export function stepSetting(setting: Setting, by: 1 | -1): boolean {
  const v = setting.value;
  if (setting.disabled) return false;
  switch (v.kind) {
    case 'choices':
    case 'steps': {
      const count = v.kind === 'choices' ? v.choices.length : v.steps.length;
      const next = Math.max(0, Math.min(count - 1, v.index + by));
      if (next !== v.index) setting.set(next);
      return true;
    }
    case 'rating':
      setting.set(Math.max(0, Math.min(v.max, v.count + by)));
      return true;
    case 'on-off':
      setting.set(!v.on);
      return true;
    case 'text':
    case 'figure':
      return false;
  }
}

export interface MenuScreenOptions {
  screens: Screens;
  declare: () => Menu;
  presentation?: Presentation;
  /** The item the focus starts on. */
  start?: string;
  /** Keys the screen answers before the menu's own, given the focused item. */
  keys?: (key: Key, item: Item | undefined) => boolean;
  /** Legend entries before the menu's own. */
  legend?: (item: Item | undefined) => Legend;
  /** OK on a Setting with choices or steps; the kit's panel of choices
   * unless the screen opens its own. */
  choose?: (setting: Setting) => void;
  /** OK on a text Setting. */
  editText?: (setting: Setting) => void;
  /** Shows "3/12" at the title's right. */
  counter?: boolean;
  room?: Room;
  /** The item in focus changed. */
  focused?: (item: Item | undefined) => void;
}

/** A screen that moves the focus through a declared Menu. ▲▼ move, ◀▶ step
 * the focused Setting, OK opens or acts, BACK closes. */
export function menuScreen(o: MenuScreenOptions): Screen {
  const items = () => o.declare().sections.flatMap((section) => section.items);
  const stops = () => items().filter(focusable);
  const room = o.room ?? 'full';
  /** The Editor the keys are inside. */
  const [inside, setInside] = createSignal<string | null>(null);
  const [focusId, setFocus] = createSignal<string | null>(o.start ?? null);
  const focused = () => {
    const all = stops();
    return all.find((item) => itemId(item) === focusId()) ?? all[0];
  };
  const setFocusId = (id: string) => {
    setFocus(id);
    /* The signal shows the write only after the flush: report the item by
       its id. */
    o.focused?.(stops().find((item) => itemId(item) === id));
  };
  let scroll = 0;
  /* A drag sets the scroll the focus is followed from. */
  const [dragged, setDragged] = createSignal(0);
  const scrollFor = () => {
    dragged();
    const item = focused();
    scroll = followFocus(o.declare(), item ? itemId(item) : null, scroll, room);
    return scroll;
  };
  /* A drag leaves the focus on the first item it shows whole. */
  const scrolled = (to: number) => {
    const menu = o.declare();
    const visible = visibleAt(menu, to, room).filter(focusable);
    scroll = to;
    setDragged((n) => n + 1);
    if (visible[0]) setFocusId(itemId(visible[0]));
  };
  const move = (by: 1 | -1) => {
    const all = stops();
    const current = focused();
    /* Each declaration makes new items: find the focus by its id. */
    const at = current ? all.findIndex((item) => itemId(item) === itemId(current)) : 0;
    const next = all[Math.max(0, Math.min(all.length - 1, at + by))];
    if (next) setFocusId(itemId(next));
  };
  const openChoices = (setting: Setting) =>
    o.choose ? o.choose(setting) : o.screens.push(choicesScreen(o.screens, setting, room));
  const activate = (item: Item | undefined): boolean => {
    if (!item || item.term === 'fact' || item.disabled) return item !== undefined;
    if (item.term === 'action') {
      item.run();
      return true;
    }
    switch (item.value.kind) {
      case 'choices':
      case 'steps':
        openChoices(item);
        return true;
      case 'on-off':
        item.set(!item.value.on);
        return true;
      case 'rating':
        item.set(item.value.count >= item.value.max ? 0 : item.value.count + 1);
        return true;
      case 'text':
        o.editText?.(item);
        return true;
      case 'figure':
        setInside(item.id);
        return true;
    }
  };
  const legend = (): Legend => {
    const item = focused();
    if (inside() && item?.term === 'setting' && item.value.kind === 'figure')
      return [...item.value.legend, { cap: 'ok', label: 'DONE' }];
    if (item?.term === 'setting' && item.value.kind === 'figure')
      return [
        ...(o.legend?.(item) ?? []),
        { cap: 'ok', label: 'ADJUST' },
        { cap: 'back', label: 'BACK' },
      ];
    const own: Legend = [];
    if (item?.term === 'setting' && item.value.kind !== 'text')
      own.push({ cap: 'left-right', label: 'CHANGE' });
    if (
      item?.term === 'setting' &&
      (item.value.kind === 'choices' || item.value.kind === 'steps') &&
      drawing(item, room) === 'words'
    )
      own.push({ cap: 'ok', label: 'OPEN' });
    else if (item?.term === 'action')
      own.push({ cap: 'ok', label: item.follows === 'opens' ? 'OPEN' : 'SELECT' });
    return [...(o.legend?.(item) ?? []), ...own, { cap: 'back', label: 'BACK' }];
  };
  return {
    presentation: o.presentation ?? 'page',
    legend,
    key: (key) => {
      const item = focused();
      if (inside()) {
        if (key === 'ok' || key === 'back') setInside(null);
        else if (item?.term === 'setting' && item.value.kind === 'figure') item.value.key(key);
        return true;
      }
      if (o.keys?.(key, item)) return true;
      const menu = o.declare();
      switch (key) {
        case 'up':
        case 'down':
          move(key === 'down' ? 1 : -1);
          return true;
        case 'front-':
        case 'front+':
          if (!menu.scope) return false;
          menu.scope.set(
            (menu.scope.index + (key === 'front+' ? 1 : -1) + menu.scope.names.length) %
              menu.scope.names.length,
          );
          return true;
        case 'left':
        case 'right':
          if (item?.term === 'setting' && stepSetting(item, key === 'right' ? 1 : -1)) return true;
          if (key === 'right' && item?.term === 'action' && item.follows === 'opens')
            return activate(item);
          if (key === 'left') o.screens.pop();
          return key === 'left';
        case 'ok':
          return activate(item);
        default:
          return false;
      }
    },
    view: () => {
      const all = stops();
      const item = focused();
      return (
        <MenuView
          menu={o.declare()}
          focus={item ? itemId(item) : null}
          scroll={scrollFor()}
          legend={legend()}
          counter={
            o.counter && item
              ? [all.findIndex((i) => itemId(i) === itemId(item)) + 1, all.length]
              : undefined
          }
          room={room}
          send={o.screens.press}
          tap={(id) => {
            setFocusId(id);
            /* In a column a tap focuses a control's row; its control takes
               the touch itself. */
            const item = focused();
            if (item && drawing(item, room) !== 'words') return;
            activate(item);
          }}
          touch={(id) => {
            if (inside() !== id) setInside(null);
            setFocusId(id);
          }}
          inside={inside()}
          tapScope={(index) => o.declare().scope?.set(index)}
          scrolled={scrolled}
        />
      );
    },
  };
}

/** The panel of choices for a Setting: the choice under the cursor is
 * previewed, OK sets it, BACK leaves the value as it was. */
export function choicesScreen(screens: Screens, setting: Setting, room: Room = 'full'): Screen {
  const v = setting.value;
  const choices =
    v.kind === 'choices'
      ? v.choices
      : v.kind === 'steps'
        ? v.steps.map((step) => ({ name: String(step), art: undefined }))
        : [];
  const names = choices.map((c) => c.name);
  const start = v.kind === 'choices' || v.kind === 'steps' ? v.index : 0;
  const [cursor, setCursor] = createSignal(start);
  const menu = (): Menu => ({
    title: setting.label,
    sections: [
      {
        items: choices.map((choice, i) => ({
          term: 'action' as const,
          id: `choice:${i}`,
          label: choice.name,
          icon: choice.art,
          checked: i === start,
          follows: 'done' as const,
          run: () => {
            setting.preview?.(null);
            setting.set(i);
            screens.pop();
          },
        })),
      },
    ],
  });
  const inner = menuScreen({
    screens,
    declare: menu,
    presentation: 'sheet',
    start: `choice:${start}`,
    counter: true,
    room,
    keys: (key) => {
      if (key === 'up' || key === 'down') {
        const next = Math.max(0, Math.min(names.length - 1, cursor() + (key === 'down' ? 1 : -1)));
        setCursor(next);
        setting.preview?.(next);
        return false;
      }
      if (key === 'back' || key === 'left') {
        setting.preview?.(null);
        screens.pop();
        return true;
      }
      return false;
    },
  });
  return room === 'column' ? { ...inner, width: 360 } : inner;
}
