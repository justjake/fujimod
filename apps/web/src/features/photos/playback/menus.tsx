/* Playback's menus, declared in the kit's terms from the engine's rows. The
   engine still decides what each key does and where its cursor is; the kit
   draws the menu over the view it was opened from. */
import { Show } from 'solid-js';

import { followFocus, MenuView } from '../../../design/kit/menu';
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

/** A menu view: what it declares, how it is presented, its cursor. */
interface MenuOver {
  menu: Menu;
  focus: number;
  presentation: 'sheet' | 'dialog';
  width: number;
  note?: string;
  counter?: boolean;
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
      return {
        menu: {
          title,
          sections: sections(engine.qItems(p)),
          scope: group ? { names: ['FRAME', 'GROUP'], index: 0, set: nothing } : undefined,
        },
        focus: st.q,
        presentation: 'sheet',
        width: 440,
        counter: !group,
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
      const note = e.p
        ? `${fno(e.p)} · ${fileKind(e.p)} · ${(e.p.jpeg ? 13 : 0) + (e.p.raw ? 24 : 0)} MB`
        : e.g
          ? `${e.g.label} · ${engine.gFrames(e.g).length} FRAMES`
          : undefined;
      return {
        menu: { title: 'ERASE', sections: sections(engine.eraseRows(e)) },
        focus: e.cur,
        presentation: 'dialog',
        width: 528,
        note,
      };
    }
    case 'purge': {
      const rejects = engine.rejects();
      return {
        menu: { title: 'ERASE REJECTS', sections: sections(engine.purgeRows(rejects)) },
        focus: st.purge,
        presentation: 'dialog',
        width: 500,
        note: `${mb(rejects)} MB`,
      };
    }
    default:
      return null;
  }
}

/** The kit's drawing of the engine's menu view over the view under it. */
export function MenuOverView(props: { over: MenuOver; legend: Legend; send: (key: Key) => void }) {
  let scroll = 0;
  const focus = () => `row:${props.over.focus}`;
  const followed = () => (scroll = followFocus(props.over.menu, focus(), scroll));
  const count = () => props.over.menu.sections.reduce((n, s) => n + s.items.length, 0);
  return (
    <div class="k-layer">
      <div class="k-scrim" />
      <Show
        when={props.over.presentation === 'sheet'}
        fallback={
          <div class="k-dialog k-panel" style={{ width: `${props.over.width}px` }}>
            <MenuView
              menu={props.over.menu}
              focus={focus()}
              scroll={0}
              legend={props.legend}
              note={props.over.note}
              fit
              send={props.send}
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
          />
        </div>
      </Show>
    </div>
  );
}
