/* Themes: each is one table of values (colors, materials, how focus is
   drawn) plus the structural choices its drawings read. The values become
   CSS variables on .fm-screen: the kit reads the --k-* names, the custom
   settings editor's materials the --m-* names. */

export type ThemeId =
  | 'embossed'
  | 'black'
  | 'high-contrast'
  | 'glass'
  | 'playback-embossed'
  | 'playback-black'
  | 'playback-glass';

/** The themes playback's screens are drawn in. */
export type PlaybackThemeId = Extract<
  ThemeId,
  'playback-embossed' | 'playback-black' | 'playback-glass'
>;

/** The themes the editor's theme switch offers. */
export type EditorThemeId = Exclude<ThemeId, PlaybackThemeId>;

export interface Theme {
  id: ThemeId;
  /** The name the theme switch shows. */
  name: string;
  /** A plain text menu row's focus: the accent stripe on a lighter plate,
   * or that plus a ring. Controls always take the ring. */
  rowFocus: 'stripe' | 'stripe-and-ring';
  /** Where a mode's places sit. */
  places: 'tabs' | 'rail';
  /** How text over a picture stays legible. */
  overPicture: 'shadow' | 'plate';
  /** Rows are plates the width of their column (EMBOSSED, BLACK, HIGH
   * CONTRAST), or cards inset from it (GLASS). */
  plates: boolean;
  /** Square corners on every plate. */
  square: boolean;
  /** The accent a screen drawn in this theme uses when its caller names none:
   * the red of playback's focus bar. */
  accent?: string;
  /** The typeface, when it is not the kit's. */
  typeface?: string;
  /** The kit's values. */
  kit: Record<string, string>;
  /** The custom settings editor's materials. */
  editor: string;
}

/** The typeface every theme sets. */
export const TYPEFACE =
  "'Roboto Condensed Variable', 'Arial Narrow', 'Inter Variable', system-ui, sans-serif";

/** The swatches REC, SET-UP and PLAY COLOR choose from, as FUJIMOD SET-UP
 * offers them. */
export const SWATCHES = [
  '#b91000',
  '#e85c00',
  '#d6a000',
  '#008c32',
  '#009688',
  '#0068d8',
  '#5856d6',
  '#963cc8',
  '#d6286e',
  '#78787e',
  '#a07850',
  '#e6e6e6',
] as const;

export type Mode = 'rec' | 'setup' | 'play';

/** Each mode's swatch, as FUJIMOD SET-UP starts them. */
export const DEFAULT_ACCENTS: Record<Mode, number> = { rec: 0, setup: 5, play: 3 };

export const MODE_NAMES: Record<Mode, string> = {
  rec: 'REC COLOR',
  setup: 'SET-UP COLOR',
  play: 'PLAY COLOR',
};

/* The marks keep one color in every theme. */
const MARKS = {
  amber: '#ffb224',
  pick: '#21a66e',
  reject: '#d63a44',
  check: '#3ec7b5',
  danger: '#ff8a80',
};

/** The typeface of playback's screens. */
export const PLAYBACK_TYPEFACE =
  "'Roboto Condensed', 'Arial Narrow', 'Inter Variable', system-ui, sans-serif";

/* Playback's three looks, read by playback.css from a .pb-screen. Its focus
   is a red bar (3.5 to 4px) on a lighter row: EMBOSSED raises each row as a
   plate, as the camera's menus do, BLACK is black with thin hairlines, and
   GLASS is alpha over the photo with specular edges. PLAYBACK_KIT holds what
   they share. */
const PLAYBACK_KIT = {
  screen: '#000',
  page: '#1b1b1b',
  ink: '#fff',
  'ink-muted': '#aaa',
  'ink-dim': '#777',
  title: '#1b1b1b',
  'title-rule': '1px solid #2c2c2c',
  'title-edge': 'none',
  'title-ink': '#ddd',
  'title-tracking': '4px',
  rail: '#111',
  'rail-line': 'none',
  tbar: '#111',
  'tbar-line': '1px solid #2c2c2c',
  bar: '#111',
  'bar-line': 'none',
  'bar-edge': 'none',
  pill: '#e6e6e6',
  'pill-radius': '8px',
  'pill-edge': 'none',
  'pill-focus': '#e6e6e6',
  'pill-focus-edge': '0 0 0 3px var(--k-accent)',
  'tab-on': '#111',
  'tab-on-focus': '#111',
  'ttab-on': '#fff',
  'ttab-focus': '#3c3c3c',
  'ttab-focus-ink': '#fff',
  'ttab-focus-edge': 'none',
  tline: '#fff',
  'tline-focus': 'var(--k-accent)',
  sep: '#444',
  tsep: '#383838',
  section: 'transparent',
  'section-line': '#2c2c2c',
  'section-ink': '#a0a0a0',
  'row-line': '#2c2c2c',
  /* A menu row's own plate. */
  row: 'transparent',
  'row-edge': 'none',
  'focus-plate': '#3c3c3c',
  'focus-plate-edge': 'none',
  stripe: '4px',
  toast: 'rgba(20, 20, 22, 0.97)',
  'toast-line': '1px solid #3c3c3c',
  'toast-radius': '5px',
  'toast-edge': 'none',
  key: 'transparent',
  'key-ink': 'inherit',
  'key-line': '1.5px solid #ccc',
  'key-radius': '4px',
  'key-edge': 'none',
  cap: 'rgba(0, 0, 0, 0.62)',
  'cap-ink': '#e2e2e2',
  'cap-line': 'none',
  'cap-radius': '4px',
  'cap-pad': '3px 10px',
  'cap-edge': 'none',
  badge: 'rgba(0, 0, 0, 0.74)',
  'badge-radius': '3px',
  'badge-edge': 'none',
  hist: 'transparent',
  'hist-line': 'none',
  'hist-radius': '0px',
  'hist-edge': 'none',
  'hist-ov': 'rgba(8, 8, 10, 0.52)',
  'hist-ov-line': '1px solid rgba(255, 255, 255, 0.22)',
  'hist-ov-radius': '4px',
  'hist-ov-edge': '0 6px 18px rgba(0, 0, 0, 0.36)',
  'hist-ov-box': 'rgba(0, 0, 0, 0.24)',
  'hist-ov-box-line': '1px solid rgba(255, 255, 255, 0.14)',
  'hist-ov-box-radius': '0px',
  'hist-ov-box-edge': 'none',
};

