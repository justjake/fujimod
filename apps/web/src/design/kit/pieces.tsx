/* The pieces drawings are made of. Each reads only the theme's table. */
import { For, Show } from 'solid-js';

import { KEYCAP_GLYPHS, KEYCAP_KEY, type Key } from './keys';
import type { Fact, Legend } from './terms';
import type { JSX } from '@solidjs/web';

export function Chevron() {
  return (
    <svg width="12" height="20" viewBox="0 0 12 20" aria-hidden="true">
      <path d="M2 2l8 8-8 8" fill="none" stroke="currentColor" stroke-width="2.4" />
    </svg>
  );
}

/** A burst or group's glyph. */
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
export function LockGlyph() {
  return (
    <svg
      width="18"
      height="18"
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

/** A position in a list: 3 of 12. */
export function Counter(props: { at: number; of: number }) {
  return (
    <span class="k-counter">
      <b>{props.at}</b>
      <i>/{props.of}</i>
    </span>
  );
}

/** A screen's title bar: what it shows, a note or marks at the right. */
export function TitleBar(props: {
  title: string;
  /** Beside the title: a glyph before it, a badge after. */
  before?: JSX.Element;
  after?: JSX.Element;
  children?: JSX.Element;
}) {
  return (
    <div class="k-title">
      <span class="k-title-what">
        {props.before}
        <span class="k-title-text">{props.title}</span>
        {props.after}
      </span>
      <span class="k-title-end">{props.children}</span>
    </div>
  );
}

/** Facts to read, in columns: each a name and its value. */
export function FactGrid(props: { facts: readonly Fact[]; columns?: number; class?: string }) {
  return (
    <div
      class={`k-facts ${props.class ?? ''}`}
      style={{ '--k-fact-columns': props.columns ?? 1 } as JSX.CSSProperties}
    >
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

export function Stars(props: { count: number; max: number }) {
  return (
    <span
      class="inline-flex gap-[3px]"
      role="img"
      aria-label={`Rated ${props.count} of ${props.max}`}
    >
      <For each={Array.from({ length: props.max }, (_, i) => i < props.count)}>
        {(on) => (
          <svg width="20" height="20" viewBox="0 0 24 24" aria-hidden="true">
            <path
              d="M12 2.6l2.9 6 6.6.9-4.8 4.6 1.2 6.5L12 17.5l-5.9 3.1 1.2-6.5L2.5 9.5l6.6-.9z"
              fill={on ? 'currentColor' : 'none'}
              stroke="currentColor"
              stroke-width="1.6"
            />
          </svg>
        )}
      </For>
    </span>
  );
}

export function CheckGlyph(props: { size?: number }) {
  return (
    <svg width={props.size ?? 14} height={props.size ?? 14} viewBox="0 0 14 14" aria-hidden="true">
      <path d="M2.5 7.4l3 3 6-6.6" fill="none" stroke="#fff" stroke-width="2.4" />
    </svg>
  );
}

export function CrossGlyph(props: { size?: number }) {
  return (
    <svg width={props.size ?? 12} height={props.size ?? 12} viewBox="0 0 12 12" aria-hidden="true">
      <path d="M2.5 2.5l7 7m0-7l-7 7" fill="none" stroke="#fff" stroke-width="2.4" />
    </svg>
  );
}

/** A photo's mark: picked or rejected. `pop`: it was just set. */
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

/** The amber dot of a value edited since it was saved. */
export function EditedDot() {
  return <span class="k-edited k-round" aria-label="Edited" />;
}

/** A Legend inside a menu, a sheet or a dialog: a footer bar. A tap on an
 * entry sends its key. */
export function LegendBar(props: { legend: Legend; send?: (key: Key) => void }) {
  return (
    <div class="k-legend">
      <For each={props.legend}>
        {(entry) => (
          <button
            type="button"
            class="k-legend-entry"
            data-cap={entry.cap}
            onClick={() => {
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

/** A Legend over a picture: chips at a corner. */
export function LegendChips(props: {
  legend: Legend;
  send?: (key: Key) => void;
  corner: 'top-left' | 'top-right' | 'bottom-left' | 'bottom-right';
  /** Further from the edge it sits on, in pixels: below other facts. */
  inset?: number;
}) {
  const at = () => {
    const [v, h] = props.corner.split('-');
    return { [v]: `${12 + (props.inset ?? 0)}px`, [h]: '12px' };
  };
  return (
    <div class="k-chips" style={at()}>
      <For each={props.legend}>
        {(entry) => (
          <button
            type="button"
            class="k-chip"
            data-cap={entry.cap}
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
