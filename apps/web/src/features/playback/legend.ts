/* Playback's keys in the design kit's terms: its hints as a kit Legend, and
   each kit key as the key playback receives. */
import type { Key, Keycap } from '../../design/kit/keys';
import type { Legend } from '../../design/kit/terms';
import type { HintMap, HintSlotId, KeyCode } from './types';

/** The keycap of each of playback's hints. */
const HINT_CAPS: Record<HintSlotId, Keycap> = {
  lr: 'left-right',
  ud: 'up-down',
  ok: 'ok',
  disp: 'disp',
  rd: 'rear',
  rp: 'rear-push',
  fd: 'front',
  q: 'q',
  fn: 'fn',
  ael: 'ael',
  afl: 'afl',
  erase: 'erase',
};

/** Playback's hints as a Legend, in the order the camera shows them. */
export const hintLegend = (hints: HintMap): Legend =>
  (Object.keys(HINT_CAPS) as HintSlotId[]).flatMap((id) => {
    const label = hints[id];
    return label ? [{ cap: HINT_CAPS[id], label: label.toUpperCase() }] : [];
  });

/** The key playback receives for each of the kit's keys. */
export const PLAYBACK_KEY: Record<Key, KeyCode> = {
  up: 'up',
  down: 'down',
  left: 'left',
  right: 'right',
  ok: 'ok',
  back: 'back',
  'rear-': 'rl',
  'rear+': 'rr',
  'rear-push': 'rp',
  'front-': 'fl',
  'front+': 'fr',
  q: 'q',
  fn: 'fn',
  ael: 'ael',
  afl: 'afl',
  erase: 'erase',
  'erase-hold': 'eraseLong',
  play: 'play',
};