/* The camera's menu: a flat title band, rows raised as plates (a light line
   at the top, a dark one at the bottom) and the focused row a lighter plate,
   with EMBOSSED's measured values. */
const PLAYBACK_EMBOSSED_KIT = {
  ...PLAYBACK_KIT,
  page: '#080808',
  title: '#1e1e20',
  'title-rule': 'none',
  'title-ink': '#b4b4b4',
  section: '#080808',
  'section-line': 'transparent',
  'section-ink': '#9a9a9a',
  'row-line': '#000',
  row: '#161616',
  'row-edge': 'inset 0 1px 0 #282828, inset 0 -2px 0 #000',
  'focus-plate': '#3a3a3c',
  'focus-plate-edge': 'inset 0 1px 0 #4a4a4c, inset 0 -2px 0 #000',
  key: 'linear-gradient(#4a4a4a, #333)',
  'key-ink': '#eee',
  'key-line': '0',
  'key-edge':
    'inset 0 1px 0 rgb(255 255 255 / 0.22), inset 0 -1px 0 rgb(0 0 0 / 0.7), 0 1px 2px rgb(0 0 0 / 0.8)',
  'key-radius': '3px',
};

const PLAYBACK_BLACK_KIT = {
  ...PLAYBACK_KIT,
  screen: '#000',
  page: '#000',
  title: '#050505',
  'title-rule': '1px solid #242424',
  'title-ink': '#f0f0f0',
  'title-tracking': '3.5px',
  rail: '#080808',
  'rail-line': '1px solid #222',
  tbar: '#080808',
  'tbar-line': '1px solid #222',
  bar: '#080808',
  'bar-line': '1px solid #222',
  pill: '#f2f2f2',
  'pill-radius': '3px',
  'pill-focus': '#f2f2f2',
  'pill-focus-edge': '0 0 0 2.5px var(--k-accent)',
  'ttab-focus': '#1e1e1e',
  sep: '#262626',
  tsep: '#262626',
  section: '#0b0b0b',
  'section-line': '#202020',
  'section-ink': '#8c8c8c',
  'row-line': '#1c1c1c',
  'focus-plate': '#1f1f1f',
  'focus-plate-edge': 'inset 0 1px 0 #2d2d2d, inset 0 -1px 0 #2d2d2d',
  stripe: '3.5px',
  toast: 'rgba(6, 6, 6, 0.95)',
  'toast-line': '1px solid #363636',
  'toast-radius': '3px',
  key: '#111',
  'key-ink': '#eee',
  'key-line': '1.5px solid #999',
  'key-radius': '2px',
  cap: 'rgba(0, 0, 0, 0.82)',
  'cap-ink': '#eee',
  'cap-line': '1px solid #2b2b2b',
  'cap-radius': '2px',
  badge: 'rgba(0, 0, 0, 0.86)',
  'badge-radius': '2px',
  hist: '#070707',
  'hist-line': '1px solid #222',
  'hist-fill': '#070707',
  'hist-ov': 'rgba(6, 6, 6, 0.58)',
  'hist-ov-line': '1px solid rgba(255, 255, 255, 0.2)',
  'hist-ov-radius': '2px',
  'chip-radius': '2px',
  'chip-line': 'rgba(255, 255, 255, 0.88)',
  panel: '#060606',
  'panel-line': '#2c2c2c',
  'panel-radius': '3px',
  side: 'rgba(5, 5, 5, 0.96)',
  'side-line': '1px solid #2a2a2a',
  gcard: 'rgba(6, 6, 6, 0.92)',
  'gcard-line': '#2e2e2e',
  'gcard-radius': '3px',
  shade: 'rgba(0, 0, 0, 0.62)',
  'info-line': '#222',
  'info-row-line': '#191919',
  'info-side-line': '#222',
};

const PLAYBACK_GLASS_PLATE =
  'inset 0 1px 0 rgba(255, 255, 255, 0.43), inset 0 0 0 1px rgba(255, 255, 255, 0.155)';

