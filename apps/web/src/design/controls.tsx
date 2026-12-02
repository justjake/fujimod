import { For, Show, createEffect, createMemo, createSignal } from 'solid-js';
import type { JSX } from '@solidjs/web';

import { CHOSEN, CHOSEN_INK, EDITED, FINE, NOTE, TEXT, TRACK, VALUE, WELL } from './materials';

/* The editors' row controls: the choice strip and the slider card, shared by
   the custom settings editor and the film editor. Both take touch (a tap
   chooses, a sideways drag slides, a swipe coasts and settles) and keys
   through their owner's state. */

export const signed = (n: number) => (n > 0 ? `+${n}` : n < 0 ? `−${-n}` : '0');

/** Focal UI's chevron: a stroked, round-capped angle, never a text glyph. */
export function Chevron(props: { dir: 'down' | 'left' | 'right'; size?: number; color?: string }) {
  const d = { down: 'M2 3l6 6 6-6', left: 'M10 2L4 8l6 6', right: 'M6 2l6 6-6 6' }[props.dir];
  const size = props.size ?? 16;
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      class="shrink-0"
      style={{ color: props.color ?? 'currentColor' }}
    >
      <path
        d={d}
        fill="none"
        stroke="currentColor"
        stroke-width="2.6"
        stroke-linecap="round"
        stroke-linejoin="round"
      />
    </svg>
  );
}

/* The dial gesture, shared by the choice strip and the slider: a sideways
   drag moves the position with the finger, one to one, the value changing
   as each step passes the middle; let go and it coasts and settles on a
   step. Past either end it gives a third as much, as a rubber band. A
   vertical drag scrolls the column instead. */
