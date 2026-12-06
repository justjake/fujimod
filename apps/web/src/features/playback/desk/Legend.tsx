/* The legend along a window's foot: what each key does now. Each keycap is
   also the key: a tap presses it. A desktop names the keyboard's keys, a
   touch window the camera's. */
import { For } from 'solid-js';

import type { HintMap, HintSlotId, KeyCode } from '../types';

export interface LegendItem {
  keys: readonly KeyCode[];
  text: string;
}

/** Each key's cap on a keyboard and on the camera. */
const CAPS: Record<KeyCode, readonly [string, string]> = {
  left: ['←', '◀'],
  right: ['→', '▶'],
  up: ['↑', '▲'],
  down: ['↓', '▼'],
  ok: ['ENTER', 'OK'],
  back: ['ESC', 'BACK'],
  rl: ['[', 'R◀'],
  rr: [']', 'R▶'],
  rp: ['R', 'PUSH'],
  fl: [',', 'F◀'],
  fr: ['.', 'F▶'],
  q: ['Q', 'Q'],
  qLong: ['⇧Q', 'Q'],
  fn: ['F', 'Fn'],
  ael: ['A', 'AE-L'],
  afl: ['S', 'AF-L'],
  erase: ['X', 'ERASE'],
  eraseLong: ['⇧X', 'ERASE'],
  play: ['P', 'PLAY'],
};

/** The keys each of the camera's hints stands for. */
const SLOT_KEYS: Record<HintSlotId, readonly KeyCode[]> = {
  lr: ['left', 'right'],
  ud: ['up', 'down'],
  ok: ['ok'],
  disp: ['back'],
  rd: ['rl', 'rr'],
  rp: ['rp'],
  fd: ['fl', 'fr'],
  q: ['q'],
  fn: ['fn'],
  ael: ['ael'],
  afl: ['afl'],
  erase: ['erase'],
};

const SLOT_ORDER: readonly HintSlotId[] = [
  'lr',
  'ud',
  'ok',
  'disp',
  'rd',
  'rp',
  'fd',
  'q',
  'fn',
  'ael',
  'afl',
  'erase',
];

/** The camera's hints as legend items, in the camera's order. */
export const hintItems = (hints: HintMap): LegendItem[] =>
  SLOT_ORDER.flatMap((id) => {
    const text = hints[id];
    return text ? [{ keys: SLOT_KEYS[id], text: text.toUpperCase() }] : [];
  });

export function Legend(props: {
  items: readonly LegendItem[];
  keyboard: boolean;
  press: (k: KeyCode) => void;
}) {
  return (
    <div class="dk-legend">
      <For each={props.items}>
        {(item) => (
          <span class="dk-legend-item">
            <span class="dk-caps">
              <For each={item.keys}>
                {(k) => (
                  <button
                    type="button"
                    class="dk-cap"
                    onPointerDown={(e) => e.preventDefault()}
                    onClick={() => props.press(k)}
                  >
                    {CAPS[k][props.keyboard ? 0 : 1]}
                  </button>
                )}
              </For>
            </span>
            <span class="dk-legend-text">{item.text}</span>
          </span>
        )}
      </For>
    </div>
  );
}
