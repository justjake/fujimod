/* Playback's menus, declared in the kit's terms from the engine's rows. The
   engine still decides what each key does and where its cursor is; the kit
   draws the menu over the view it was opened from. */
import { Show, createSignal } from 'solid-js';

import { DrawerView, type Tool, type ToolIcon } from '../../../design/kit/drawer';
import { QuestionView } from '../../../design/kit/question';

import { followFocus, itemId, MenuView, visibleAt } from '../../../design/kit/menu';
import type { Key, Keycap } from '../../../design/kit/keys';
import type { Item, Legend, Menu, Section } from '../../../design/kit/terms';
import type { ListRow, PlaybackEngine } from './engine';
import { fileKind, fno, mb } from './sample-card';
import { CUSTOM_SLOTS, HINT_SLOTS, type HintSlotId, type ViewName } from './types';

const nothing = () => {};

/** One of the engine's rows as an item. */
function rowItem(row: ListRow, index: number): Item {
  const id = `row:${index}`;
  const value = row.value ?? '';
  const disabled = Boolean(row.dim);
  if (value === 'ON' || value === 'OFF')
    return {
      term: 'setting',
      id,
      label: row.label,
      value: { kind: 'on-off', on: value === 'ON' },
      disabled,
      set: nothing,
    };
  if (/^[★☆]+$/.test(value))
    return {
      term: 'setting',
      id,
      label: row.label,
      value: { kind: 'rating', count: value.split('★').length - 1, max: 5 },
      disabled,
      set: nothing,
    };
  return {
    term: 'action',
    id,
    label: row.label,
    detail: value || undefined,
    follows: row.cls === 'danger' ? 'destroys' : row.noChev ? 'done' : 'opens',
    disabled,
    run: nothing,
  };
}

/** One of the frame's rows as a drawer tool. */
function tool(row: ListRow, index: number): Tool {
  const named: Record<string, [ToolIcon, string]> = {
    pick: ['pick', 'PICK'],
    rate: ['rating', 'RATING'],
    protect: ['protect', 'PROTECT'],
    reject: ['reject', 'REJECT'],
    edit: ['edit', 'EDIT'],
    versions: ['versions', 'VERSIONS'],
    load: ['recipe', 'RECIPE'],
    send: ['send', 'SEND'],
    grouped: ['menu', 'GROUPED'],
  };
  const stock: Record<string, [ToolIcon, string]> = {
    RESIZE: ['resize', 'RESIZE'],
    'SAVE STILL': ['still', 'STILL'],
    'MOVIE TRIM': ['trim', 'TRIM'],
  };
  const [icon, label] = (row.a === 'stock' ? stock[row.label] : named[row.a ?? '']) ?? [
    'menu',
    row.label,
  ];
  return {
    id: `row:${index}`,
    icon,
    label,
    on: row.value === 'ON',
    stars: row.a === 'rate' ? (row.value ?? '').split('★').length - 1 : undefined,
    disabled: Boolean(row.dim),
  };
}

/** The engine's rows, parted at their section rows. */
function sections(rows: ListRow[]): Section[] {
  const out: Section[] = [{ items: [] }];
  let index = 0;
  for (const row of rows) {
    if (row.sec) out.push({ title: row.sec, items: [] });
    else out[out.length - 1].items.push(rowItem(row, index++));
  }
  return out.filter((section) => section.items.length || section.title);
}

const CAPS: Record<HintSlotId, Keycap> = {
  lr: 'left-right',
  ud: 'up-down',
  ok: 'ok',
  disp: 'back',
  rd: 'rear',
  rp: 'rear-push',
  fd: 'front',
  q: 'q',
  fn: 'fn',
  ael: 'ael',
  afl: 'afl',
  erase: 'erase',
};

