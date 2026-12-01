/* A Setting's value drawn as a control on its row, where the room is narrow:
   a stepped range as a slider, a set of choices as a strip. Each reads only
   the theme's table; the theme decides the track, the thumb and the chosen
   cell, so a slider is a bevelled block in EMBOSSED and a flat line in
   BLACK. */
import { For, Show, createEffect, createSignal } from 'solid-js';

import type { Choice } from './terms';

/** A stepped range: a track with a stop at each step, filled from the zero
 * step to the thumb. A sideways drag moves the thumb a step at a time, a
 * tap steps once toward the tap; a vertical drag is left to the column. */
export function SliderValue(props: {
  count: number;
  index: number;
  zero: number;
  set: (index: number) => void;
}) {
  const [held, setHeld] = createSignal<number | null>(null);
  const shown = () => held() ?? props.index;
  const at = (i: number) => `${(i / Math.max(1, props.count - 1)) * 100}%`;
  const from = () => Math.min(shown(), props.zero);
  const to = () => Math.max(shown(), props.zero);
  let gesture: { x: number; y: number; start: number; axis: 'x' | 'y' | null } | undefined;
  let track: HTMLDivElement | undefined;
  const pitch = () => {
    if (!track) return 1;
    const box = track.getBoundingClientRect();
    return box.width / Math.max(1, props.count - 1);
  };
  const clamp = (i: number) => Math.max(0, Math.min(props.count - 1, Math.round(i)));
  const commit = (i: number) => {
    const next = clamp(i);
    if (next !== props.index) props.set(next);
  };
  return (
    <div
      class="k-slider"
      data-held={held() === null ? undefined : ''}
      onPointerDown={(event) => {
        gesture = { x: event.clientX, y: event.clientY, start: props.index, axis: null };
      }}
      onPointerMove={(event) => {
        if (!gesture) return;
        const dx = event.clientX - gesture.x;
        const dy = event.clientY - gesture.y;
        if (!gesture.axis) {
          if (Math.abs(dx) > 6 && Math.abs(dx) > Math.abs(dy)) {
            gesture.axis = 'x';
            event.currentTarget.setPointerCapture(event.pointerId);
          } else if (Math.abs(dy) > 6) gesture.axis = 'y';
        }
        if (gesture.axis !== 'x') return;
        event.stopPropagation();
        const next = clamp(gesture.start + dx / pitch());
        setHeld(next);
        commit(next);
      }}
      onPointerUp={(event) => {
        const g = gesture;
        gesture = undefined;
        setHeld(null);
        if (!g || g.axis || !track) return;
        const box = track.getBoundingClientRect();
        const tapped = (event.clientX - box.left) / pitch();
        commit(props.index + (tapped > props.index ? 1 : -1));
      }}
      onPointerCancel={() => {
        gesture = undefined;
        setHeld(null);
      }}
      onClick={(event) => event.stopPropagation()}
    >
      <div class="k-slider-track" ref={(el: HTMLDivElement) => (track = el)}>
        {/* A stop at each step, while there are few enough to tell apart;
            the zero step always. */}
        <For
          each={Array.from({ length: props.count }, (_, i) => i).filter(
            (i) => props.count <= 21 || i === props.zero,
          )}
        >
          {(i) => (
            <span
              class="k-slider-stop"
              data-zero={i === props.zero ? '' : undefined}
              style={{ left: at(i) }}
            />
          )}
        </For>
        <span
          class="k-slider-fill"
          style={{ left: at(from()), right: `calc(100% - ${at(to())})` }}
        />
        <span class="k-slider-thumb k-round" style={{ left: at(shown()) }} />
      </div>
    </div>
  );
}

/** A set of choices as a strip: each choice's artwork, or its name, with the
 * chosen one marked as the theme marks a chosen segment. The strip slides
 * to keep the chosen one in view; a tap chooses. */
export function StripValue(props: {
  choices: Choice[];
  index: number;
  set: (index: number) => void;
}) {
  const art = () => props.choices.some((choice) => choice.art);
  let strip: HTMLDivElement | undefined;
  const [offset, setOffset] = createSignal(0);
  const keepInView = () => {
    const cells = strip;
    const cell = cells?.children[props.index] as HTMLElement | undefined;
    const view = cells?.parentElement;
    if (!cell || !view) return;
    const left = cell.offsetLeft;
    const right = left + cell.offsetWidth;
    let next = offset();
    if (left - next < 0) next = left;
    if (right - next > view.clientWidth) next = right - view.clientWidth;
    setOffset(Math.max(0, next));
  };
  createEffect(
    () => props.index,
    () => {
      requestAnimationFrame(keepInView);
    },
  );
  const more = () => {
    const cells = strip;
    const view = cells?.parentElement;
    return {
      before: offset() > 0,
      after: !!cells && !!view && cells.scrollWidth - offset() > view.clientWidth + 1,
    };
  };
  return (
    <div class="k-strip" data-art={art() ? '' : undefined}>
      <div
        class="k-strip-cells"
        ref={(cells: HTMLDivElement) => (strip = cells)}
        style={{ transform: `translateX(${-offset()}px)` }}
      >
        <For each={props.choices}>
          {(choice, i) => (
            <span
              class="k-strip-cell"
              data-chosen={i() === props.index ? '' : undefined}
              role="button"
              aria-label={choice.name}
              onClick={(event) => {
                event.stopPropagation();
                props.set(i());
              }}
            >
              <Show when={choice.art} fallback={choice.name}>
                {(draw) => draw()()}
              </Show>
            </span>
          )}
        </For>
      </div>
      <Show when={more().before}>
        <span class="k-strip-more k-strip-before" aria-hidden="true" />
      </Show>
      <Show when={more().after}>
        <span class="k-strip-more k-strip-after" aria-hidden="true" />
      </Show>
    </div>
  );
}