function useDialGesture(o: {
  count: () => number;
  /** The settled position: the current value's step. */
  index: () => number;
  /** Pixels per step. */
  spacing: () => number;
  commit: (step: number) => void;
  onFocus?: () => void;
  /** A press without a drag, at a client x. */
  tap?: (x: number, box: DOMRect) => void;
  /** What the finger moves: the scale under a fixed mark, coasting when let go (a dial), or
   * the mark itself along a still scale, stopping where it is let go (a strip's highlight). */
  moves?: 'scale' | 'mark';
}) {
  const sign = o.moves === 'mark' ? 1 : -1;
  const [pos, setPos] = createSignal<number | null>(null);
  const shown = () => pos() ?? o.index();
  const active = () => pos() !== null;
  let gesture:
    | { x: number; y: number; start: number; axis: 'x' | 'y' | null; samples: [number, number][] }
    | undefined;
  let dragged = false;
  let frame = 0;
  const stop = () => cancelAnimationFrame(frame);
  /* The step the value holds moves only once the dial is a fifth of a step
     past the boundary, so a finger resting on it does not flicker. */
  let held = 0;
  const commit = (p: number) => {
    if (Math.abs(p - held) > 0.7) held = Math.round(p);
    const i = Math.max(0, Math.min(o.count() - 1, held));
    if (i !== Math.round(o.index())) o.commit(i);
  };
  const band = (p: number) =>
    p < 0 ? p / 3 : p > o.count() - 1 ? o.count() - 1 + (p - o.count() + 1) / 3 : p;
  const settle = () => {
    const from = pos() ?? o.index();
    const to = Math.max(0, Math.min(o.count() - 1, held));
    const t0 = performance.now();
    const tick = (now: number) => {
      const t = Math.min(1, (now - t0) / 200);
      setPos(from + (to - from) * (1 - (1 - t) ** 3));
      if (t < 1) frame = requestAnimationFrame(tick);
      else setPos(null);
    };
    commit(to);
    frame = requestAnimationFrame(tick);
  };
  const coast = (velocity: number) => {
    let v = velocity;
    let last = performance.now();
    const tick = (now: number) => {
      const dt = now - last;
      last = now;
      v *= 0.94 ** (dt / 16);
      const next = (pos() ?? 0) + (v * dt) / o.spacing();
      const clamped = Math.max(-0.4, Math.min(o.count() - 0.6, next));
      setPos(clamped);
      commit(clamped);
      if (Math.abs(v) < 0.08 || clamped !== next) settle();
      else frame = requestAnimationFrame(tick);
    };
    frame = requestAnimationFrame(tick);
  };
  const scaleOf = (el: Element) =>
    (el as HTMLElement).offsetWidth / el.getBoundingClientRect().width;
  const handlers = {
    onPointerDown: (e: PointerEvent & { currentTarget: HTMLElement }) => {
      stop();
      dragged = false;
      o.onFocus?.();
      gesture = {
        x: e.clientX,
        y: e.clientY,
        start: pos() ?? o.index(),
        axis: null,
        samples: [[performance.now(), e.clientX]],
      };
      held = Math.round(gesture.start);
    },
    onPointerMove: (e: PointerEvent & { currentTarget: HTMLElement }) => {
      if (!gesture) return;
      const k = scaleOf(e.currentTarget);
      const dx = (e.clientX - gesture.x) * k;
      const dy = (e.clientY - gesture.y) * k;
      if (!gesture.axis) {
        if (Math.abs(dx) > 8 && Math.abs(dx) > Math.abs(dy)) {
          gesture.axis = 'x';
          dragged = true;
          e.currentTarget.setPointerCapture(e.pointerId);
        } else if (Math.abs(dy) > 8) gesture.axis = 'y';
      }
      if (gesture.axis !== 'x') return;
      gesture.samples = [...gesture.samples.slice(-4), [performance.now(), e.clientX]];
      const p = band(gesture.start + (sign * dx) / o.spacing());
      setPos(p);
      commit(p);
    },
    onPointerUp: (e: PointerEvent & { currentTarget: HTMLElement }) => {
      const g = gesture;
      gesture = undefined;
      if (!g) return;
      if (g.axis === 'x') {
        /* Only the last 60 ms of movement count: a finger that rested before
           lifting stops the dial where it is. */
        const now = performance.now();
        const recent = g.samples.filter(([t]) => now - t <= 60);
        const [t0, x0] = recent[0] ?? [now, e.clientX];
        const [t1, x1] = recent[recent.length - 1] ?? [now, e.clientX];
        const velocity = t1 > t0 ? (-(x1 - x0) * scaleOf(e.currentTarget)) / (t1 - t0) : 0;
        if (o.moves !== 'mark' && Math.abs(velocity) > 0.3) coast(velocity);
        else settle();
      } else if (!g.axis) o.tap?.(e.clientX, e.currentTarget.getBoundingClientRect());
    },
    onPointerCancel: () => {
      gesture = undefined;
      if (active()) settle();
    },
  };
  return { shown, active, handlers, dragged: () => dragged };
}

/* The card a choice strip or slider row is drawn in: the row's track, a
   recessed well filling it or under a title line, the focus outline, the
   changed dot, and LEFT and RIGHT chevrons. Focused, a chevron sits at each
   end of the well, or of the title line when there is one, dim at the end the
   value cannot go past. The control puts only what slides in the well. */
