import { For, Show, createMemo, createSignal, onCleanup } from 'solid-js';
import { LegendBar, TitleBar, CheckGlyph, LockGlyph } from '../../../design/kit/pieces';
import { Chevron } from '../../../design/controls';
import type { CameraKey } from '../../../design/screen';
import type { createLayers } from './layers';
import type { LayerRecipe } from './layer-settings';
import './organizer.css';

type Stack = ReturnType<typeof createLayers>;
export type Place = { l: number; j?: number };
type Move = { from: Place; to: Place };
export type ListMode = 'browse' | 'assign';
export type OrganizerAction = {
  id: string;
  label: string;
  detail?: string;
  color?: string;
  disabled?: boolean;
  section?: boolean;
  run: () => void;
};
type Entry = Place & {
  action?: OrganizerAction;
  id: string;
  kind: 'group' | 'slot' | 'append' | 'between' | 'guide' | 'action' | 'heading';
  recipe?: LayerRecipe;
  active?: boolean;
  color: string;
  name: string;
};
const same = (a: Place, b: Place) => a.l === b.l && a.j === b.j;

// Derive a temporary order from the original on every step. Passing through
// another group never steals its active slot or changes its button assignments.
export function ordered(stack: Stack, move?: Move) {
  const groups = stack.layers.map((a, l) => ({
    id: a.id,
    name: stack.name(l),
    color: stack.color(l),
    slots: a.slots.map((recipe, j) => ({ id: a.id + '-' + j, recipe, active: j === a.active })),
  }));
  if (!move) return groups;
  const { from, to } = move;
  if (from.j === undefined) groups.splice(to.l, 0, ...groups.splice(from.l, 1));
  else if (to.j !== undefined) {
    const source = groups[from.l].slots,
      target = groups[to.l].slots;
    const slot = source[from.j];
    if (source !== target && target.length === 10) {
      source[from.j] = target[to.j];
      target[to.j] = slot;
    } else {
      source.splice(from.j, 1);
      target.splice(to.j, 0, slot);
    }
    if (slot.active) for (const peer of target) peer.active = peer === slot;
  }
  return groups;
}
export function nextPlace(stack: Stack, move: Move, by: number): Place {
  const { to } = move;
  const groups = ordered(stack, move);
  if (to.j === undefined) return { l: Math.max(1, Math.min(groups.length - 1, to.l + by)) };
  const j = to.j + by;
  if (j >= 0 && j < groups[to.l].slots.length) return { l: to.l, j };
  const l = to.l + by;
  if (!groups[l]) return to;
  return { l, j: by > 0 ? 0 : Math.min(9, groups[l].slots.length) };
}

