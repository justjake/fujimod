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
            <span class={row.cls ?? ''}>
              <Show when={row.icon === undefined} fallback={<Html html={row.icon ?? ''} />}>
                <Show when={row.check} fallback={row.value ?? ''}>
                  <span style={{ color: '#3ec7b5' }}>{row.value} ✓</span>
                </Show>
              </Show>
            </span>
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

/** A list that scrolls inside its pane. `dy` is how far the content moved
 * since the last frame, which the stylesheet eases out. */
export function ScrollPane(props: {
  width: number;
  height: number;
  scroll: number;
  dy: number;
  children: JSX.Element;
}) {
  return (
    <div
      style={{
        position: 'absolute',
        left: '0',
        top: '48px',
        width: `${props.width}px`,
        height: `${props.height}px`,
        overflow: 'hidden',
      }}
    >
      <div
        class={`sc${props.dy ? ' scrolly' : ''}`}
        style={{
          ...(props.dy ? { '--dy': `${props.dy}px` } : {}),
          position: 'absolute',
          left: '0',
          top: `${-props.scroll}px`,
          width: `${props.width}px`,
        }}
      >
        {props.children}
      </div>
    </div>
  );
}

/** One entry of a sectioned list, placed at `y` in its scrolling content. */
export type SecEntry = { sec: string; y: number } | { row: ViewRow; i: number; y: number };

/** A sectioned list's headings and rows; the focused row is `cur`. */
export function SecRows(props: {
  entries: readonly SecEntry[];
  cur: number;
  width: number;
  size: number;
  slide: boolean;
}) {
  return (
    <For each={props.entries}>
      {(e) =>
        'sec' in e ? (
          <div
            class="sec"
            style={{ position: 'absolute', top: `${e.y}px`, width: `${props.width}px` }}
          >
            {e.sec}
          </div>
        ) : (
          <div
            data-i={e.i}
            class={`row${e.i === props.cur ? (props.slide ? ' f bmv' : ' f') : ''}${e.row.dim ? ' dim' : ''}`}
            style={{
              position: 'absolute',
              top: `${e.y}px`,
              width: `${props.width}px`,
              'font-size': `${props.size}px`,
            }}
          >
            <span>{e.row.label}</span>
            <span class="val">
              <span class={e.row.cls ?? ''}>{e.row.value ?? ''}</span>
              <Show when={!e.row.noChev}>
                <Html html={ICONS.chev} />
              </Show>
            </span>
          </div>
        )
      }
    </For>
  );
}

/** The Q panel's heading: the Q badge and either a label or the FRAME and
 * GROUP switch. */
export function QScope(props: { active: 'frame' | 'group'; hasSwitch: boolean; label: string }) {
  const badge = (
    <span
      style={{
        width: '28px',
        height: '28px',
        'border-radius': '4px',
        border: '1.5px solid #ddd',
        display: 'inline-flex',
        'align-items': 'center',
        'justify-content': 'center',
        'font-size': '17px',
        'font-weight': '700',
        'letter-spacing': '0',
      }}
    >
      Q
    </span>
  );
  const pill = (id: 'frame' | 'group', txt: string) => (
    <span
      data-qscope={id}
      style={{
        padding: '3px 10px',
        'border-radius': '4px',
        'font-size': '16px',
        'letter-spacing': '1.4px',
        cursor: 'pointer',
        ...(props.active === id
          ? { background: '#e6e6e6', color: '#111', 'font-weight': '600' }
          : { color: '#aaa', border: '1px solid #3c3c3c' }),
      }}
    >
      {txt}
    </span>
  );
  return (
    <Show
      when={props.hasSwitch}
      fallback={
        <span style={{ display: 'inline-flex', 'align-items': 'center', gap: '12px' }}>
          {badge}
          {props.label}
        </span>
      }
    >
      <span style={{ display: 'inline-flex', 'align-items': 'center', gap: '8px' }}>
        {badge}
        {pill('frame', 'FRAME')}
        {pill('group', 'GROUP')}
      </span>
    </Show>
  );
}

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
