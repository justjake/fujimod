/* The pieces drawings are made of. Each reads only the theme's table. */
import { For, Show } from 'solid-js';
import type { JSX } from '@solidjs/web';

import {
  KEYBOARD_GLYPHS,
  KEYCAP_GLYPHS,
  KEYCAP_KEY,
  KEYCAP_PAIR,
  type Key,
  type Keycap,
} from './keys';
import type { Fact, Legend } from './terms';

export function Chevron() {
  return (
    <svg class="k-chevron" width="12" height="20" viewBox="0 0 12 20" aria-hidden="true">
      <path d="M2 2l8 8-8 8" fill="none" stroke="currentColor" stroke-width="2.4" />
    </svg>
  );
}

export function Stars(props: { count: number; max: number }) {
  return (
    <span
      class="k-stars inline-flex gap-[3px]"
      role="img"
      aria-label={`Rated ${props.count} of ${props.max}`}
    >
      <For each={Array.from({ length: props.max }, (_, i) => i < props.count)}>
        {(on) => (
          <>
            <svg width="20" height="20" viewBox="0 0 24 24" aria-hidden="true">
              <path
                d="M12 2.6l2.9 6 6.6.9-4.8 4.6 1.2 6.5L12 17.5l-5.9 3.1 1.2-6.5L2.5 9.5l6.6-.9z"
                fill={on ? 'currentColor' : 'none'}
                stroke="currentColor"
                stroke-width="1.6"
              />
            </svg>
            {/* A theme with its own star draws this one instead. */}
            <svg class="k-glyph-alt" width="18" height="18" viewBox="0 0 20 20" aria-hidden="true">
              <path
                d="M10 1.8l2.5 5.3 5.7.7-4.2 3.9 1.1 5.7L10 14.6l-5.1 2.8 1.1-5.7L1.8 7.8l5.7-.7z"
                fill={on ? '#fff' : 'none'}
                stroke={on ? undefined : '#999'}
                stroke-width={on ? undefined : '1.3'}
              />
            </svg>
          </>
        )}
      </For>
    </span>
  );
}

/** The mark of a group: a frame behind a frame. */
export function GroupGlyph(props: { size?: number }) {
  return (
    <svg
      width={props.size ?? 20}
      height={props.size ?? 20}
      viewBox="0 0 20 20"
      fill="none"
      stroke="currentColor"
      stroke-width="1.7"
      aria-hidden="true"
    >
      <rect x="2" y="6" width="12" height="11" rx="1" />
      <path d="M5 3.5h11.5v11" />
    </svg>
  );
}

/** The mark of a protected photo. */
export function LockGlyph(props: { size?: number }) {
  return (
    <svg
      class="k-lock"
      width={props.size ?? 18}
      height={props.size ?? 18}
      viewBox="0 0 20 20"
      fill="none"
      stroke="currentColor"
      stroke-width="1.8"
      role="img"
      aria-label="Protected"
    >
      <rect x="4" y="9" width="12" height="9" rx="1" />
      <path d="M7 9V6a3 3 0 0 1 6 0v3" />
    </svg>
  );
}

export function CheckGlyph(props: { size?: number }) {
  return (
    <svg
      class="k-checkglyph"
      width={props.size ?? 14}
      height={props.size ?? 14}
      viewBox="0 0 14 14"
      aria-hidden="true"
    >
      <path
        class="k-glyph-base"
        d="M2.5 7.4l3 3 6-6.6"
        fill="none"
        stroke="#fff"
        stroke-width="2.4"
      />
      {/* A theme with its own check mark draws this one instead. */}
      <path
        class="k-glyph-alt"
        d="M2.8 7.3l2.9 2.9 5.6-6.2"
        fill="none"
        stroke="#fff"
        stroke-width="2.2"
        stroke-linecap="round"
        stroke-linejoin="round"
      />
    </svg>
  );
}

export function CrossGlyph(props: { size?: number }) {
  return (
    <svg
      class="k-crossglyph"
      width={props.size ?? 12}
      height={props.size ?? 12}
      viewBox="0 0 12 12"
      aria-hidden="true"
    >
      <path
        class="k-glyph-base"
        d="M2.5 2.5l7 7m0-7l-7 7"
        fill="none"
        stroke="#fff"
        stroke-width="2.4"
      />
      {/* A theme with its own cross draws this one instead. */}
      <path
        class="k-glyph-alt"
        d="M3 3l6 6M9 3l-6 6"
        fill="none"
        stroke="#fff"
        stroke-width="2.1"
        stroke-linecap="round"
      />
    </svg>
  );
}

/** A photo's mark: picked or rejected. */
export function PhotoMark(props: { mark: 'pick' | 'reject' | null; pop?: boolean }) {
  return (
    <Show when={props.mark}>
      {(mark) => (
        <span
          class="k-mark k-round"
          data-mark={mark()}
          data-pop={props.pop ? '' : undefined}
          aria-label={mark() === 'pick' ? 'Picked' : 'Rejected'}
        >
          {mark() === 'pick' ? <CheckGlyph /> : <CrossGlyph />}
        </span>
      )}
    </Show>
  );
}

