import type { JSX } from '@solidjs/web';

/* The editors' materials. Each names a CSS variable the page's look (Glass,
   High contrast, Fujimod menu) defines, so the custom settings editor and the
   film editor share one design language. */

export const ACCENT = 'var(--m-accent)';
/* Text sizes are the camera menus' own, in camera pixels; nothing is smaller
   than its key legends. */
/** Names on cards over the picture: the menus' group labels. */
export const LABEL = 'text-[30px] leading-none';
/** Section headings and values being set: the menus' group titles. */
export const HEADING = 'text-[28px] leading-none';
/** Choices, buttons and control names: the menus' title bars. */
export const TEXT = 'text-[24px] leading-none';
/** Second lines and summaries: the menus' detail lines. */
export const DETAIL = 'text-[23px] leading-none';
/** Key legends, scale numbers and readouts: the camera's key hints. */
export const SMALL = 'text-[21px] leading-none';

/** A chip over the picture: key hints, name cards. */
export const GLASS: JSX.CSSProperties = {
  background: 'var(--m-chip)',
  'box-shadow': 'var(--m-chip-edge)',
  color: '#fff',
};

/* The editors' own sizes, for a dense column beside the picture: values and
   options, labels and legends, fine print, and section headings. */
/** Values and options in a row. */
export const VALUE = 'text-[20px] leading-none';
/** Labels beside controls, key legends and captions. */
export const NOTE = 'text-[17px] leading-none';
/** Scale numbers and second lines. */
export const FINE = 'text-[15px] leading-none';
/** Section headings: the smallest text, they only label. */
export const HEAD = 'text-[14px] leading-none';

/** The tab rail beside the column. */
export const RAIL_SURFACE: JSX.CSSProperties = {
  background: 'var(--m-rail, var(--m-column))',
  'box-shadow': 'var(--m-rail-edge, var(--m-column-edge))',
  'backdrop-filter': 'var(--m-column-blur, none)',
  '-webkit-backdrop-filter': 'var(--m-column-blur, none)',
  color: '#fff',
};

/** The mark on anything changed since it was opened or saved. */
export const EDITED = 'var(--m-edit, var(--m-mark))';

/** Focus on a small control (a tab, a chip, a cell), where a row's focus edge would not fit. */
export const FOCUS_RING = 'var(--m-focus-ring, var(--m-focus-edge))';

/** The column of rows down the left edge. */
export const COLUMN: JSX.CSSProperties = {
  background: 'var(--m-column)',
  'box-shadow': 'var(--m-column-edge)',
  'backdrop-filter': 'var(--m-column-blur, none)',
  '-webkit-backdrop-filter': 'var(--m-column-blur, none)',
  color: '#fff',
};

/** A row's card; the focused one brighter and rimmed. */
export const TRACK = (focused: boolean): JSX.CSSProperties => ({
  background: focused ? 'var(--m-focus)' : 'var(--m-track)',
  'border-radius': 'var(--m-radius-card, 13px)',
  'box-shadow': focused ? 'var(--m-focus-edge)' : 'var(--m-track-edge)',
});

/** The recessed strip a card's choices or scale run in. */
export const WELL: JSX.CSSProperties = {
  background: 'var(--m-well)',
  'box-shadow': 'var(--m-well-edge)',
};

/** The current choice inside a control (a strip's chosen cell, a chip, the
 * section in view): a lighter plate and nothing more. The outline belongs to
 * focus alone, so only the thing the keys act on is ever outlined. */
/** The chosen option of a multiple choice control (a strip's chosen cell, a
 * switch's option, a color chip): the selected plate with white text and
 * artwork, or with MARK COLOR CHOICES the look's mark plate and ink. */
export const CHOSEN: JSX.CSSProperties = {
  background: 'var(--m-chosen, var(--m-selected, rgb(255 255 255 / 0.24)))',
  'box-shadow': 'none',
  color: 'var(--m-chosen-ink, #fff)',
};
/** Ink on a chosen option. */
export const CHOSEN_INK = 'var(--m-chosen-ink, #fff)';

export const SELECTED: JSX.CSSProperties = {
  background: 'var(--m-selected, rgb(255 255 255 / 0.24))',
  'box-shadow': 'none',
};
