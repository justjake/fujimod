/* The pieces playback's screens are drawn from. Touch finds rows and the
   shade outside a popup by their data attributes, so the pieces keep them. */
import { For } from 'solid-js';
import type { JSX } from '@solidjs/web';

/** One row of a list: its label and, on the right, its value and chevron. */
export interface ViewRow {
  label: string;
  value?: string;
  cls?: string;
  dim?: boolean;
  noChev?: boolean;
  /** The value is the current one: teal with a check. */
  check?: boolean;
  /** The value is this icon's markup, such as a check mark. */
  icon?: string;
}

/** Markup a screen still takes from the engine as HTML, such as the screen
 * behind a popup, until that screen is a component too. */
export function Html(props: { html: string }) {
  return <div style={{ display: 'contents' }} innerHTML={props.html} />;
}

/** A screen's or popup's title bar; `right` sits at the far end. */
export function Title(props: { children: JSX.Element; right?: JSX.Element }) {
  return (
    <div class="title">
      <div class="t">{props.children}</div>
      {props.right}
    </div>
  );
}

/** The position counter in a title: `a` of `b`. */
export function Pg(props: { a: number; b: number }) {
  return (
    <div class="pg">
      <b>{props.a}</b>
      <i>/{props.b}</i>
    </div>
  );
}

/** One entry of a sectioned list, placed at `y` in its scrolling content. */
export type SecEntry = { sec: string; y: number } | { row: ViewRow; i: number; y: number };

/** The plain backdrop a screen is drawn on. */
export function Canvas() {
  return <div class="abs bgcanvas" style={{ inset: 0, background: '#1b1b1b' }} />;
}

/** The key legend along the foot of a screen: each key and what it does. */
export function Bar(props: { items: readonly (readonly [string, string])[] }) {
  return (
    <div class="bar">
      <For each={props.items}>
        {([key, text], i) => (
          <div class={i() === props.items.length - 1 && props.items.length > 2 ? 'end' : ''}>
            <span class="k">{key}</span>
            {text}
          </div>
        )}
      </For>
    </div>
  );
}