function RowCard(props: {
  /** The title line's name; without one the well fills the card. */
  name?: string;
  /** The title line's right end: a slider's value. */
  trailing?: JSX.Element;
  width: number;
  height?: number;
  focused: boolean;
  changed?: boolean;
  /** The row this card sits in draws the surface and the focus; the card draws only its well. */
  bare?: boolean;
  /** The value is at its first or last step: that end's chevron is dim. */
  atStart: boolean;
  atEnd: boolean;
  handlers: ReturnType<typeof useDialGesture>['handlers'];
  children: JSX.Element;
}) {
  const chevrons = (title: boolean) => (
    <For each={[0, 1] as const}>
      {(side) => (
        <span
          class={`pointer-events-none absolute z-10 flex items-center justify-center ${title ? 'top-[6px] h-[28px] w-[16px]' : 'inset-y-0 px-[3px]'}`}
          style={{
            [side ? 'right' : 'left']: title ? '10px' : side === 0 && props.changed ? '7px' : '0',
            color: (side ? props.atEnd : props.atStart) ? 'rgb(255 255 255 / 0.25)' : '#fff',
          }}
        >
          <Chevron dir={side ? 'right' : 'left'} size={16} />
        </span>
      )}
    </For>
  );
  return (
    <div
      class="relative shrink-0 overflow-hidden select-none"
      style={{
        width: `${props.width}px`,
        height: `${props.height ?? 88}px`,
        'touch-action': 'pan-y',
        ...(props.bare ? {} : TRACK(props.focused)),
      }}
      {...props.handlers}
    >
      <Show when={props.name !== undefined}>
        <span
          class={`absolute top-[11px] left-[14px] flex items-center gap-[6px] ${VALUE} tracking-[0.05em]`}
          style={{ color: props.focused ? '#fff' : 'rgb(255 255 255 / 0.7)' }}
        >
          {props.name}
          {/* Changed from the film as opened: the same dot the rail uses. */}
          <Show when={props.changed}>
            <span class="size-[8px] rounded-full" style={{ background: EDITED }} />
          </Show>
        </span>
        {props.trailing}
      </Show>
      <div
        class="absolute inset-x-0 bottom-0 overflow-hidden"
        style={{
          top: props.name === undefined ? '0' : 'auto',
          height: props.name === undefined ? 'auto' : '44px',
          ...WELL,
          'border-radius': props.bare
            ? '0'
            : props.name === undefined
              ? 'inherit'
              : '0 0 13px 13px',
        }}
      >
        {props.children}
        <Show when={props.focused && props.name === undefined}>{chevrons(false)}</Show>
      </div>
      {/* Focus is drawn last, over the recessed strip, so it is the same
          bright outline as everywhere else. */}
      <Show when={props.focused && !props.bare}>
        <span
          class="pointer-events-none absolute inset-0 z-20 rounded-[inherit]"
          style={{ 'box-shadow': 'var(--m-focus-edge)' }}
        />
      </Show>
      {/* Without a name, changed is a dot at the card's left edge. */}
      <Show when={props.name === undefined && props.changed}>
        <span
          class="absolute top-1/2 left-[3px] z-10 size-[6px] -translate-y-1/2 rounded-full"
          style={{ background: EDITED }}
        />
      </Show>
    </div>
  );
}

/* A choice row: the slider's dial for a list of choices. The choices sit
   as words or artwork in the recessed strip; the chosen one is a white
   plate with black ink, the others fading with their distance from it. The
   strip keeps the chosen cell in the middle. A thumb sliding sideways moves the strip with it and
   chooses each cell as it reaches the middle; a swipe coasts and settles. A
   tap on a cell chooses it; LEFT, RIGHT and the dial step. */
/** A choice: a word, or artwork drawn in the given ink. */
/* The artwork is built once and takes its ink as it changes, so a choice elsewhere never
   rebuilds an image. */
export type ChoiceItem = string | { name: string; art: (ink: () => string) => JSX.Element };