const PLAYBACK_GLASS_KIT = {
  ...PLAYBACK_KIT,
  screen: '#111113',
  page: '#131315',
  title: 'rgba(0, 0, 0, 0.643)',
  'title-rule': '0',
  'title-edge': 'inset 0 -1px 0 rgba(255, 255, 255, 0.241)',
  'title-ink': '#f5f5f7',
  rail: 'rgba(19, 19, 21, 0.604)',
  'rail-edge': 'inset -1px 0 0 rgba(255, 255, 255, 0.344)',
  tbar: 'rgba(19, 19, 21, 0.76)',
  'tbar-line': '0',
  'tbar-edge': 'inset 0 -1px 0 rgba(255, 255, 255, 0.344)',
  bar: 'rgba(26, 26, 28, 0.81)',
  'bar-line': '0',
  'bar-edge': 'inset 0 1px 0 rgba(255, 255, 255, 0.241)',
  pill: 'rgba(44, 44, 46, 0.92)',
  'pill-radius': '10px',
  'pill-edge': PLAYBACK_GLASS_PLATE,
  'pill-focus': 'rgba(255, 255, 255, 0.216)',
  'pill-focus-edge': 'inset 0 0 0 2px rgba(255, 255, 255, 0.95)',
  'tab-on': '#ff9f0a',
  'tab-on-focus': '#fff',
  'ttab-on': '#ff9f0a',
  'ttab-focus': 'rgba(255, 255, 255, 0.216)',
  'ttab-focus-edge': 'inset 0 0 0 2px rgba(255, 255, 255, 0.95)',
  tline: '#ff9f0a',
  'tline-focus': 'rgba(255, 255, 255, 0.95)',
  sep: 'rgba(255, 255, 255, 0.241)',
  tsep: 'rgba(255, 255, 255, 0.241)',
  section: 'rgba(255, 255, 255, 0.04)',
  'section-line': 'rgba(255, 255, 255, 0.16)',
  'section-ink': 'rgba(235, 235, 240, 0.66)',
  'row-line': 'rgba(255, 255, 255, 0.14)',
  'focus-plate': 'rgba(255, 255, 255, 0.216)',
  'focus-plate-edge': 'inset 0 0 0 2px rgba(255, 255, 255, 0.95)',
  stripe: '0px',
  toast: 'rgba(20, 20, 22, 0.78)',
  'toast-line': '0',
  'toast-radius': '10px',
  'toast-edge': `${PLAYBACK_GLASS_PLATE}, 0 6px 20px rgba(0, 0, 0, 0.45)`,
  key: 'rgba(255, 255, 255, 0.142)',
  'key-line': '0',
  'key-radius': '5px',
  'key-edge': 'inset 0 1px 0 rgba(255, 255, 255, 0.22), inset 0 0 0 1px rgba(255, 255, 255, 0.2)',
  cap: 'rgba(20, 20, 22, 0.619)',
  'cap-ink': '#f5f5f7',
  'cap-line': '0',
  'cap-radius': '7px',
  'cap-pad': '3px 11px',
  'cap-edge': PLAYBACK_GLASS_PLATE,
  badge: 'rgba(20, 20, 22, 0.68)',
  'badge-radius': '5px',
  'badge-edge':
    'inset 0 1px 0 rgba(255, 255, 255, 0.35), inset 0 0 0 1px rgba(255, 255, 255, 0.155)',
  hist: 'rgba(0, 0, 0, 0.35)',
  'hist-line': '0',
  'hist-radius': '7px',
  'hist-edge': 'inset 0 1px 0 rgba(0, 0, 0, 0.35), inset 0 0 0 1px rgba(255, 255, 255, 0.155)',
  'hist-fill': 'transparent',
  'hist-ov': 'rgba(18, 18, 20, 0.44)',
  'hist-ov-line': '0',
  'hist-ov-radius': '8px',
  'hist-ov-edge':
    'inset 0 1px 0 rgba(255, 255, 255, 0.42), inset 0 0 0 1px rgba(255, 255, 255, 0.16), 0 8px 22px rgba(0, 0, 0, 0.34)',
  'hist-ov-box': 'rgba(0, 0, 0, 0.2)',
  'hist-ov-box-line': '0',
  'hist-ov-box-radius': '5px',
  'hist-ov-box-edge': 'inset 0 0 0 1px rgba(255, 255, 255, 0.14)',
  'chip-radius': '7px',
  chip: 'rgba(20, 20, 22, 0.619)',
  'chip-edge': PLAYBACK_GLASS_PLATE,
  shade: 'rgba(0, 0, 0, 0.22)',
  side: 'rgba(19, 19, 21, 0.68)',
  'side-edge': 'inset 1px 0 0 rgba(255, 255, 255, 0.344)',
  'side-title': 'rgba(0, 0, 0, 0.46)',
  'side-text': '0 1px 2px rgba(0, 0, 0, 0.72)',
  popup: '#1e1e20',
  'popup-radius': '8px',
  'popup-edge': 'inset 0 0 0 1px #3e3e42, 0 12px 32px rgba(0, 0, 0, 0.6)',
  'popup-side-edge': 'inset 1px 0 0 #3e3e42',
  'popup-title-edge': 'inset 0 -1px 0 #323235',
  'popup-row-line': '#323235',
  'popup-focus': '#3a3a3c',
  'popup-foot': '#161618',
  'popup-foot-edge': 'inset 0 1px 0 #323235',
  gcard: 'rgba(20, 20, 22, 0.619)',
  'gcard-radius': '8px',
  'gcard-edge': PLAYBACK_GLASS_PLATE,
  'gcard-text': '0 1px 2px rgba(0, 0, 0, 0.65)',
  'gcard-popup-edge': 'inset 0 0 0 1px #3e3e42, 0 8px 24px rgba(0, 0, 0, 0.55)',
  'info-thumb-radius': '7px',
  'info-sec-radius': '8px',
  'info-sec-edge': PLAYBACK_GLASS_PLATE,
  'info-thumb-edge': '0 0 0 1px rgba(255, 255, 255, 0.18)',
  'info-sec': 'rgba(20, 20, 22, 0.619)',
  'info-row-line': 'rgba(255, 255, 255, 0.12)',
  'info-side-line': 'rgba(255, 255, 255, 0.241)',
  'rth-radius': '4px',
  'rth-cur-edge': '0 0 0 2px rgba(255, 255, 255, 0.95)',
  'ring-line': '2px solid rgba(255, 255, 255, 0.95)',
  'ring-edge': '0 0 0 1px rgba(0, 0, 0, 0.6)',
  'ring-radius': '4px',
  hudpill: 'rgba(20, 20, 22, 0.619)',
  'hudpill-edge': PLAYBACK_GLASS_PLATE,
  'hudpill-radius': '7px',
};