/** What each key does now, as the engine names it. */
export function engineLegend(engine: PlaybackEngine): Legend {
  const hints = engine.currentHints();
  const seen = new Set<string>();
  return HINT_SLOTS.flatMap(([slot]) => {
    const label = hints[slot]?.toUpperCase();
    /* Two keys that do the same thing show once. */
    if (!label || seen.has(label)) return [];
    seen.add(label);
    return [{ cap: CAPS[slot], label }];
  });
}

/** A menu view: what it declares, how it is presented, its cursor. A
 * dialog is asked as a Question, its rows the answers. */
interface MenuOver {
  menu: Menu;
  focus: number;
  presentation: 'sheet' | 'dialog' | 'drawer';
  /** A drawer's tools, and its stars while RATING is open. */
  tools?: Tool[];
  rating?: number;
  width: number;
  note?: string;
  counter?: boolean;
  message?: string;
}

/** The menu the engine's view shows, if it is one. */
export function menuOver(engine: PlaybackEngine, view: ViewName): MenuOver | null {
  const st = engine.st;
  switch (view) {
    case 'qpage': {
      const p = st.photo;
      if (!p) return null;
      const group = st.qGroup ?? (st.qFrom !== 'lib' && st.inGroup ? st.inGroup : null);
      const title = p.type === 'movie' ? 'THIS CLIP' : 'THIS FRAME';
      const versioned = engine.hasVersionScope(p);
      const names = [...(versioned ? ['VERSION'] : []), 'FRAME', ...(group ? ['GROUP'] : [])];
      return {
        menu: {
          title,
          sections: sections(engine.qItems(p)),
          scope: names.length > 1 ? { names, index: versioned ? 1 : 0, set: nothing } : undefined,
        },
        focus: st.q,
        presentation: 'drawer',
        tools: engine.qRows(p).map(tool),
        rating: st.qRate ? p.rating : undefined,
        width: 720,
      };
    }
    case 'actions': {
      const g = st.act.g;
      if (!g || !engine.isDrawer('actions')) return null;
      const canFrame = Boolean(st.act.frame || (st.act.from === 'single' && st.inGroup));
      return {
        menu: {
          title: 'THIS GROUP',
          sections: sections(engine.actionItems(g)),
          scope: canFrame ? { names: ['FRAME', 'GROUP'], index: 1, set: nothing } : undefined,
        },
        focus: st.act.cur,
        presentation: 'sheet',
        width: 440,
        counter: !canFrame,
      };
    }
    case 'picker': {
      const pick = st.pick;
      const spec = pick && engine.settingSpec(pick.k);
      if (!pick || !spec) return null;
      const current = engine.S[pick.k];
      return {
        menu: {
          title: spec.title,
          sections: [
            {
              items: spec.opts.map((o, i) => ({
                term: 'action' as const,
                id: `row:${i}`,
                label: o.label,
                checked: o.v === current,
                follows: 'done' as const,
                run: nothing,
              })),
            },
          ],
        },
        focus: pick.cur,
        presentation: 'sheet',
        width: 360,
        counter: true,
      };
    }
    case 'slotpick': {
      const slot = st.slot;
      if (!slot) return null;
      return {
        menu: {
          title: `SAVE "${slot.recipe.toUpperCase()}"`,
          sections: [
            {
              items: CUSTOM_SLOTS.map((k, i) => {
                const now = engine.liveSlots[k];
                return {
                  term: 'action' as const,
                  id: `row:${i}`,
                  label: k,
                  detail: now || 'EMPTY',
                  checked: now === slot.recipe,
                  follows: 'done' as const,
                  run: nothing,
                };
              }),
            },
          ],
        },
        focus: slot.cur,
        presentation: 'sheet',
        width: 440,
        counter: true,
      };
    }
    case 'erase': {
      const e = st.er;
      const message = e.p
        ? `ERASE ${fno(e.p)}?\n${fileKind(e.p)} · ${(e.p.jpeg ? 13 : 0) + (e.p.raw ? 24 : 0)} MB`
        : e.g
          ? `ERASE FROM ${e.g.label}?\n${engine.gFrames(e.g).length} FRAMES`
          : '';
      return {
        menu: { title: 'ERASE', sections: sections(engine.eraseRows(e)) },
        focus: e.cur,
        presentation: 'dialog',
        width: 480,
        message,
      };
    }
    case 'purge': {
      const rejects = engine.rejects();
      return {
        menu: { title: 'ERASE REJECTS', sections: sections(engine.purgeRows(rejects)) },
        focus: st.purge,
        presentation: 'dialog',
        width: 480,
        message: `ERASE ${rejects.length} REJECTS?\n${mb(rejects)} MB · CANNOT BE UNDONE`,
      };
    }
    default:
      return null;
  }
}