export function Choice(props: {
  /** The top line's name; without one the strip fills the card. */
  name?: string;
  items: readonly ChoiceItem[];
  value: number;
  width: number;
  height?: number;
  focused: boolean;
  changed?: boolean;
  bare?: boolean;
  pick: (i: number) => void;
  onFocus?: () => void;
}) {
  let track: HTMLDivElement | undefined;
  /** Each cell's center and width along the strip, measured once laid out. */
  const [cells, setCells] = createSignal<{ center: number; width: number }[]>([]);
  createEffect(
    () => [props.width, props.items] as const,
    () => {
      requestAnimationFrame(() => {
        const list = track ? (Array.from(track.children) as HTMLElement[]) : [];
        setCells(
          list.map((c) => ({ center: c.offsetLeft + c.offsetWidth / 2, width: c.offsetWidth })),
        );
      });
    },
  );
  const spacing = () => {
    const c = cells();
    return c.length > 1 ? (c[c.length - 1].center - c[0].center) / (c.length - 1) : 60;
  };
  /** A cell's center or width at a fractional position, extended past the ends. */
  const at = (p: number, key: 'center' | 'width') => {
    const c = cells();
    if (c.length === 0) return key === 'width' ? 56 : 0;
    const last = c.length - 1;
    if (p <= 0) return key === 'center' ? c[0].center + p * spacing() : c[0].width;
    if (p >= last)
      return key === 'center' ? c[last].center + (p - last) * spacing() : c[last].width;
    const i = Math.floor(p);
    return c[i][key] + (c[i + 1][key] - c[i][key]) * (p - i);
  };
  const dial = useDialGesture({
    count: () => props.items.length,
    index: () => props.value,
    spacing,
    commit: (i) => props.pick(i),
    onFocus: () => props.onFocus?.(),
    /* The finger moves the highlight: right is the next choice, left the one before. The
       strip itself only scrolls to keep the highlight in view. */
    moves: 'mark',
    /* A tap chooses the cell under the finger. */
    tap: (x, box) => {
      const local = (x - box.left) * (props.width / box.width) + offset();
      const c = cells();
      if (c.length === 0) return;
      let best = 0;
      c.forEach((cell, i) => {
        if (Math.abs(cell.center - local) < Math.abs(c[best].center - local)) best = i;
      });
      props.pick(best);
    },
  });
  /* Left-aligned clamped scroll: starts flush left with no empty void when item 0
     is selected, then scrolls smoothly to keep later items centered until the end. */
  const maxScroll = createMemo(() => {
    const c = cells();
    if (c.length === 0) return 0;
    const last = c[c.length - 1];
    return Math.max(0, last.center + last.width / 2 + 8 - props.width);
  });
  const offset = createMemo(() => {
    const raw = at(dial.shown(), 'center') - props.width / 2;
    return Math.max(0, Math.min(maxScroll(), raw));
  });
  const plate = createMemo(() => at(dial.shown(), 'width'));
  const plateLeft = createMemo(() => at(dial.shown(), 'center') - offset() - plate() / 2);
  const mask = createMemo(() => {
    const leftFade = offset() > 2 ? 'transparent, #000 22px' : '#000 0px';
    const rightFade =
      offset() < maxScroll() - 2 ? '#000 calc(100% - 22px), transparent' : '#000 100%';
    return `linear-gradient(to right, ${leftFade}, ${rightFade})`;
  });
  const motion = () => (dial.active() ? 'none' : 'transform 150ms ease-out, width 150ms ease-out');
  return (
    <RowCard
      name={props.name}
      width={props.width}
      height={props.height}
      focused={props.focused || dial.active()}
      changed={props.changed}
      bare={props.bare}
      atStart={props.value <= 0}
      atEnd={props.value >= props.items.length - 1}
      handlers={dial.handlers}
    >
      {/* Chosen cell plate, tracking the chosen cell cleanly. */}
      <Show when={cells().length > 0}>
        <span
          class="absolute inset-y-[5px] rounded-[9px]"
          style={{
            left: `${plateLeft()}px`,
            width: `${plate()}px`,
            ...CHOSEN,
            transition: dial.active() ? 'none' : 'left 150ms ease-out, width 150ms ease-out',
          }}
        />
      </Show>
      <div class="absolute inset-0" style={{ 'mask-image': mask() }}>
        <div
          ref={(element) => (track = element)}
          class="absolute inset-y-0 left-0 flex items-stretch gap-[2px] py-[5px] pl-[6px]"
          style={{
            transform: `translateX(${-offset()}px)`,
            transition: motion(),
            'will-change': 'transform',
          }}
        >
          <For each={[...props.items]}>
            {(item, i) => {
              const chosen = createMemo(() => Math.abs(i() - dial.shown()) < 0.5);
              const ink = () => (chosen() ? CHOSEN_INK : 'rgb(255 255 255 / 0.72)');
              const art = typeof item === 'string' ? undefined : item.art(ink);
              return (
                <span
                  class={`relative flex shrink-0 items-center justify-center font-medium tracking-[0.02em] whitespace-nowrap ${VALUE} ${typeof item === 'string' ? 'px-[7px]' : 'px-[4px]'}`}
                  style={{ color: ink() }}
                >
                  {typeof item === 'string' ? item : art}
                </span>
              );
            }}
          </For>
        </div>
      </div>
    </RowCard>
  );
}