const BLACK_KIT = {
  page: '#000',
  ink: '#f0f0f0',
  'ink-dim': '#777',
  'ink-muted': '#9a9a9a',
  title: '#050505',
  'title-edge': 'inset 0 -1px 0 #242424',
  section: '#0b0b0b',
  'section-ink': '#8c8c8c',
  plate: 'transparent',
  'plate-edge': 'inset 0 -1px 0 #1c1c1c',
  'focus-plate': '#1f1f1f',
  'focus-plate-edge': 'inset 0 1px 0 #2d2d2d, inset 0 -1px 0 #2d2d2d',
  ring: 'inset 0 0 0 2px #fff',
  'row-ring': 'none',
  stripe: '3.5px',
  panel: '#060606',
  'panel-edge': 'inset 0 0 0 1px #2c2c2c',
  scrim: 'rgb(0 0 0 / 0.55)',
  legend: '#080808',
  'legend-edge': 'inset 0 1px 0 #222',
  keycap: '#e6e6e6',
  'keycap-ink': '#000',
  chip: 'rgb(0 0 0 / 0.74)',
  'chip-edge': 'inset 0 0 0 1px #2c2c2c',
  track: '#1c1c1c',
  'track-edge': 'none',
  thumb: '#f0f0f0',
  well: '#000',
  'well-edge': 'inset 0 0 0 1px #1c1c1c',
  message: '#e6e6e6',
  'message-ink': '#000',
  radius: '0px',
  'over-text': '0 1px 2px rgb(0 0 0 / 0.9), 0 0 6px rgb(0 0 0 / 0.6)',
  /* A slider: a hairline, a thin bar for the thumb. */
  'slider-track': '#3a3a3a',
  'slider-track-h': '2px',
  'slider-track-edge': 'none',
  'slider-track-radius': '0px',
  'slider-fill': '#8a8a8a',
  'slider-fill-on': '#fff',
  'slider-stop': '#4a4a4a',
  'slider-thumb': '#bdbdbd',
  'slider-thumb-on': '#fff',
  'slider-thumb-w': '4px',
  'slider-thumb-h': '22px',
  'slider-thumb-radius': '0px',
  'slider-thumb-edge': 'none',
  /* The chosen segment of a strip: a light pill; with artwork, a plate
     underlined in the ink. */
  chosen: '#e6e6e6',
  'chosen-ink': '#000',
  'chosen-edge': 'none',
  'chosen-art': '#262626',
  'chosen-art-ink': '#fff',
  'chosen-art-edge': 'inset 0 -2px 0 #fff',
  rail: '#000',
  'rail-edge': 'inset 1px 0 0 #1c1c1c',
};

