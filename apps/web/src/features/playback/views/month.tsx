/* A month of days, as the library's calendar draws it on the camera and in
   a larger window: the weekdays, then each day with the cover of its last
   frame, its count and the focus ring. */
import { For, Show } from 'solid-js';

import { sceneHtml } from '../icons';
import { SAMPLE_MONTH, dayOf } from '../sample-card';
import type { Photo } from '../types';
import { Html } from './parts';

export const WEEKDAYS = ['MO', 'TU', 'WE', 'TH', 'FR', 'SA', 'SU'];

export interface MonthCell {
  /** Index of the day among those with frames. */
  day: number | null;
  inMonth: boolean;
  scene: string | null;
  date: number;
  count: number;
  focus: boolean;
}

/** The month's six weeks, from Monday, for these frames; `focus` is the
 * date with the ring. */
export function monthCells(photos: readonly Photo[], focus: number | null): MonthCell[] {
  const counts = new Map<number, Photo[]>();
  for (const p of photos) {
    const d = dayOf(p.abs);
    counts.set(d, [...(counts.get(d) ?? []), p]);
  }
  const days = [...counts.keys()].sort((a, b) => a - b);
  return Array.from({ length: 42 }, (_, i) => {
    const date = i - SAMPLE_MONTH.lead + 1;
    const frames = counts.get(date) ?? [];
    const cover = frames.at(-1);
    return {
      day: frames.length ? days.indexOf(date) : null,
      inMonth: date >= 1 && date <= SAMPLE_MONTH.days,
      scene: cover ? sceneHtml(cover, 'inset:0') : null,
      date,
      count: frames.length,
      focus: date === focus,
    };
  });
}

/** The weekdays over the days, `cellH` tall each. A tap on a day passes its
 * date; a double tap opens it. */
export function MonthGrid(props: {
  cells: readonly MonthCell[];
  cellH: number;
  tap?: (date: number) => void;
  open?: (date: number) => void;
}) {
  return (
    <>
      <div style="height:24px;display:grid;grid-template-columns:repeat(7,minmax(0,1fr));gap:4px;font-size:15px;color:#9a9a9a;text-align:center;letter-spacing:1px">
        <For each={WEEKDAYS}>{(d) => <div>{d}</div>}</For>
      </div>
      <div style="display:grid;grid-template-columns:repeat(7,minmax(0,1fr));gap:4px">
        <For each={props.cells}>
          {(c) => (
            <div
              data-day={c.day ?? undefined}
              style={`position:relative;height:${props.cellH}px;overflow:hidden;background:${c.inMonth ? '#242424' : 'transparent'}`}
              onClick={() => c.inMonth && props.tap?.(c.date)}
              onDblClick={() => c.count && props.open?.(c.date)}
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