/* A slider row, as the camera's command dials behave: the whole row is the
   track; the name and value sit on its top line and a scale of ticks runs
   across its full width under a fixed center mark, moved by the dial
   gesture above. A tap left or right of the mark steps once. While held,
   the value grows and the mark and the ticks near it light up. */
export function Dial(props: {
  /** The top line's name and value; without one the scale fills the card. */
  name?: string;
  height?: number;
  /** The value labeled as zero, the scale's origin; 0 by default. */
  zero?: number;
  /** A step's label; signed numbers by default. */
  format?: (value: number) => string;
  value: number;
  min: number;
  max: number;
  step: number;
  width: number;
  focused: boolean;
  changed: boolean;
  bare?: boolean;
  track?: string;
  /** Without a name: a label every this many steps, counted from zero, and
   * the value over the mark; the steps between are plain ticks (EXPOSURE's
   * whole stops over its thirds). */
  every?: number;
  /** Compact: the scale is ticks only, a major one every `every` steps, and
   * the value stands beside it at the row's right end, in this many
   * pixels of the width (CROP's ANGLE, after its icon). */
  readout?: number;
  set: (value: number) => void;
  onFocus?: () => void;
}) {
  const named = props.name !== undefined;
  const compact = !named && props.readout !== undefined;
  const every = named || compact ? undefined : props.every;
  /* The scale's own width; a compact dial's value takes the rest. */
  const tape = () => props.width - (compact ? (props.readout ?? 0) : 0);
  /* Named and compact scales draw fine ticks. */
  const fine = named || compact;
  const count = () => Math.round((props.max - props.min) / props.step) + 1;
  /* Ticks every step, as far apart as the step count allows; a labeled major
     tick every few steps, counted from zero. */
  /* Without a name every step is labeled, so steps sit as far apart as the
     widest label needs (the noise-reduction mod's words). */
  const widest = Math.max(
    ...Array.from(
      { length: count() },
      (_, i) => (props.format ?? signed)(props.min + i * props.step).length,
    ),
  );
  const SPACING = every
    ? 18
    : !fine
      ? Math.max(38, widest * 13 + 10)
      : compact
        ? 8
        : count() <= 11
          ? 30
          : count() <= 21
            ? 20
            : 15;
  const MAJOR =
    every ??
    (compact ? (props.every ?? 5) : !named ? 1 : SPACING >= 30 ? 2 : SPACING >= 20 ? 4 : 5);
  const label = (v: number) => (props.format ?? signed)(v);
  const indexOf = (v: number) => (v - props.min) / props.step;
  const zero = () => indexOf(props.zero ?? 0);
  const dial = useDialGesture({
    count,
    index: () => indexOf(props.value),
    spacing: () => SPACING,
    commit: (i) => props.set(props.min + i * props.step),
    onFocus: () => props.onFocus?.(),
    tap: (x, box) => {
      const i = Math.max(
        0,
        Math.min(
          count() - 1,
          Math.round(indexOf(props.value)) + (x > box.left + box.width / 2 ? 1 : -1),
        ),
      );
      props.set(props.min + i * props.step);
    },
  });
  const shown = dial.shown;
  const active = dial.active;
  /* A compact scale's ticks stand on a line above the well's bottom, the
     major ones taller; the mark spans them. */
  const tickBottom = named ? 8 : compact ? 11 : 6;
  const card = (
    <RowCard
      name={props.name}
      trailing={
        <span
          class="absolute top-[9px] right-[12px] text-[22px] leading-none font-medium tabular-nums"
          style={{ color: '#fff' }}
        >
          {label(props.value)}
        </span>
      }
      width={tape()}
      height={props.height}
      focused={props.focused || active()}
      changed={!compact && props.changed}
      bare={props.bare}
      atStart={props.value <= props.min}
      atEnd={props.value >= props.max}
      handlers={dial.handlers}
    >
      {/* The scale: labels over the major ticks, the track's colors on the
          well's bottom edge, the mark at the center. */}
      <div
        class="absolute inset-0"
        style={{
          'mask-image':
            'linear-gradient(to right, transparent, #000 32px, #000 calc(100% - 32px), transparent)',
        }}
      >
        <div
          class="absolute inset-y-0 left-0"
          style={{
            transform: `translateX(${tape() / 2 - shown() * SPACING}px)`,
            transition: active() ? 'none' : 'transform 160ms ease-out',
            'will-change': 'transform',
          }}
        >
          <For each={Array.from({ length: count() }, (_, i) => i)}>
            {(i) => {
              const major = () => (i - Math.round(zero())) % MAJOR === 0;
              const near = () => (active() ? Math.max(0, 1 - Math.abs(i - shown()) / 2.5) : 0);
              /* With `every`, the value over the mark takes the place of
                 the labels beside it. */
              const covered = () => every !== undefined && Math.abs(i - shown()) < 1.6;
              return (
                <>
                  <Show when={major() && !compact}>
                    <span
                      class={`absolute -translate-x-1/2 tabular-nums ${named ? `top-[5px] ${FINE}` : `top-[3px] font-medium ${NOTE}`}`}
                      style={{
                        left: `${i * SPACING}px`,
                        color: `rgb(255 255 255 / ${covered() ? 0 : (named ? 0.5 : 0.55) + near() * 0.45})`,
                      }}
                    >
                      {label(props.min + i * props.step)}
                    </span>
                  </Show>
                  <span
                    class="fm-round absolute -translate-x-1/2 rounded-[1px]"
                    style={{
                      left: `${i * SPACING}px`,
                      bottom: `${tickBottom}px`,
                      width: fine ? (major() ? '2px' : '1px') : '3px',
                      height: named
                        ? `${major() ? 15 : 11}px`
                        : compact
                          ? `${major() ? 18 : 10}px`
                          : `${major() ? 20 : 12}px`,
                      background: `rgb(255 255 255 / ${(major() ? (fine ? 0.85 : 0.75) : 0.45) + near() * 0.25})`,
                    }}
                  />
                  <Show when={!every && !compact && i < count() - 1 && SPACING >= 15}>
                    <For each={[1, 2]}>
                      {(third) => (
                        <span
                          class="fm-round absolute -translate-x-1/2 rounded-[1px]"
                          style={{
                            left: `${(i + third / 3) * SPACING}px`,
                            bottom: named ? '8px' : '6px',
                            width: named ? '1px' : '2px',
                            height: named ? '8px' : '7px',
                            background: 'rgb(255 255 255 / 0.28)',
                          }}
                        />
                      )}
                    </For>
                  </Show>
                </>
              );
            }}
          </For>
        </div>
      </div>
      <Show when={props.track}>
        {(track) => (
          <div
            class="absolute inset-x-0 bottom-0"
            style={{ height: named ? '3px' : '4px', background: track() }}
          />
        )}
      </Show>
      {/* The mark: on a named or compact dial a thin line over the ticks
          only, never across the labels. */}
      <span
        class="fm-round absolute -translate-x-1/2 rounded-[2px] transition-[height] duration-100"
        style={{
          left: `${tape() / 2}px`,
          bottom: named ? '5px' : compact ? '8px' : '4px',
          width: fine ? '2px' : '4px',
          height: named
            ? active()
              ? '25px'
              : '21px'
            : compact
              ? active()
                ? '28px'
                : '24px'
              : active()
                ? '30px'
                : '24px',
          background: 'var(--m-mark)',
          'box-shadow': fine ? 'none' : '0 0 0 1px rgb(0 0 0 / 0.55)',
        }}
      />
      <Show when={every}>
        <span
          class={`absolute top-[3px] -translate-x-1/2 font-medium whitespace-nowrap tabular-nums ${NOTE}`}
          style={{ left: `${tape() / 2}px`, color: '#fff' }}
        >
          {label(props.value)}
        </span>
      </Show>
    </RowCard>
  );
  if (!compact) return card;
  /* The value beside the scale, as a slider shows it. */
  return (
    <div class="flex items-center" style={{ width: `${props.width}px` }}>
      {card}
      <span
        class="flex shrink-0 items-center justify-end gap-[7px] pr-[10px] text-[22px] leading-none font-medium tabular-nums"
        style={{
          width: `${props.readout}px`,
          color: props.focused || active() ? '#fff' : 'rgb(255 255 255 / 0.8)',
        }}
      >
        <Show when={props.changed}>
          <span class="size-[6px] rounded-full" style={{ background: EDITED }} />
        </Show>
        {label(props.value)}
      </span>
    </div>
  );
}