const EMBOSSED_KIT = {
  ...BLACK_KIT,
  page: '#080808',
  /* The camera's title bar: one flat band. */
  title: '#1e1e20',
  'title-edge': 'none',
  'title-ink': '#b4b4b4',
  section: '#080808',
  'section-ink': '#9a9a9a',
  plate: '#161616',
  'plate-edge': 'inset 0 1px 0 #282828, inset 0 -2px 0 #000',
  'focus-plate': '#3a3a3c',
  'focus-plate-edge': 'inset 0 1px 0 #4a4a4c, inset 0 -2px 0 #000',
  panel: '#1e1e20',
  'panel-edge': 'inset 0 0 0 1px #3e3e42, 0 10px 28px rgb(0 0 0 / 0.9)',
  legend: '#141414',
  'legend-edge': 'inset 0 1px 0 #2a2a2a',
  chip: 'linear-gradient(#3a3a3a, #262626)',
  'chip-edge': 'inset 0 1px 0 rgb(255 255 255 / 0.2), inset 0 -1px 0 rgb(0 0 0 / 0.7)',
  track: 'linear-gradient(#262626, #1a1a1a)',
  'track-edge': 'inset 0 1px 0 rgb(255 255 255 / 0.12), inset 0 -1px 0 rgb(0 0 0 / 0.8)',
  well: 'linear-gradient(#060606, #121212)',
  'well-edge': 'inset 0 2px 3px rgb(0 0 0 / 0.9), inset 0 -1px 0 rgb(255 255 255 / 0.1)',
  /* A slider: a sunken well, a raised block for the thumb. */
  'slider-track': 'linear-gradient(#050505, #121212)',
  'slider-track-h': '6px',
  'slider-track-edge': 'inset 0 1px 2px rgb(0 0 0 / 0.9), 0 1px 0 rgb(255 255 255 / 0.09)',
  'slider-track-radius': '3px',
  'slider-fill': 'rgb(255 255 255 / 0.3)',
  'slider-fill-on': 'rgb(255 255 255 / 0.85)',
  'slider-stop': 'rgb(255 255 255 / 0.22)',
  'slider-thumb': 'linear-gradient(#5c5c5e, #38383a)',
  'slider-thumb-on': 'linear-gradient(#f6f6f6, #c4c4c6)',
  'slider-thumb-w': '12px',
  'slider-thumb-h': '24px',
  'slider-thumb-radius': '2px',
  'slider-thumb-edge':
    'inset 0 1px 0 rgb(255 255 255 / 0.35), inset 0 -1px 0 rgb(0 0 0 / 0.55), 0 1px 3px rgb(0 0 0 / 0.9)',
  chosen: 'linear-gradient(#f0f0f0, #cfcfcf)',
  'chosen-edge': 'inset 0 1px 0 #fff, 0 1px 2px rgb(0 0 0 / 0.8)',
  'chosen-art': 'linear-gradient(#4a4a4c, #323234)',
  'chosen-art-edge': 'inset 0 1px 0 rgb(255 255 255 / 0.25), 0 1px 2px rgb(0 0 0 / 0.8)',
  rail: '#080808',
  'rail-edge': 'inset 1px 0 0 #000, inset 2px 0 0 #323234',
};

const HIGH_CONTRAST_KIT = {
  ...BLACK_KIT,
  ink: '#fff',
  'ink-dim': '#8a8a8a',
  'ink-muted': '#c8c8c8',
  'plate-edge': 'inset 0 -1px 0 #555',
  'focus-plate': '#262626',
  ring: 'inset 0 0 0 3px #fff',
  'row-ring': 'inset 0 0 0 3px #fff',
  stripe: '6px',
  'panel-edge': 'inset 0 0 0 2px #fff',
  'legend-edge': 'inset 0 2px 0 #fff',
  keycap: '#fff',
  track: '#333',
  'track-edge': 'inset 0 0 0 1px #fff',
  'well-edge': 'inset 0 0 0 1px #fff',
  'section-ink': '#c8c8c8',
  /* A slider: white lines and a white block outlined in black. */
  'slider-track': '#fff',
  'slider-fill': '#fff',
  'slider-fill-on': '#fff',
  'slider-stop': '#fff',
  'slider-thumb': '#c8c8c8',
  'slider-thumb-w': '8px',
  'slider-thumb-h': '28px',
  'slider-thumb-edge': '0 0 0 2px #000',
  chosen: '#fff',
  'chosen-art': '#fff',
  'chosen-art-ink': '#000',
  'chosen-art-edge': 'none',
  'rail-edge': 'inset 2px 0 0 #fff',
};

const GLASS_KIT = {
  ...BLACK_KIT,
  page: 'rgb(14 14 16 / 0.62)',
  title: 'rgb(0 0 0 / 0.35)',
  'title-edge': 'inset 0 -1px 0 rgb(255 255 255 / 0.14)',
  section: 'transparent',
  'section-ink': 'rgb(255 255 255 / 0.62)',
  plate: 'rgb(40 40 44 / 0.42)',
  'plate-edge': 'inset 0 1px 0 rgb(255 255 255 / 0.22), inset 0 0 0 1px rgb(255 255 255 / 0.08)',
  'focus-plate': 'rgb(255 255 255 / 0.2)',
  'focus-plate-edge': 'inset 0 0 0 1px rgb(255 255 255 / 0.3)',
  panel: 'rgb(30 30 34 / 0.78)',
  'panel-edge': 'inset 0 1px 0 rgb(255 255 255 / 0.28), inset 0 0 0 1px rgb(255 255 255 / 0.1)',
  scrim: 'rgb(0 0 0 / 0.3)',
  legend: 'rgb(20 20 24 / 0.6)',
  'legend-edge': 'inset 0 1px 0 rgb(255 255 255 / 0.16)',
  chip: 'rgb(20 20 24 / 0.56)',
  'chip-edge': 'inset 0 1px 0 rgb(255 255 255 / 0.28), inset 0 0 0 1px rgb(255 255 255 / 0.1)',
  track: 'rgb(255 255 255 / 0.16)',
  well: 'rgb(0 0 0 / 0.3)',
  'well-edge': 'inset 0 1px 0 rgb(0 0 0 / 0.3)',
  radius: '12px',
  /* A slider: a translucent pill, a round thumb. */
  'slider-track': 'rgb(255 255 255 / 0.18)',
  'slider-track-h': '6px',
  'slider-track-radius': '3px',
  'slider-fill': 'rgb(255 255 255 / 0.45)',
  'slider-fill-on': '#fff',
  'slider-stop': 'transparent',
  'slider-thumb': 'rgb(235 235 240)',
  'slider-thumb-w': '20px',
  'slider-thumb-h': '20px',
  'slider-thumb-radius': '10px',
  'slider-thumb-edge': '0 1px 4px rgb(0 0 0 / 0.5)',
  chosen: 'rgb(255 255 255 / 0.9)',
  'chosen-art': 'rgb(255 255 255 / 0.24)',
  'chosen-art-edge': 'inset 0 0 0 1px rgb(255 255 255 / 0.3)',
  rail: 'rgb(0 0 0 / 0.25)',
  'rail-edge': 'inset 1px 0 0 rgb(255 255 255 / 0.14)',
};

