/* A Menu: its drawing, and the screen that moves the focus through it. */
import { For, Match, Show, Switch, createSignal } from 'solid-js';

import type { Key } from './keys';
import { CheckGlyph, Chevron, EditedDot, LegendBar, Stars } from './pieces';
import type { Presentation, Screen, Screens } from './screens';
import { focusable, type Item, type Legend, type Menu, type Setting } from './terms';

const TITLE = 48;
const LEGEND = 44;
const SECTION = 34;
const ROW = 57;
/** The rows' room on the camera's screen. */
const ROOM = 480 - TITLE - LEGEND;

/** Each item's top and height, and the sections' headers, in order. */
function layout(menu: Menu) {
  const rows: { item: Item; top: number }[] = [];
  const heads: { title: string; note?: string; top: number }[] = [];
  let y = 0;
  for (const section of menu.sections) {
    if (section.title !== undefined) {
      heads.push({ title: section.title, note: section.note, top: y });
      y += SECTION;
    }
    for (const item of section.items) {
      rows.push({ item, top: y });
      y += ROW;
    }
  }
  return { rows, heads, height: y };
}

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
  }
}

/** What a row shows at its right. Rows are keyed by their item, so a
 * changed item draws a new row. */
function RowValue(props: { item: Item }) {
  return (
    <Switch>
      <Match when={props.item.term === 'fact' && props.item}>
        {(fact) => <span>{fact().value}</span>}
      </Match>
      <Match when={props.item.term === 'action' && props.item}>
        {(action) => (
          <>
            <Show when={action().detail}>
              <span>{action().detail}</span>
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

function Row(props: { item: Item; focused: boolean; tap?: () => void }) {
  return (
    <div
      class="k-row"
      data-focus={props.focused ? '' : undefined}
      data-dim={props.item.term !== 'fact' && props.item.disabled ? '' : undefined}
      data-destroys={
        props.item.term === 'action' && props.item.follows === 'destroys' ? '' : undefined
      }
      data-fact={props.item.term === 'fact' ? '' : undefined}
      onClick={() => props.tap?.()}
    >
      <span class="k-row-label">
        {props.item.label}
        <Show when={props.item.term === 'setting' && props.item.edited}>
          <EditedDot />
        </Show>
      </span>
      <span class="k-row-value">
        <RowValue item={props.item} />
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
}) {
  const laid = () => layout(props.menu);
  const drag = createDrag(
    () => props.scroll,
    (to) => props.scrolled?.(to),
    () => laid().height,
  );
  return (
    <div class={`k-menu ${props.fit ? 'k-menu-fit' : ''}`}>
      <div class="k-title">
        <span class="k-title-text">{props.menu.title}</span>
        <Show when={props.note}>
          <span class="k-title-note">{props.note}</span>
        </Show>
        <Show
          when={props.menu.scope}
          fallback={
            <Show when={props.counter}>
              {(counter) => (
                <span class="k-counter">
                  <b>{counter()[0]}</b>
                  <i>/{counter()[1]}</i>
                </span>
              )}
            </Show>
          }
        >
          {(scope) => (
            <span class="k-scope">
              <For each={scope().names}>
                {(name, i) => (
                  <span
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
      </div>
      <div
        class="k-rows"
        style={props.fit ? { height: `${laid().height}px` } : undefined}
        ref={drag.attach}
      >
        <div class="k-rows-inner" style={{ transform: `translateY(${-drag.scroll()}px)` }}>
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
                    <Row
                      item={item}
                      focused={itemId(item) === props.focus}
                      tap={focusable(item) ? () => props.tap?.(itemId(item)) : undefined}
                    />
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
      <LegendBar legend={props.legend} send={props.send} />
    </div>
  );
}

/** The rows' scroll that keeps the focused item in view, moving from
 * `scroll` only as far as it must, with a row of context where there is
 * one. */
export function followFocus(menu: Menu, focus: string | null, scroll: number): number {
  const laid = layout(menu);
  const row = laid.rows.find((r) => itemId(r.item) === focus);
  const max = Math.max(0, laid.height - ROOM);
  if (!row) return Math.min(scroll, max);
  let next = scroll;
  if (row.top - SECTION < next) next = row.top - SECTION;
  if (row.top + ROW + ROW / 2 > next + ROOM) next = row.top + ROW + ROW / 2 - ROOM;
  return Math.max(0, Math.min(max, next));
}

/** The items the rows show whole at `scroll`, as followFocus keeps them. */
export function visibleAt(menu: Menu, scroll: number): Item[] {
  return layout(menu)
    .rows.filter(
      (r) => Math.max(0, r.top - SECTION) >= scroll && r.top + ROW + ROW / 2 <= scroll + ROOM,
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
}

/** A screen that moves the focus through a declared Menu. ▲▼ move, ◀▶ step
 * the focused Setting, OK opens or acts, BACK closes. */
export function menuScreen(o: MenuScreenOptions): Screen {
  const items = () => o.declare().sections.flatMap((section) => section.items);
  const stops = () => items().filter(focusable);
  const [focusId, setFocusId] = createSignal<string | null>(o.start ?? null);
  const focused = () => {
    const all = stops();
    return all.find((item) => itemId(item) === focusId()) ?? all[0];
  };
  let scroll = 0;
  /* A drag sets the scroll the focus is followed from. */
  const [dragged, setDragged] = createSignal(0);
  const scrollFor = () => {
    dragged();
    const item = focused();
    scroll = followFocus(o.declare(), item ? itemId(item) : null, scroll);
    return scroll;
  };
  /* A drag leaves the focus on the first item it shows whole. */
  const scrolled = (to: number) => {
    const menu = o.declare();
    const visible = visibleAt(menu, to).filter(focusable);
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
    o.choose ? o.choose(setting) : o.screens.push(choicesScreen(o.screens, setting));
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
    }
  };
  const legend = (): Legend => {
    const item = focused();
    const own: Legend = [];
    if (item?.term === 'setting' && item.value.kind !== 'text')
      own.push({ cap: 'left-right', label: 'CHANGE' });
    if (item?.term === 'setting' && (item.value.kind === 'choices' || item.value.kind === 'steps'))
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
          send={o.screens.press}
          tap={(id) => {
            setFocusId(id);
            activate(focused());
          }}
          tapScope={(index) => o.declare().scope?.set(index)}
          scrolled={scrolled}
        />
      );
    },
  };
}

/** The panel of choices for a Setting: the choice under the cursor is
 * previewed, OK sets it, BACK leaves the value as it was. */
export function choicesScreen(screens: Screens, setting: Setting): Screen {
  const v = setting.value;
  const names =
    v.kind === 'choices'
      ? v.choices.map((c) => c.name)
      : v.kind === 'steps'
        ? v.steps.map(String)
        : [];
  const start = v.kind === 'choices' || v.kind === 'steps' ? v.index : 0;
  const [cursor, setCursor] = createSignal(start);
  const menu = (): Menu => ({
    title: setting.label,
    sections: [
      {
        items: names.map((name, i) => ({
          term: 'action' as const,
          id: `choice:${i}`,
          label: name,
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
  return inner;
}