/** The kit's drawing of the engine's menu view over the view under it. A
 * tap on a row chooses it, a tap beside the menu goes back, and a drag
 * scrolls the rows. */
export function MenuOverView(props: {
  over: MenuOver;
  engine: PlaybackEngine;
  legend: Legend;
  send: (key: Key) => void;
}) {
  let scroll = 0;
  /* A drag sets the scroll the focus is followed from. */
  const [dragged, setDragged] = createSignal(0);
  const focus = () => `row:${props.over.focus}`;
  const followed = () => {
    dragged();
    return (scroll = followFocus(props.over.menu, focus(), scroll));
  };
  const items = () => props.over.menu.sections.flatMap((section) => section.items);
  const count = () => items().length;
  const indexOf = (id: string) => Number(id.slice('row:'.length));
  const scrolled = (to: number) => {
    scroll = to;
    setDragged((n) => n + 1);
    const first = visibleAt(props.over.menu, to)[0];
    if (first) props.engine.focusRow(indexOf(itemId(first)));
  };
  const tapScope = (index: number) => {
    const scope = props.over.menu.scope;
    if (scope && index !== scope.index) props.send(index < scope.index ? 'front-' : 'front+');
  };
  return (
    <Show
      when={props.over.presentation !== 'drawer'}
      fallback={
        <div class="k-layer">
          {/* The picture stays in view; a tap on it lowers the drawer. */}
          <div style={{ position: 'absolute', inset: '0' }} onClick={() => props.send('back')} />
          <DrawerView
            title={props.over.menu.title}
            scope={props.over.menu.scope}
            tools={props.over.tools ?? []}
            focus={props.over.focus}
            rating={props.over.rating}
            legend={props.legend}
            send={props.send}
            tap={(i) => props.engine.chooseRow(i)}
            tapStar={(n) => props.engine.rateShown(n)}
            tapScope={tapScope}
          />
        </div>
      }
    >
      <div class="k-layer">
        <div class="k-scrim" onClick={() => props.send('back')} />
        <Show
          when={props.over.presentation === 'sheet'}
          fallback={
            <div class="k-dialog">
              <QuestionView
                question={{
                  title: props.over.menu.title,
                  message: props.over.message ?? '',
                  answers: items().map((item) => ({
                    label: item.label,
                    destroys: item.term === 'action' && item.follows === 'destroys',
                    run: nothing,
                  })),
                  safe: 0,
                }}
                focus={props.over.focus}
                dim={(i) => {
                  const item = items()[i];
                  return item.term !== 'fact' && Boolean(item.disabled);
                }}
                tap={(i) => props.engine.chooseRow(i)}
              />
            </div>
          }
        >
          <div class="k-sheet" style={{ left: `${720 - props.over.width}px` }}>
            <MenuView
              menu={props.over.menu}
              focus={focus()}
              scroll={followed()}
              legend={props.legend.filter((entry) => entry.cap !== 'up-down')}
              note={props.over.note}
              counter={props.over.counter ? [props.over.focus + 1, count()] : undefined}
              send={props.send}
              tap={(id) => props.engine.chooseRow(indexOf(id))}
              tapScope={tapScope}
              scrolled={scrolled}
            />
          </div>
        </Show>
      </div>
    </Show>
  );
}