/** The custom settings editor's materials for the flat themes. */
const BLACK_EDITOR = `
    --m-popup: #060606; --m-popup-edge: inset 0 0 0 1px #2c2c2c; --m-cursor: #1f1f1f; --m-cursor-edge: inset 0 0 0 0 transparent; --m-separator: #1c1c1c; --m-check: ${MARKS.check};
    --m-column: #000; --m-column-edge: inset -1px 0 0 #1e1e1e;
    --m-rail: #000; --m-rail-edge: inset -1px 0 0 #1e1e1e;
    --m-panel: #060606;
    --m-group: transparent; --m-group-edge: none; --m-group-gap: 0px; --m-group-margin: -6px; --m-group-margin-end: -4px;
    --m-cell: transparent; --m-cell-edge: inset 0 -1px 0 #1c1c1c, inset -1px 0 0 #1c1c1c;
    --m-chip: #0a0a0a; --m-chip-edge: inset 0 0 0 1px #2c2c2c;
    --m-track: transparent; --m-track-edge: none;
    --m-focus: #1f1f1f; --m-focus-edge: inset 0 0 0 2px #fff;
    --m-divider: inset 0 1px 0 #1c1c1c;
    --m-well: transparent; --m-well-edge: none;
    --m-slider: #3a3a3a; --m-slider-edge: none; --m-thumb-shadow: none;
    --m-subpanel: #0b0b0b; --m-subpanel-edge: inset 0 1px 0 #222, inset 0 -1px 0 #222; --m-rail-capsule-edge: inset 0 0 0 1px #222;
    --m-subcell: transparent; --m-subcell-edge: inset 0 -1px 0 #222;
    --m-subdivider: inset 0 1px 0 #222;
    --m-mark: var(--k-accent); --m-mark-plate: var(--k-accent); --m-mark-ink: #fff;
    --m-edit: ${MARKS.amber};
    --m-accent: var(--k-accent); --m-confirm: var(--k-accent);
    --m-title: #050505; --m-text-area: #000; --m-tray: #050505;
    --m-key: #1f1f1f; --m-key-special: #0d0d0d;
    --m-key-edge: inset 0 0 0 1px #2c2c2c;
    --m-key-focus: inset 0 0 0 2px #fff;`;

/* After the X100VI's embossed menus: a near-black page, full-bleed raised
   rows with a light top hairline and a black bottom shadow, beveled dials. */
const EMBOSSED_EDITOR = `
    --m-popup: #1e1e20; --m-popup-edge: inset 0 0 0 1px #3e3e42; --m-cursor: #3a3a3c; --m-cursor-edge: inset 0 0 0 0 transparent; --m-separator: #323235; --m-check: ${MARKS.check};
    --m-column: #080808; --m-column-edge: inset -1px 0 0 #000, inset -2px 0 0 rgb(255 255 255 / 0.1);
    --m-rail: #080808; --m-rail-edge: inset -1px 0 0 #000, inset -2px 0 0 #323234;
    --m-panel: linear-gradient(#1b1b1b, #0e0e0e);
    --m-group: transparent; --m-group-edge: none; --m-group-gap: 0px; --m-group-margin: -6px; --m-group-margin-end: -4px;
    --m-cell: #161616; --m-cell-edge: inset 0 1px 0 #282828, inset 0 -2px 0 #000, inset -1px 0 0 #000;
    --m-chip: linear-gradient(#3a3a3a, #262626); --m-chip-edge: inset 0 1px 0 rgb(255 255 255 / 0.2), inset 0 -1px 0 rgb(0 0 0 / 0.7), 0 1px 2px rgb(0 0 0 / 0.6);
    --m-track: linear-gradient(#262626, #1a1a1a); --m-track-edge: inset 0 1px 0 rgb(255 255 255 / 0.12), inset 0 -1px 0 rgb(0 0 0 / 0.8), 0 1px 0 rgb(0 0 0 / 0.9);
    --m-focus: #3a3a3c; --m-focus-edge: inset 0 0 0 2px #fff;
    --m-divider: inset 0 1px 0 #000, inset 0 2px 0 rgb(255 255 255 / 0.09);
    --m-well: linear-gradient(#060606, #121212); --m-well-edge: inset 0 2px 3px rgb(0 0 0 / 0.9), inset 0 -1px 0 rgb(255 255 255 / 0.1);
    --m-slider: #2c2c2c; --m-slider-edge: inset 0 1px 1px rgb(0 0 0 / 0.8), 0 1px 0 rgb(255 255 255 / 0.08); --m-thumb-shadow: 0 1px 3px rgb(0 0 0 / 0.7);
    --m-subpanel: #1e1e1e; --m-subpanel-edge: inset 0 7px 8px -5px rgb(0 0 0 / 0.95), inset 0 1px 0 #000, inset 0 -1px 0 #343434; --m-rail-capsule-edge: inset 0 4px 5px -3px rgb(0 0 0 / 0.9), inset 0 0 0 1px #343434;
    --m-subcell: #2a2a2a; --m-subcell-edge: inset 0 1px 0 #3a3a3a, inset 0 -2px 0 #0c0c0c;
    --m-subdivider: inset 0 1px 0 #0a0a0a, inset 0 2px 0 #303030;
    --m-mark: var(--k-accent); --m-mark-plate: var(--k-accent); --m-mark-ink: #fff;
    --m-edit: ${MARKS.amber};
    --m-accent: var(--k-accent); --m-confirm: var(--k-accent);
    --m-title: #1e1e20; --m-text-area: rgb(0 0 0 / 0.82); --m-tray: #141414;
    --m-key: linear-gradient(#4a4a4a, #333); --m-key-special: linear-gradient(#2c2c2c, #1e1e1e);
    --m-key-edge: inset 0 1px 0 rgb(255 255 255 / 0.22), inset 0 -1px 0 rgb(0 0 0 / 0.7), 0 1px 2px rgb(0 0 0 / 0.8);
    --m-key-focus: inset 0 1px 0 rgb(255 255 255 / 0.4), 0 0 0 2px #fff;`;