/* A stepped setting as a slider, drawn on the row itself: a track with a stop
   at each step, filled from zero to the thumb, and the value at the row's
   right end. It is quiet until its row is focused, then the fill and thumb
   turn white. A sideways drag moves the thumb with the finger, a step at a
   time; a tap steps once toward the tap; LEFT, RIGHT and the dial step
   through the owner's state. A vertical drag scrolls the column. */
export function Slider(props: {
  /** The value the fill starts from; 0 by default. */
  zero?: number;
  /** A step's label; signed numbers by default. */
  format?: (value: number) => string;
  value: number;
  min: number;
  max: number;
  step: number;
  width: number;
  height?: number;
  focused: boolean;
  changed: boolean;
  /** The row this slider sits in draws the surface and the focus. */
  bare?: boolean;
  /** A full detent every this many steps, counted from zero; the steps
   * between are small ones (EXPOSURE's whole stops and thirds). */
  every?: number;
  set: (value: number) => void;
  onFocus?: () => void;
}) {
  const VALUE_WIDTH = 56;
  const LEFT = 12;
  const count = () => Math.round((props.max - props.min) / props.step) + 1;
  const indexOf = (v: number) => (v - props.min) / props.step;
  const length = () => props.width - LEFT - VALUE_WIDTH - 14;
  const pitch = () => length() / Math.max(1, count() - 1);
  const zero = () => Math.max(0, Math.min(count() - 1, indexOf(props.zero ?? 0)));
  const label = (v: number) => (props.format ?? signed)(v);
  /* The thumb's position in steps while a finger holds it. */
  const [held, setHeld] = createSignal<number | null>(null);
  const shown = () => held() ?? indexOf(props.value);
  const lit = () => props.focused || held() !== null;
  let gesture: { x: number; y: number; start: number; axis: 'x' | 'y' | null } | undefined;
  const clamp = (i: number) => Math.max(0, Math.min(count() - 1, i));
  const commit = (i: number) => {
    const step = Math.round(clamp(i));
    if (step !== Math.round(indexOf(props.value))) props.set(props.min + step * props.step);
  };
  const scaleOf = (el: Element) =>
    (el as HTMLElement).offsetWidth / el.getBoundingClientRect().width;
  const motion = () => (held() === null ? 'left 150ms ease-out, width 150ms ease-out' : 'none');
  return (
    <div
      class="relative shrink-0 overflow-hidden select-none"
      style={{
        width: `${props.width}px`,
        height: `${props.height ?? 44}px`,
        'touch-action': 'pan-y',
        ...(props.bare ? {} : TRACK(lit())),
      }}
      onPointerDown={(e) => {
        props.onFocus?.();
        gesture = { x: e.clientX, y: e.clientY, start: indexOf(props.value), axis: null };
      }}
      onPointerMove={(e) => {
        if (!gesture) return;
        const k = scaleOf(e.currentTarget);
        const dx = (e.clientX - gesture.x) * k;
        const dy = (e.clientY - gesture.y) * k;
        if (!gesture.axis) {
          if (Math.abs(dx) > 8 && Math.abs(dx) > Math.abs(dy)) {
            gesture.axis = 'x';
            e.currentTarget.setPointerCapture(e.pointerId);
          } else if (Math.abs(dy) > 8) gesture.axis = 'y';
        }
        if (gesture.axis !== 'x') return;
        const at = clamp(gesture.start + dx / pitch());
        setHeld(at);
        commit(at);
      }}
      onPointerUp={(e) => {
        const g = gesture;
        gesture = undefined;
        if (!g) return;
        if (g.axis === 'x') setHeld(null);
        else if (!g.axis) {
          const box = e.currentTarget.getBoundingClientRect();
          const x = (e.clientX - box.left) * scaleOf(e.currentTarget) - LEFT;
          const at = indexOf(props.value);
          commit(at + (x > at * pitch() ? 1 : -1));
        }
      }}
      onPointerCancel={() => {
        gesture = undefined;
        setHeld(null);
      }}
    >
      <div
        class="absolute top-1/2"
        style={{ left: `${LEFT}px`, width: `${length()}px`, height: '0' }}
      >
        <span
          class="absolute inset-x-0 -top-[3px] h-[5px] rounded-[3px]"
          style={{
            /* The look's track: flat dark gray in BLACK, sunken in EMBOSSED. */
            background: 'var(--m-slider, #3a3a3a)',
            'box-shadow': 'var(--m-slider-edge, none)',
          }}
        />
        <For each={Array.from({ length: count() }, (_, i) => i)}>
          {(i) => {
            const stop = () =>
              props.every !== undefined && (i - Math.round(zero())) % props.every === 0;
            const mark = () => i === Math.round(zero()) || stop();
            /* Steps closer than a detent can be drawn show only the full
               ones (ANGLE's half degrees). */
            return (
              <Show when={mark() || pitch() >= 3}>
                <span
                  class="absolute top-[7px] w-[2px] -translate-x-1/2"
                  style={{
                    left: `${i * pitch()}px`,
                    height: mark() ? '8px' : props.every ? '4px' : '5px',
                    background: `rgb(255 255 255 / ${mark() ? 0.5 : 0.24})`,
                  }}
                />
              </Show>
            );
          }}
        </For>
        <span
          class="absolute -top-[3px] h-[5px] rounded-[3px]"
          style={{
            left: `${Math.min(zero(), shown()) * pitch()}px`,
            width: `${Math.abs(shown() - zero()) * pitch()}px`,
            background: lit() ? '#fff' : 'rgb(255 255 255 / 0.4)',
            transition: `${motion()}, background 120ms`,
          }}
        />
        <span
          class="absolute -top-[12px] h-[24px] w-[12px] -translate-x-1/2 rounded-[4px]"
          style={{
            left: `${shown() * pitch()}px`,
            background: lit() ? '#fff' : 'rgb(164 164 168)',
            'box-shadow': 'var(--m-thumb-shadow, none)',
            transition: `${motion()}, background 120ms`,
          }}
        />
      </div>
      <span
        class="absolute inset-y-0 right-[10px] flex items-center gap-[7px] text-[22px] leading-none font-medium tabular-nums"
        style={{ color: lit() ? '#fff' : 'rgb(255 255 255 / 0.8)' }}
      >
        <Show when={props.changed}>
          <span class="size-[6px] rounded-full" style={{ background: EDITED }} />
        </Show>
        {label(props.value)}
      </span>
      <Show when={props.focused && !props.bare}>
        <span
          class="pointer-events-none absolute inset-0 z-20 rounded-[inherit]"
          style={{ 'box-shadow': 'var(--m-focus-edge)' }}
        />
      </Show>
    </div>
  );
}

/** Two to four options side by side, the chosen one a white plate: ON/OFF and
 * other short choices, where a strip would hide what there is to choose. */
export function Switch(props: {
  items: readonly string[];
  value: number;
  focused: boolean;
  width?: number;
  pick: (i: number) => void;
  onFocus?: () => void;
}) {
  return (
    <div
      class="flex h-[47px] shrink-0 items-center gap-[4px] px-[5px]"
      style={{ ...TRACK(props.focused), width: props.width ? `${props.width}px` : undefined }}
      onPointerDown={() => props.onFocus?.()}
    >
      <For each={[...props.items]}>
        {(item, i) => (
          <button
            type="button"
            class={`flex h-[37px] grow basis-0 items-center justify-center rounded-[10px] font-medium ${TEXT}`}
            style={props.value === i() ? CHOSEN : { color: 'rgb(255 255 255 / 0.6)' }}
            onClick={() => props.pick(i())}
          >
            {item}
          </button>
        )}
      </For>
    </div>
  );
}