/** A title bar: what the screen is at the left; at the far end a counter, a
 * note or a control. */
export function TitleBar(props: {
  title: JSX.Element;
  style?: JSX.CSSProperties;
  children?: JSX.Element;
}) {
  return (
    <div class="k-title" style={props.style}>
      <span class="k-title-text">{props.title}</span>
      {props.children}
    </div>
  );
}

/** Names of which one is in effect: what a menu acts on, a sort order, a
 * view. A tap on a name passes its index. */
export function Scope(props: {
  names: readonly string[];
  index: number;
  tap?: (index: number) => void;
}) {
  return (
    <span class="k-scope">
      <For each={props.names}>
        {(name, i) => (
          <span
            data-scope={i()}
            data-on={i() === props.index ? '' : undefined}
            onClick={() => props.tap?.(i())}
          >
            {name}
          </span>
        )}
      </For>
    </span>
  );
}

/** A position in a list: 3 of 12. */
export function Counter(props: { at: number; of: number }) {
  return (
    <span class="k-counter">
      <b>{props.at}</b>
      <i>{`/${props.of}`}</i>
    </span>
  );
}

/** A section's heading, with a note at its right. */
export function SectionHeader(props: { title: string; note?: string }) {
  return (
    <div class="k-section">
      <span>{props.title}</span>
      <span>{props.note}</span>
    </div>
  );
}

/** A small label on a picture or in a title: a group, a version, a key
 * frame. */
export function Badge(props: { part?: string; style?: JSX.CSSProperties; children: JSX.Element }) {
  return (
    <span class="k-badge" data-part={props.part} style={props.style}>
      {props.children}
    </span>
  );
}

/** Facts to read, in columns: each a name and its value. */
export function FactGrid(props: { facts: Fact[] }) {
  return (
    <div class="k-facts">
      <For each={props.facts}>
        {(fact) => (
          <div class="k-fact" data-dim={fact.dim ? '' : undefined}>
            <span class="k-fact-label">{fact.label}</span>
            <span class="k-fact-value">{fact.value}</span>
          </div>
        )}
      </For>
    </div>
  );
}

/** The amber dot of a value edited since it was saved. */
export function EditedDot() {
  return <span class="k-edited k-round" aria-label="Edited" />;
}

/** The key a tap on an entry's keycap sends: a pair's half under the
 * pointer, or its single key. */
function tappedKey(cap: Keycap, event: MouseEvent): Key | undefined {
  const pair = KEYCAP_PAIR[cap];
  if (!pair) return KEYCAP_KEY[cap];
  const entry = event.currentTarget as HTMLElement;
  const box = (entry.querySelector('.k-keycap') ?? entry).getBoundingClientRect();
  return event.clientX < box.left + box.width / 2 ? pair[0] : pair[1];
}

/** A Legend inside a menu, a sheet or a dialog: a footer bar. A tap on an
 * entry sends its key; on a pair, the half tapped. `keyboard` names a
 * keyboard's keys rather than the camera's. */
export function LegendBar(props: {
  legend: Legend;
  send?: (key: Key) => void;
  /** It lies along the foot of a full screen, not inside a menu. */
  foot?: boolean;
  keyboard?: boolean;
}) {
  return (
    <div class="k-legend" data-foot={props.foot ? '' : undefined}>
      <For each={props.legend}>
        {(entry) => (
          <button
            type="button"
            class="k-legend-entry"
            onClick={(event) => {
              const key = tappedKey(entry.cap, event);
              if (key) props.send?.(key);
            }}
          >
            <span class="k-keycap">
              {(props.keyboard ? KEYBOARD_GLYPHS : KEYCAP_GLYPHS)[entry.cap]}
            </span>
            {entry.label}
          </button>
        )}
      </For>
    </div>
  );
}

/** A Legend over a picture: chips at a corner. */
export function LegendChips(props: {
  legend: Legend;
  send?: (key: Key) => void;
  corner: 'top-left' | 'top-right' | 'bottom-left' | 'bottom-right';
}) {
  const at = () => {
    const [v, h] = props.corner.split('-');
    return { [v]: '12px', [h]: '12px' };
  };
  return (
    <div class="k-chips" style={at()}>
      <For each={props.legend}>
        {(entry) => (
          <button
            type="button"
            class="k-chip"
            onClick={(event) => {
              event.stopPropagation();
              const key = KEYCAP_KEY[entry.cap];
              if (key) props.send?.(key);
            }}
          >
            <span class="k-keycap">{KEYCAP_GLYPHS[entry.cap]}</span>
            {entry.label}
          </button>
        )}
      </For>
    </div>
  );
}
