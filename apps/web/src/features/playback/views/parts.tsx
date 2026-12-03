/* The pieces playback's screens are drawn from. Touch finds rows and the
   shade outside a popup by their data attributes, so the pieces keep them. */
import { For, Show } from 'solid-js';
import type { JSX } from '@solidjs/web';

import { ICONS } from '../icons';

/** One row of a list: its label and, on the right, its value and chevron. */
export interface ViewRow {
  label: string;
  value?: string;
  cls?: string;
  dim?: boolean;
  noChev?: boolean;
}

/** Markup a screen still takes from the engine as HTML, such as the screen
 * behind a popup, until that screen is a component too. */
export function Html(props: { html: string }) {
  return <div style={{ display: 'contents' }} innerHTML={props.html} />;
}

/** A list's rows; the focused one is `cur`. */
export function Rows(props: {
  rows: readonly ViewRow[];
  cur: number;
  size?: number;
  /** The focus bar slides from the row it left. */
  slide?: boolean;
}) {
  return (
    <For each={props.rows}>
      {(row, i) => (
        <div
          data-i={i()}
          class={`row${i() === props.cur ? (props.slide ? ' f bmv' : ' f') : ''}${row.dim ? ' dim' : ''}`}
          style={props.size ? { 'font-size': `${props.size}px` } : undefined}
        >
          <span>{row.label}</span>
          <span class="val">
            <span class={row.cls ?? ''}>{row.value ?? ''}</span>
            <Show when={!row.noChev}>
              <Html html={ICONS.chev} />
            </Show>
          </span>
        </div>
      )}
    </For>
  );
}

/** A key and its action at the foot of a popup. */
export function KeyAction(props: { cap: string; children: JSX.Element; end?: boolean }) {
  return (
    <div style={props.end ? { 'margin-left': 'auto' } : undefined}>
      <span class="k">{props.cap}</span>
      {props.children}
    </div>
  );
}
