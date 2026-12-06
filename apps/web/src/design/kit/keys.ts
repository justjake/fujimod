/** The camera's keys, as every screen in the kit receives them. */
export type Key =
  | 'up'
  | 'down'
  | 'left'
  | 'right'
  | 'ok'
  | 'back'
  | 'rear-'
  | 'rear+'
  | 'rear-push'
  | 'front-'
  | 'front+'
  | 'q'
  | 'fn'
  | 'ael'
  | 'afl'
  | 'erase'
  | 'erase-hold'
  | 'play';

/** A keyboard key for each camera key, so nothing needs a mouse. */
export const KEYBOARD: Readonly<Record<string, Key>> = {
  ArrowUp: 'up',
  ArrowDown: 'down',
  ArrowLeft: 'left',
  ArrowRight: 'right',
  Enter: 'ok',
  Escape: 'back',
  Backspace: 'back',
  '[': 'rear-',
  ']': 'rear+',
  r: 'rear-push',
  ',': 'front-',
  '.': 'front+',
  q: 'q',
  f: 'fn',
  a: 'ael',
  s: 'afl',
  Delete: 'erase',
  x: 'erase',
  p: 'play',
};

/** The key for a keyboard event, or none. Shift with ERASE, or ERASE held
 * until it repeats, is the held ERASE. */
export function keyOf(event: KeyboardEvent): Key | undefined {
  if (event.metaKey || event.ctrlKey || event.altKey) return undefined;
  const key = KEYBOARD[event.key.length === 1 ? event.key.toLowerCase() : event.key];
  if (key === 'erase' && (event.shiftKey || event.repeat)) return 'erase-hold';
  return key;
}

/** A legend's keycaps: one per key or pair of keys it can name. */
export type Keycap =
  | 'left-right'
  | 'up-down'
  | 'pad'
  | 'ok'
  | 'back'
  | 'left-back'
  | 'disp'
  | 'rear'
  | 'rear-push'
  | 'front'
  | 'q'
  | 'fn'
  | 'ael'
  | 'afl'
  | 'erase';

export const KEYCAP_GLYPHS: Record<Keycap, string> = {
  'left-right': '◀ ▶',
  'up-down': '▲ ▼',
  pad: '▲▼◀▶',
  ok: 'OK',
  back: 'BACK',
  'left-back': '◀ / BACK',
  disp: 'DISP',
  rear: 'REAR',
  'rear-push': 'PUSH',
  front: 'FRONT',
  q: 'Q',
  fn: 'Fn',
  ael: 'AE-L',
  afl: 'AF-L',
  erase: 'ERASE',
};

/** The same keycaps on a keyboard, for a desktop window. */
export const KEYBOARD_GLYPHS: Record<Keycap, string> = {
  'left-right': '← →',
  'up-down': '↑ ↓',
  pad: '←→↑↓',
  ok: 'ENTER',
  back: 'ESC',
  'left-back': '← / ESC',
  disp: 'ESC',
  rear: '[ ]',
  'rear-push': 'R',
  front: ', .',
  q: 'Q',
  fn: 'F',
  ael: 'A',
  afl: 'S',
  erase: 'X',
};

/** The keys a tap on a pair's left and right halves sends. */
export const KEYCAP_PAIR: Partial<Record<Keycap, readonly [Key, Key]>> = {
  'left-right': ['left', 'right'],
  'up-down': ['up', 'down'],
  rear: ['rear-', 'rear+'],
  front: ['front-', 'front+'],
};

/** The key a tap on a legend entry sends, where a single key fits. */
export const KEYCAP_KEY: Partial<Record<Keycap, Key>> = {
  ok: 'ok',
  back: 'back',
  'left-back': 'back',
  disp: 'back',
  'rear-push': 'rear-push',
  q: 'q',
  fn: 'fn',
  ael: 'ael',
  afl: 'afl',
  erase: 'erase',
};