/* BLACK with a ring on whatever has the focus and stronger edges. */
const HIGH_CONTRAST_EDITOR = `${BLACK_EDITOR}
    --m-column-edge: inset -2px 0 0 #fff;
    --m-popup-edge: inset 0 0 0 2px #fff; --m-cursor-edge: inset 0 0 0 3px #fff; --m-separator: rgb(255 255 255 / 0.4);
    --m-cell-edge: inset 0 -1px 0 #555, inset -1px 0 0 #555;
    --m-slider: #555;
    --m-focus: #262626; --m-focus-edge: inset 0 0 0 3px #fff;
    --m-divider: inset 0 2px 0 rgb(255 255 255 / 0.55);
    --m-key-edge: inset 0 0 0 1px rgb(255 255 255 / 0.5); --m-key-focus: inset 0 0 0 4px #fff;`;

export const THEMES: Record<ThemeId, Theme> = {
  embossed: {
    id: 'embossed',
    name: 'EMBOSSED',
    rowFocus: 'stripe',
    places: 'tabs',
    overPicture: 'shadow',
    plates: true,
    square: true,
    kit: EMBOSSED_KIT,
    editor: EMBOSSED_EDITOR,
  },
  black: {
    id: 'black',
    name: 'BLACK',
    rowFocus: 'stripe',
    places: 'tabs',
    overPicture: 'shadow',
    plates: true,
    square: true,
    kit: BLACK_KIT,
    editor: BLACK_EDITOR,
  },
  'high-contrast': {
    id: 'high-contrast',
    name: 'HIGH CONTRAST',
    rowFocus: 'stripe-and-ring',
    places: 'tabs',
    overPicture: 'plate',
    plates: true,
    square: true,
    kit: HIGH_CONTRAST_KIT,
    editor: HIGH_CONTRAST_EDITOR,
  },
  glass: {
    id: 'glass',
    name: 'GLASS',
    rowFocus: 'stripe',
    places: 'rail',
    overPicture: 'shadow',
    plates: false,
    square: false,
    kit: GLASS_KIT,
    /* Drawn from its three dials: glassEditor. */
    editor: '',
  },
  'playback-embossed': {
    id: 'playback-embossed',
    name: 'EMBOSSED',
    rowFocus: 'stripe',
    places: 'rail',
    overPicture: 'shadow',
    plates: true,
    square: false,
    accent: '#d0101e',
    typeface: PLAYBACK_TYPEFACE,
    kit: PLAYBACK_EMBOSSED_KIT,
    editor: '',
  },
  'playback-black': {
    id: 'playback-black',
    name: 'BLACK',
    rowFocus: 'stripe',
    places: 'rail',
    overPicture: 'shadow',
    plates: true,
    square: false,
    accent: '#e01520',
    typeface: PLAYBACK_TYPEFACE,
    kit: PLAYBACK_BLACK_KIT,
    editor: '',
  },
  'playback-glass': {
    id: 'playback-glass',
    name: 'GLASS',
    rowFocus: 'stripe',
    places: 'rail',
    overPicture: 'shadow',
    plates: false,
    square: false,
    accent: '#d0101e',
    typeface: PLAYBACK_TYPEFACE,
    kit: PLAYBACK_GLASS_KIT,
    editor: '',
  },
};

export const THEME_ORDER: EditorThemeId[] = ['embossed', 'black', 'high-contrast', 'glass'];

/** The themes of playback's Display card, in its order. */
export const PLAYBACK_THEME_ORDER: PlaybackThemeId[] = [
  'playback-black',
  'playback-embossed',
  'playback-glass',
];

/** GLASS's three dials: OPACITY (how much of the photo shows through),
 * CONTRAST (how bright edges, focus and dividers are) and LIGHTNESS (how
 * light the glass is, from smoked to pale gray). */
export interface GlassDials {
  opacity: number;
  contrast: number;
  lightness: number;
}

export const GLASS_DEFAULT: GlassDials = { opacity: 0.35, contrast: 0.6, lightness: 0 };

