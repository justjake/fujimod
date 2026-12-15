import { For, Show, createEffect, onCleanup } from 'solid-js';
import { Chevron } from '../../../design/controls';
import { TitleBar, LegendBar, CheckGlyph, EditedDot } from '../../../design/kit/pieces';
import type { Action } from '../../../design/kit/terms';
import type { CameraKey } from '../../../design/screen';
import type { LayerMark } from '../../../features/playback/editor/unified-editor';
import './shooting-panel.css';

export type PanelRow = Action & {
  section?: string;
  turn?: (by: number) => void;
  solo?: boolean;
  muted?: boolean;
  layer?: LayerMark;
  owners?: Badge[];
  setting?: string;
  hold?: () => void;
  binding?: number;
  moveBinding?: (to: number) => void;
  remove?: () => void;
  mapping?: () => void;
};
export type PanelKind = 'shooting' | 'quick' | 'controls' | 'library';

/** A tap opens the editor. Swiping changes the value, holding opens its contributors. */
function gestures(item: () => PanelRow, open: () => void, step: (by: number) => void) {
  let x = 0,
    y = 0,
    timer = 0,
    consumed = false;
  const clear = () => window.clearTimeout(timer);
  onCleanup(clear);
  return {
    onPointerDown(e: PointerEvent) {
      if (!e.isPrimary) return;
      clear();
      consumed = false;
      x = e.clientX;
      y = e.clientY;
      if (item().hold)
        timer = window.setTimeout(() => {
          consumed = true;
          item().hold?.();
        }, 480);
    },
    onPointerMove(e: PointerEvent) {
      if (Math.hypot(e.clientX - x, e.clientY - y) > 7) clear();
    },
    onPointerCancel: clear,
    onPointerLeave: clear,
    onPointerUp(e: PointerEvent) {
      clear();
      const dx = e.clientX - x;
      if (!consumed && item().turn && Math.abs(dx) > 20 && Math.abs(dx) > Math.abs(e.clientY - y)) {
        consumed = true;
        step(dx < 0 ? 1 : -1);
      }
    },
    onContextMenu(e: MouseEvent) {
      e.preventDefault();
      clear();
      if (!consumed) {
        consumed = true;
        item().hold?.();
      }
    },
    onClick(e: MouseEvent) {
      if (!consumed || !e.detail) open();
      consumed = false;
    },
  };
}

type Badge = LayerMark & { active?: boolean };
function Contributors(props: { marks: Badge[] }) {
  return (
    <span class="contributors">
      <For each={props.marks} keyed={(m) => m.code}>
        {(m, i) => (
          <span
            class="contributor"
            data-winning={(m().active ?? i() === props.marks.length - 1) ? '' : undefined}
            style={{ '--ink': m().color }}
          >
            {m().code}
            <Show when={m().dirty}>
              <EditedDot />
            </Show>
          </span>
        )}
      </For>
    </span>
  );
}

