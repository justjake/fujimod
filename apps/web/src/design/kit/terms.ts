/* The terms a screen declares its contents in. A screen never names a row, a
   strip or a dialog: it says what is on it, and the theme's drawing decides
   how that looks, including its structure. */
import type { JSX } from '@solidjs/web';

import type { Key, Keycap } from './keys';

/** One choice of a Setting: its name, and its artwork if it has any. */
export interface Choice {
  name: string;
  art?: () => JSX.Element;
}

/** What a Setting holds. */
export type Value =
  /** One of a set of choices, by index. */
  | { kind: 'choices'; choices: Choice[]; index: number }
  /** A stepped range: each step a number or a word. A slider's fill starts
   * at `zero`, the step that means no change. */
  | { kind: 'steps'; steps: (number | string)[]; index: number; zero?: number }
  /** A rating, from none to `max` stars. */
  | { kind: 'rating'; count: number; max: number }
  | { kind: 'on-off'; on: boolean }
  | { kind: 'text'; text: string }
  /** An Editor for a value no other kind can hold (a curve, a color wheel),
   * drawn across `rows` rows. OK goes inside it; inside, its `key` takes
   * the keys until OK or BACK comes out. */
  | {
      kind: 'figure';
      rows: number;
      draw: (state: { focused: boolean; inside: boolean }) => JSX.Element;
      key: (key: Key) => boolean;
      /** What each key does inside. */
      legend: Legend;
    };

/** A named value the owner changes. Changing it shows its effect at once. */
export interface Setting {
  term: 'setting';
  id: string;
  label: string;
  /** The setting's artwork. A row with artwork, or one drawn as a control,
   * is focused with a ring, never the accent stripe. */
  icon?: () => JSX.Element;
  value: Value;
  /** Differs from the saved value. */
  edited?: boolean;
  /** Cannot be changed now. */
  disabled?: boolean;
  /** Sets the value: a choice's or a step's index, a rating, on or off, or
   * a text. */
  set: (next: number | boolean | string) => void;
  /** A list of choices previews the choice under the cursor; null ends the
   * preview without a change. */
  preview?: (index: number | null) => void;
}

/** Something OK does, and what follows. */
export interface Action {
  term: 'action';
  id: string;
  label: string;
  icon?: () => JSX.Element;
  /** A value or a count shown with it. */
  detail?: string;
  /** It opens something (a chevron); it cannot be undone (red words); or
   * it is done when chosen. */
  follows?: 'opens' | 'destroys' | 'done';
  /** The choice in effect, in a list of choices. */
  checked?: boolean;
  /** The detail recedes: a value that is none, or the default. */
  quiet?: boolean;
  /** The detail is what is in effect now. */
  current?: boolean;
  /** The detail warns: what is about to be lost. */
  warns?: boolean;
  disabled?: boolean;
  run: () => void;
}

/** A name and a value to read. */
export interface Fact {
  term: 'fact';
  label: string;
  value: string;
  /** The value is the default or none, and recedes. */
  dim?: boolean;
}

export type Item = Setting | Action | Fact;

export interface Section {
  title?: string;
  /** A note at the right of the section's header. */
  note?: string;
  items: Item[];
}

/** A titled list of sections and items. */
export interface Menu {
  title: string;
  /** A badge before the title: the key that opened it. */
  badge?: string;
  sections: Section[];
  /** What the menu acts on, where that can change: FRAME or GROUP. Front
   * dial switches it. */
  scope?: { names: string[]; index: number; set: (index: number) => void };
}

/** An answer to a Question. */
export interface Answer {
  label: string;
  /** A value or a count shown with it. */
  detail?: string;
  /** It opens something (a chevron). */
  opens?: boolean;
  /** Destroys or replaces something. */
  destroys?: boolean;
  run: () => void;
}

/** Asked before something is replaced or erased. The safe answer has the
 * focus when it opens. */
export interface Question {
  title: string;
  /** At the title's right: what the question is about. */
  note?: string;
  message: string;
  answers: Answer[];
  /** The index of the safe answer. */
  safe: number;
}

/** One entry of a Legend: a keycap and what it does now. */
export interface LegendEntry {
  cap: Keycap;
  label: string;
}

export type Legend = LegendEntry[];

/** The destinations of a mode, as tabs, a rail or a strip. */
export interface Places {
  places: {
    name: string;
    icon?: () => JSX.Element;
    count?: number;
    edited?: boolean;
    /** Set apart from the places before it, as a mode's menu is. */
    apart?: boolean;
  }[];
  index: number;
  set: (index: number) => void;
}

/** A photo and the facts shown over it, most important first: what it is,
 * the owner's marks, how it was exposed and how it was developed. The
 * theme decides where each goes and how it stays legible. */
export interface Picture {
  /** What it is: the file number, and the version shown. */
  title: string;
  /** When it was taken. */
  when?: string;
  /** What it belongs to: its group, or that it is a movie. */
  belongs?: { text: string; group: boolean };
  /** The version of the shot it is, beside what it belongs to. */
  version?: string;
  /** What it belongs to is closed, and the up key opens it. */
  opens?: boolean;
  rating?: number;
  protected?: boolean;
  mark?: 'pick' | 'reject' | null;
  /** The mark was just set. */
  markPop?: boolean;
  /** The files it is: F+RAW, or a movie's format. */
  file: string;
  /** How it was exposed: shutter speed, aperture, ISO, compensation. */
  exposure?: string[];
  /** How it was developed: the recipe, and the custom settings slot that
   * holds it. */
  look?: { recipe: string; slot?: string; size: string };
  /** How the facts are set: `neutral` in smaller type with the look in
   * plain white, `colored` with the look in its own color and its slot. */
  tone?: 'neutral' | 'colored';
  /** Frames sit under the picture, so its bottom edge is shaded taller. */
  tall?: boolean;
}

/** Whether OK can act on an item. */
export const focusable = (item: Item) => item.term !== 'fact' && !item.disabled;