export function Organizer(props: {
  stack: Stack;
  revision: unknown;
  mode: ListMode;
  start?: Place;
  connect: (send: (key: CameraKey) => void) => void;
  close: (cancel: boolean) => void;
  remove: (place: Place) => void;
  library: () => void;
  open: (place: Place) => void;
  add: (layer: number, newLayer: boolean) => void;
  changed: () => void;
  before: () => OrganizerAction[];
  after: () => OrganizerAction[];
}) {
  const [move, setMove] = createSignal<Move>();
  const [handle, setHandle] = createSignal(false);
  const browsing = () => props.mode === 'browse';
  const entries = createMemo(() => {
    void props.revision;
    const result: Entry[] = [];
    const actions = (rows: OrganizerAction[]) =>
      rows.map((action) => ({
        id: action.id,
        l: -1,
        kind: action.section ? ('heading' as const) : ('action' as const),
        action,
        name: action.label,
        color: action.color ?? '',
      }));
    if (browsing()) result.push(...actions(props.before()));
    ordered(props.stack, move()).forEach((a, l) => {
      const base = { l, name: a.name, color: a.color };
      result.push({ ...base, id: 'group' + a.id, kind: 'group' });
      a.slots.forEach((s, j) => result.push({ ...base, ...s, j, kind: 'slot' }));
      if (a.slots.length < 10)
        result.push({ ...base, id: 'append' + a.id, kind: 'append', j: a.slots.length });
      result.push({ ...base, id: 'between' + a.id, kind: 'between' });
    });
    if (browsing()) result.push(...actions(props.after()));
    if (browsing()) result.push({ l: -1, id: 'guide', kind: 'guide', name: '', color: '' });
    return result;
  });
  function selectable(e: Entry) {
    return !e.action?.disabled && e.kind !== 'heading' && (e.kind !== 'group' || browsing());
  }
  const [cursor, setCursor] = createSignal(
    entries().find((e) => selectable(e) && props.start && same(e, props.start))?.id ??
      entries().find(selectable)?.id,
  );
  const current = () => entries().find((e) => e.id === cursor()) ?? entries().find(selectable);
  const movable = (e: Entry) =>
    browsing() && (e.kind === 'slot' || (e.kind === 'group' && e.l > 0));
  let viewport!: HTMLDivElement;
  let frame = 0;
  const elements = () => Array.from(viewport.querySelectorAll<HTMLElement>('[data-entry]'));
  function reveal(animate = false, center = false) {
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(() => {
      if (!viewport.isConnected) return;
      const el = elements().find((el) => el.dataset.entry === current()?.id);
      if (!el) return;
      const top = el.offsetTop,
        bottom = top + el.offsetHeight;
      const y = viewport.scrollTop,
        h = viewport.clientHeight;
      const start = top - (current()?.j === 0 ? 52 : 0);
      const next = center
        ? top - h / 2 + el.offsetHeight / 2
        : start < y
          ? start
          : bottom > y + h
            ? bottom - h + (current()?.kind === 'group' ? 120 : 0)
            : y;
      if (next !== y)
        viewport.scrollTo?.({ top: Math.max(0, next), behavior: animate ? 'smooth' : 'auto' });
    });
  }
  // Use layout coordinates so the animation remains correct at phone scale.
  function transition(next: Move | undefined, scroll = true) {
    const old = new Map(elements().map((el) => [el.dataset.entry, el.offsetTop]));
    setMove(next);
    requestAnimationFrame(() => {
      if (!viewport.isConnected) return;
      for (const el of elements()) {
        const y = old.get(el.dataset.entry);
        if (y === undefined || y === el.offsetTop) continue;
        el.getAnimations?.().forEach((a) => a.cancel());
        el.animate?.(
          [
            { transform: 'translateY(' + (y - el.offsetTop) + 'px)' },
            { transform: 'translateY(0)' },
          ],
          { duration: 170, easing: 'ease-out' },
        );
      }
    });
    if (scroll) reveal();
  }
  function begin(e: Entry) {
    if (!movable(e)) return;
    setCursor(e.id);
    setHandle(true);
    const from = { l: e.l, j: e.j };
    transition({ from, to: from });
  }
  function finish(cancel = false) {
    const m = move();
    if (!m) return;
    const { from, to } = m;
    if (!cancel && !same(from, to)) {
      if (from.j === undefined) props.stack.moveLayer(from.l, to.l);
      else props.stack.moveSlot(from.l, from.j, to.l, to.j!);
      props.changed();
    }
    const dest = cancel ? from : to;
    const id = props.stack.layers[dest.l].id;
    setCursor(dest.j === undefined ? 'group' + id : id + '-' + dest.j);
    setHandle(false);
    transition(undefined);
  }
  function open(e: Entry) {
    if (move()) {
      finish();
      return;
    }
    setCursor(e.id);
    setHandle(false);
    if (e.action) {
      e.action.run();
      return;
    }
    if (e.kind === 'guide') {
      reveal(true);
      return;
    }
    if (e.kind === 'append' || e.kind === 'between')
      props.add(e.kind === 'between' ? e.l + 1 : e.l, e.kind === 'between');
    else if (selectable(e)) props.open(e);
  }
  function send(key: CameraKey) {
    const e = current(),
      m = move();
    const by = key === 'up' || key === 'dial-' ? -1 : key === 'down' || key === 'dial+' ? 1 : 0;
    if (m) {
      if (key === 'ok') finish();
      else if (key === 'back') finish(true);
      else if (by) {
        const to = nextPlace(props.stack, m, by);
        if (!same(to, m.to)) transition({ ...m, to });
      }
      return;
    }
    if (key === 'back') {
      if (handle()) setHandle(false);
      else props.close(true);
      return;
    }
    if (key === 'q' && props.mode === 'browse') {
      props.library();
      return;
    }
    if (!e) return;
    if (by) {
      const list = entries().filter(selectable);
      const next = list[list.indexOf(e) + by];
      if (next) {
        setCursor(next.id);
        setHandle(false);
        reveal();
      }
    } else if (key === 'left') setHandle(false);
    else if (key === 'right' && movable(e)) setHandle(true);
    else if (key === 'ok') {
      if (handle()) begin(e);
      else open(e);
    }
  }
  props.connect(send);
  let drag: { y: number; id: number; timer: number; start: number; moved: boolean } | undefined;
  function track() {
    const d = drag,
      m = move();
    if (!d || !m || !d.moved) return;
    const box = viewport.getBoundingClientRect();
    const y = ((d.y - box.top) * viewport.clientHeight) / box.height;
    if (y < 30 || y > viewport.clientHeight - 30) viewport.scrollTop += y < 30 ? -8 : 8;
    const item = elements().find(
      (el) =>
        el.offsetTop <= y + viewport.scrollTop &&
        el.offsetTop + el.offsetHeight > y + viewport.scrollTop,
    );
    const hit = entries().find((e) => e.id === item?.dataset.entry);
    if (!hit || hit.l < 0 || hit.kind === 'guide') return;
    const l = hit.l;
    const to = m.from.j === undefined ? { l: Math.max(1, l) } : { l, j: hit.j ?? 0 };
    if (!same(m.to, to)) transition({ ...m, to }, false);
  }
  function grab(event: PointerEvent, e: Entry) {
    event.preventDefault();
    if (move() || drag) return;
    viewport.setPointerCapture(event.pointerId);
    drag = {
      id: event.pointerId,
      y: event.clientY,
      start: event.clientY,
      moved: false,
      timer: window.setInterval(track, 28),
    };
    begin(e);
  }
  function release(event: PointerEvent) {
    if (!drag || event.pointerId !== drag.id) return;
    clearInterval(drag.timer);
    if (drag.moved || event.type === 'pointercancel') finish(event.type === 'pointercancel');
    drag = undefined;
  }
  onCleanup(() => {
    cancelAnimationFrame(frame);
    if (drag) clearInterval(drag.timer);
  });
  const code = (e: Entry) => 'C' + (e.l * 10 + (e.j ?? 0) + 1);
  const title = () => (props.mode === 'assign' ? 'ADD TO FAVORITES' : 'EDIT/SAVE CUSTOM SETTING');
  const focusLabel = () =>
    move()
      ? 'DROP'
      : handle()
        ? 'MOVE'
        : current()?.kind === 'append' || current()?.kind === 'between'
          ? 'CREATE'
          : current()?.kind === 'group'
            ? 'OPTIONS'
            : 'OPEN';
  return (
    <div class="organizer">
      <TitleBar title={title()}>
        <Show when={move()}>
          <span class="org-moving">MOVING {current()?.recipe?.name ?? current()?.name}</span>
        </Show>
      </TitleBar>
      <div
        class="org-list"
        ref={(el) => {
          viewport = el;
          reveal(false, !!props.start);
        }}
        onPointerMove={(e) => {
          if (drag && e.pointerId === drag.id) {
            drag.y = e.clientY;
            if (Math.abs(drag.start - drag.y) > 4) drag.moved = true;
          }
        }}
        onPointerUp={release}
        onPointerCancel={release}
      >
        <For each={entries()} keyed={(e) => e.id}>
          {(entry) => {
            const selected = () => current()?.id === entry().id;
            const e = () => entry();
            const group = () => e().kind === 'group';
            return (
              <div
                data-entry={e().id}
                data-kind={e().kind}
                data-layer={e().action?.color ? '' : undefined}
                data-current={selected() ? '' : undefined}
                data-handle={selected() && handle() ? '' : undefined}
                data-moving={selected() && move() ? '' : undefined}
                style={{ '--layer': e().color }}
              >
                <Show
                  when={e().kind === 'guide'}
                  fallback={
                    <>
                      <button
                        class="org-main"
                        disabled={
                          !selectable(e()) ||
                          (!!move() &&
                            (e().kind === 'append' || e().kind === 'between' || !!e().action))
                        }
                        onClick={() => open(e())}
                      >
                        <Show when={e().action}>
                          <span class="org-recipe">{e().name}</span>
                          <Show when={e().action?.detail}>
                            <span>{e().action?.detail}</span>
                          </Show>
                        </Show>
                        <Show when={group()}>
                          <span class="org-number">LAYER {e().l + 1}</span>
                          <strong>{e().name}</strong>
                          <Show when={e().l === 0}>
                            <LockGlyph size={16} />
                          </Show>
                        </Show>
                        <Show when={e().kind === 'slot'}>
                          <span class="org-code">{code(e())}</span>
                          <span class="org-recipe">{e().recipe?.name}</span>
                          <Show when={e().recipe?.draft.size}>
                            <span class="org-dot">●</span>
                          </Show>
                          <Show when={e().active}>
                            <CheckGlyph size={19} />
                          </Show>
                        </Show>
                        <Show when={e().kind === 'append'}>＋ ADD {code(e())}</Show>
                        <Show when={e().kind === 'between'}>＋ NEW LAYER</Show>
                      </button>
                      <Show when={movable(e())}>
                        <button
                          class="org-remove"
                          aria-label={'Remove ' + (group() ? e().name : code(e()))}
                          disabled={!!move()}
                          onClick={() => props.remove(e())}
                        >
                          −
                        </button>
                      </Show>
                      <Show
                        when={movable(e())}
                        fallback={
                          <Show when={e().kind === 'slot'}>
                            <Chevron dir="right" size={13} />
                          </Show>
                        }
                      >
                        <button
                          class="org-grip"
                          aria-label={'Move ' + (group() ? e().name : code(e()))}
                          onPointerDown={(event) => grab(event, e())}
                          onClick={(event) => {
                            if (event.detail === 0 && !move()) begin(e());
                          }}
                        >
                          <svg width="26" height="22" viewBox="0 0 26 22">
                            <path
                              d="M2 4H24 M2 11H24 M2 18H24"
                              stroke="currentColor"
                              stroke-width="3"
                              stroke-linecap="round"
                            />
                          </svg>
                        </button>
                      </Show>
                    </>
                  }
                >
                  <article>
                    <strong>HOW LAYERS WORK</strong>
                    <p>
                      Choose one slot per layer, or turn a layer off. If two slots control the same
                      setting, the one farther down the list wins.
                    </p>
                    <p>
                      At an event, keep your film look in Style. Use a second layer for DJ shots,
                      group flash, portrait, portrait flash or sunset. Switch that layer with a dial
                      or Q tile.
                    </p>
                  </article>
                </Show>
              </div>
            );
          }}
        </For>
      </div>
      <LegendBar
        legend={
          current()?.kind === 'guide'
            ? [{ cap: 'back', label: 'BACK' }]
            : move()
              ? [
                  { cap: 'up-down', label: 'MOVE' },
                  { cap: 'ok', label: 'DROP' },
                  { cap: 'back', label: 'CANCEL' },
                ]
              : [
                  ...(browsing() && current() && movable(current()!)
                    ? [{ cap: 'left-right' as const, label: 'HANDLE' }]
                    : []),
                  { cap: 'ok', label: focusLabel() },
                  ...(props.mode === 'browse' ? [{ cap: 'q' as const, label: 'LIBRARY' }] : []),
                  { cap: 'back', label: 'BACK' },
                ]
        }
        send={(k) => {
          if (
            k === 'back' ||
            k === 'ok' ||
            k === 'fn' ||
            k === 'up' ||
            k === 'down' ||
            k === 'right' ||
            k === 'left' ||
            k === 'q'
          )
            send(k);
        }}
      />
    </div>
  );
}