export function ShootingPanel(props: {
  kind: PanelKind;
  title: string;
  rows: PanelRow[];
  focus: number;
  auto: boolean;
  editing: boolean;
  send: (k: CameraKey) => void;
  tap: (i: number) => void;
  turn: (i: number, by: number) => void;
  configure: () => void;
}) {
  let list!: HTMLDivElement;
  const grid = () => props.kind === 'quick';
  const count = () => (grid() ? 0 : props.rows.filter((r) => r.layer).length);
  const selected = () => props.rows[props.focus];
  const strip = () => props.rows.slice(0, count());
  const body = () => props.rows.slice(count());
  const contextLabel = () =>
    grid()
      ? 'EDIT TILES'
      : props.kind === 'controls'
        ? props.editing
          ? 'DONE'
          : 'EDIT'
        : props.kind === 'library'
          ? 'FAVORITES'
          : props.auto
            ? 'AUTO UPDATE  ON'
            : 'AUTO UPDATE  OFF';
  createEffect(
    () => [props.focus, props.kind] as const,
    () => {
      requestAnimationFrame(() => {
        if (!list?.isConnected) return;
        const row = list.querySelector<HTMLElement>('[data-focus]');
        if (!row) return;
        const horizontal = row.closest<HTMLElement>('.active-layers');
        if (horizontal) {
          horizontal.scrollLeft = Math.min(
            row.offsetLeft,
            Math.max(
              horizontal.scrollLeft,
              row.offsetLeft + row.offsetWidth - horizontal.clientWidth,
            ),
          );
        } else {
          const scroller = row.closest<HTMLElement>('.shooting-rows');
          if (scroller) {
            const top = row.offsetTop;
            scroller.scrollTop = Math.max(
              0,
              Math.min(
                top,
                Math.max(scroller.scrollTop, top + row.offsetHeight - scroller.clientHeight),
              ),
            );
          }
        }
      });
    },
  );
  function tile(r: () => PanelRow, index: () => number) {
    const mark = () => r().layer!;
    const act = gestures(
      r,
      () => props.tap(index()),
      (by) => props.turn(index(), by),
    );
    return (
      <div
        class="active-layer"
        style={{ '--ink': mark().color }}
        data-focus={props.focus === index() ? '' : undefined}
        data-muted={r().muted ? '' : undefined}
        data-slot={mark().code}
        data-off={mark().code === 'OFF' ? '' : undefined}
      >
        <button aria-label={'Previous ' + mark().name} onClick={() => props.turn(index(), -1)}>
          <Chevron dir="left" size={14} />
        </button>
        <button class="active-recipe" {...act}>
          <span>{mark().name}</span>
          <strong>
            <b>
              {mark().code} {mark().recipe}
            </b>
            <Show when={mark().dirty}>
              <EditedDot />
            </Show>
          </strong>
        </button>
        <button aria-label={'Next ' + mark().name} onClick={() => props.turn(index(), 1)}>
          <Chevron dir="right" size={14} />
        </button>
      </div>
    );
  }
  function drag(e: PointerEvent, r: PanelRow) {
    const grip = e.currentTarget as HTMLElement;
    grip.setPointerCapture(e.pointerId);
    grip.dataset.dragging = '';
    grip.onpointerup = (event) => {
      const target = document
        .elementFromPoint(event.clientX, event.clientY)
        ?.closest<HTMLElement>('[data-binding]');
      if (target && list.contains(target)) r.moveBinding?.(Number(target.dataset.binding));
      delete grip.dataset.dragging;
    };
    grip.onpointercancel = () => delete grip.dataset.dragging;
  }
  function fnLabel() {
    const item = selected();
    if (grid()) return 'EDIT TILES';
    if (item?.remove) return 'REMOVE';
    if (item?.layer) return item.layer.code === 'OFF' ? undefined : item.solo ? 'STACK' : 'SOLO';
    if (item?.binding !== undefined) return 'BIND';
    if (props.kind === 'library') return item?.owners?.length ? 'APPLY' : 'FAVORITE';
    if (item?.hold) return 'LAYERS';
    if (props.kind === 'controls') return contextLabel();
  }
  return (
    <div class="shooting-panel" data-mode={props.kind} ref={(el) => (list = el)}>
      <TitleBar title={props.title}>
        <button class="shooting-action" onClick={() => props.configure()}>
          {contextLabel()}
        </button>
      </TitleBar>
      <Show when={count()}>
        <div class="active-layers">
          <For each={strip()} keyed={(r) => r.id}>
            {(r, i) => tile(r, i)}
          </For>
        </div>
      </Show>
      <div class="shooting-rows">
        <For each={body()} keyed={(r) => r.id}>
          {(r, i) => {
            const index = () => i() + count();
            const winner = () => r().owners?.at(-1);
            const act = gestures(
              r,
              () => props.tap(index()),
              (by) => props.turn(index(), by),
            );
            return (
              <>
                <Show when={r().section}>
                  <div class="k-section">{r().section}</div>
                </Show>
                <Show
                  when={r().layer}
                  fallback={
                    <div
                      class="shooting-line"
                      data-focus={index() === props.focus ? '' : undefined}
                      data-setting={r().setting}
                      data-binding={r().binding}
                      data-winner={winner()?.code}
                      style={{ '--ink': winner()?.color ?? 'transparent' }}
                    >
                      <span class="owner-edges">
                        <For each={r().owners} keyed={(m) => m.code}>
                          {(m) => <i style={{ background: m().color }} />}
                        </For>
                      </span>
                      <Show when={r().remove}>
                        <button
                          class="binding-minus"
                          aria-label={'Remove ' + r().label}
                          onClick={() => r().remove?.()}
                        >
                          −
                        </button>
                      </Show>
                      <button class="shooting-value" {...act}>
                        <span class="setting-title">{r().label}</span>
                        <Show when={r().checked}>
                          <CheckGlyph size={18} />
                        </Show>
                        <Show when={r().owners?.length}>
                          <Contributors marks={r().owners!} />
                        </Show>
                        <Show when={r().detail}>
                          <strong>{r().detail}</strong>
                        </Show>
                        <Show when={r().follows === 'opens'}>
                          <Chevron dir="right" size={13} />
                        </Show>
                      </button>
                      <Show when={r().mapping}>
                        <button
                          class="binding-set"
                          aria-label={'Bind ' + r().label}
                          onClick={() => r().mapping?.()}
                        >
                          <Chevron dir="right" size={14} />
                        </button>
                      </Show>
                      <Show when={r().moveBinding}>
                        <button
                          class="binding-set"
                          aria-label={'Move ' + r().label}
                          onPointerDown={(e) => drag(e, r())}
                        >
                          ☰
                        </button>
                      </Show>
                    </div>
                  }
                >
                  {tile(r, index)}
                </Show>
              </>
            );
          }}
        </For>
      </div>
      <LegendBar
        legend={[
          ...(!grid() && selected()?.layer ? [{ cap: 'left-right' as const, label: 'LAYER' }] : []),
          ...(grid() || selected()?.layer
            ? [{ cap: 'rear' as const, label: 'CHANGE' }]
            : selected()?.turn
              ? [{ cap: 'left-right' as const, label: selected()?.moveBinding ? 'MOVE' : 'CHANGE' }]
              : []),
          {
            cap: 'ok',
            label: selected()?.layer
              ? 'SLOTS'
              : selected()?.binding !== undefined && !props.editing
                ? 'USE'
                : 'OPEN',
          },
          ...(fnLabel() ? [{ cap: 'fn' as const, label: fnLabel()! }] : []),
          ...(!selected()?.layer && props.kind === 'shooting'
            ? [{ cap: 'q' as const, label: 'Q MENU' }]
            : []),
          { cap: 'back', label: 'BACK' },
        ]}
        send={(key) => {
          if (key === 'rear-' || key === 'rear+') props.send(key === 'rear-' ? 'dial-' : 'dial+');
          else if (
            key === 'q' ||
            key === 'ok' ||
            key === 'back' ||
            key === 'fn' ||
            key === 'left' ||
            key === 'right'
          )
            props.send(key);
        }}
      />
    </div>
  );
}