/** The custom settings editor's materials for GLASS at its dials. */
export function glassEditor({ opacity, contrast, lightness }: GlassDials): string {
  const mix = (a: number, b: number, t: number) => +(a + (b - a) * t).toFixed(3);
  /* A surface's gray: its dark shade at LIGHTNESS 0, a light gray at 100. */
  const gray = (dark: number, blue = 0) => {
    const v = Math.round(mix(dark, 150, lightness));
    return `${v} ${v} ${v + blue}`;
  };
  /* A surface's alpha: its own at OPACITY 0, fully opaque at 100; eased so
     the default 35 keeps the look it was tuned at. */
  const fill = (a: number) => +(a + (1 - a) * opacity ** 1.5).toFixed(3);
  const edge = (a: number) => mix(a, Math.min(1, a * 2.2), contrast);
  return `
    --m-column: rgb(${gray(mix(22, 12, opacity), 2)} / ${fill(0.58)});
    --m-column-edge: inset -1px 0 0 rgb(255 255 255 / ${edge(0.24)});
    --m-column-blur: blur(20px) saturate(1.45);
    --m-popup: #1e1e20; --m-popup-edge: inset 0 0 0 1px #3e3e42; --m-cursor: #3a3a3c; --m-cursor-edge: inset 0 0 0 0 transparent; --m-separator: #323235; --m-check: ${MARKS.check};
    --m-panel: rgb(${gray(26, 2)} / ${fill(0.84)});
    --m-group: transparent; --m-group-edge: none; --m-group-gap: 4px; --m-group-margin: 0px;
    --m-cell: rgb(${gray(28, 3)} / ${fill(0.42)}); --m-cell-edge: inset 0 1px 0 rgb(255 255 255 / ${edge(0.26)}), inset 0 0 0 1px rgb(255 255 255 / ${edge(0.11)});
    --m-chip: rgb(${gray(20, 2)} / ${fill(0.56)});
    --m-chip-edge: inset 0 1px 0 rgb(255 255 255 / ${edge(0.28)}), inset 0 0 0 1px rgb(255 255 255 / ${edge(0.11)});
    --m-track: rgb(${gray(26, 3)} / ${fill(0.36)}); --m-track-edge: inset 0 1px 0 rgb(255 255 255 / ${edge(0.22)}), inset 0 0 0 1px rgb(255 255 255 / ${edge(0.1)});
    --m-focus: rgb(255 255 255 / ${mix(0.15, 0.26, contrast)});
    --m-focus-edge: inset 0 0 0 2px rgb(255 255 255 / 0.95);
    --m-divider: inset 0 1px 0 rgb(255 255 255 / ${edge(0.14)});
    --m-accent: var(--k-accent); --m-confirm: var(--k-accent);
    --m-title: rgb(${gray(0)} / ${fill(0.55)}); --m-text-area: rgb(${gray(20, 2)} / ${fill(0.42)}); --m-tray: rgb(${gray(26, 2)} / ${fill(0.76)});
    --m-key: rgb(255 255 255 / ${mix(0.28, 0.36, contrast)}); --m-key-special: rgb(255 255 255 / ${mix(0.1, 0.17, contrast)});
    --m-key-edge: inset 0 1px 0 rgb(255 255 255 / ${mix(0, 0.25, contrast)}); --m-key-focus: inset 0 0 0 3px #fff;
    --m-well: rgb(0 0 0 / ${mix(0.18, 0.34, opacity)}); --m-well-edge: inset 0 1px 0 rgb(0 0 0 / 0.3); --m-mark: #ff9f0a;
    --m-slider: rgb(255 255 255 / ${mix(0.18, 0.28, contrast)}); --m-slider-edge: none; --m-thumb-shadow: 0 1px 3px rgb(0 0 0 / 0.5);
    --m-edit: ${MARKS.amber};
    --m-subpanel: rgb(0 0 0 / ${fill(0.42)}); --m-subpanel-edge: inset 0 3px 8px rgb(0 0 0 / 0.45), inset 0 1px 0 rgb(0 0 0 / 0.4), inset 0 -1px 0 rgb(255 255 255 / ${edge(0.16)}); --m-rail-capsule-edge: inset 0 0 0 1px rgb(255 255 255 / ${edge(0.22)});
    --m-mark-plate: rgb(44 44 46 / 0.92); --m-mark-ink: #ff9f0a;`;
}

/** A theme as CSS declarations for an .fm-screen: the kit's values, the
 * editor's materials, the accent of the mode in use, and the typeface. */
export function themeDeclarations(
  id: ThemeId,
  accent: string | undefined,
  glass: GlassDials = GLASS_DEFAULT,
): string {
  const theme = THEMES[id];
  const kit = Object.entries({ ...theme.kit, ...MARKS })
    .map(([name, value]) => `--k-${name}: ${value};`)
    .join(' ');
  const editor = id === 'glass' ? glassEditor(glass) : theme.editor;
  return `--k-accent: ${accent ?? theme.accent}; ${kit} ${editor} font-family: ${theme.typeface ?? TYPEFACE};`;
}

/** Rules that square every plate's corners in a square theme; round marks
 * (knots, swatches, dots) stay round. */
export function squareCorners(scope: string): string {
  return `${scope} .fm-screen *:not(.rounded-full):not(.fm-round) { border-radius: 0 !important; }
${scope} .fm-screen rect { rx: 0; ry: 0; }`;
}
