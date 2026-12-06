/* The camera's keys along a window's foot, for a window used by touch: each
   does what it does on the camera, to whichever screen has the keys. */
import { For } from 'solid-js';

import type { KeyCode } from '../types';

const KEYS: readonly { k: KeyCode; label: string; wide?: boolean }[] = [
  { k: 'back', label: 'BACK', wide: true },
  { k: 'left', label: '◀' },
  { k: 'up', label: '▲' },
  { k: 'down', label: '▼' },
  { k: 'right', label: '▶' },
  { k: 'ok', label: 'OK' },
  { k: 'q', label: 'Q' },
  { k: 'fn', label: 'Fn' },
  { k: 'play', label: 'PLAY', wide: true },
  { k: 'erase', label: 'ERASE', wide: true },
  { k: 'fl', label: 'F◀' },
  { k: 'fr', label: 'F▶' },
  { k: 'rl', label: 'R◀' },
  { k: 'rr', label: 'R▶' },
];

export function KeyBar(props: { press: (k: KeyCode) => void }) {
  return (
    <div class="dk-keys">
      <For each={KEYS}>
        {(key) => (
          <button
            type="button"
            class={key.wide ? 'dk-key wide' : 'dk-key'}
            onPointerDown={(e) => e.preventDefault()}
            onClick={() => props.press(key.k)}
          >
            {key.label}
          </button>
        )}
      </For>
    </div>
  );
}
