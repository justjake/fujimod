/* The editor's artwork: each section's icon on the rail, and each setting's
   icon on its row (the camera's own artwork, a mod's, or a word on a
   plate). */
import { Show } from 'solid-js';

import { Artwork, Wordmark, stockArtwork } from '../../../design/artwork';
import { ICON_WORDS, type RailId, type RowIcon } from './develop/model';
import featureIcons from '../../../ui/assets/feature-icons.svg?url';
import modIcons from '../../../ui/assets/mod-icons.generated.svg?url';

export type SectionIconId = RailId | 'crop' | 'output' | 'rotl' | 'rotr' | 'flip' | 'angle';

export function RailIcon(props: { id: SectionIconId; color: string; size?: number }) {
  const stroke = () => ({
    fill: 'none',
    stroke: props.color,
    'stroke-width': 2.4,
    'stroke-linecap': 'round' as const,
    'stroke-linejoin': 'round' as const,
  });
  const s = () => props.size ?? 24;
  return (
    <svg width={s()} height={s()} viewBox="0 0 34 34">
      <Show when={props.id === 'raw'}>
        <rect x="4" y="8" width="26" height="18" rx="2" {...stroke()} />
        <path d="M14 12.5v9l7.5-4.5z" fill={props.color} />
      </Show>
      <Show when={props.id === 'recipe'}>
        <rect x="6" y="5" width="22" height="24" rx="3" {...stroke()} />
        <path d="M11 12h12M11 17h12M11 22h7" {...stroke()} stroke-width="2.1" />
      </Show>
      <Show when={props.id === 'film'}>
        <rect x="5" y="5" width="24" height="24" rx="2" {...stroke()} />
        <path d="M5 10h24M5 24h24" {...stroke()} stroke-opacity="0.6" />
        <path
          d="M9 7.5h2M15 7.5h2M21 7.5h2M9 26.5h2M15 26.5h2M21 26.5h2"
          {...stroke()}
          stroke-width="2"
        />
      </Show>
      <Show when={props.id === 'curve'}>
        <rect x="5" y="5" width="24" height="24" rx="3" {...stroke()} stroke-opacity="0.5" />
        <path d="M7 27C14 26 13 9 27 7" {...stroke()} />
      </Show>
      <Show when={props.id === 'chroma'}>
        <circle cx="17" cy="17" r="10.5" {...stroke()} />
        <path d="M17 6.5a10.5 10.5 0 0 1 0 21z" fill={props.color} />
      </Show>
      <Show when={props.id === 'mix'}>
        <circle cx="12.5" cy="13.5" r="6" {...stroke()} />
        <circle cx="21.5" cy="13.5" r="6" {...stroke()} />
        <circle cx="17" cy="21.5" r="6" {...stroke()} />
      </Show>
      <Show when={props.id === 'luma'}>
        <path d="M7 24v-4M12 24v-9M17 24v-13M22 24v-7M27 24v-3" {...stroke()} />
        <path d="M5 28h24" {...stroke()} stroke-opacity="0.5" />
      </Show>
      <Show when={props.id === 'light'}>
        <circle cx="17" cy="17" r="6" {...stroke()} />
        <path
          d="M17 4v4M17 26v4M4 17h4M26 17h4M7.8 7.8l2.8 2.8M23.4 23.4l2.8 2.8M26.2 7.8l-2.8 2.8M10.6 23.4l-2.8 2.8"
          {...stroke()}
          stroke-width="2"
        />
      </Show>
      <Show when={props.id === 'color'}>
        <path d="M17 5c5.5 7 9 11 9 15a9 9 0 0 1-18 0c0-4 3.5-8 9-15z" {...stroke()} />
      </Show>
      <Show when={props.id === 'detail'}>
        <path d="M17 5 29 27H5z" {...stroke()} />
        <path d="M17 13v8" {...stroke()} stroke-width="2" />
      </Show>
      <Show when={props.id === 'effects'}>
        <path d="M17 4l2.8 8.2L28 15l-8.2 2.8L17 26l-2.8-8.2L6 15l8.2-2.8z" {...stroke()} />
      </Show>
      <Show when={props.id === 'crop'}>
        <path d="M10 4v20h20M4 10h20v20" {...stroke()} />
      </Show>
      {/* A quarter turn: the frame, and over it the arrow that turns it,
          its head on the side the frame turns toward. */}
      <Show when={props.id === 'rotl' || props.id === 'rotr'}>
        <g transform={props.id === 'rotl' ? 'matrix(-1 0 0 1 34 0)' : undefined}>
          <rect x="5" y="13" width="16" height="16" rx="2" {...stroke()} />
          <path d="M9 6h14a5 5 0 0 1 5 5v7" {...stroke()} />
          <path d="M24.5 14.5L28 18l3.5-3.5" {...stroke()} />
        </g>
      </Show>
      {/* An angle: two rays from a point and the arc between them. */}
      <Show when={props.id === 'angle'}>
        <path d="M24 9L6 27h23" {...stroke()} />
        <path d="M17 27a11 11 0 0 0-3.2-7.8" {...stroke()} stroke-width="2" />
      </Show>
      {/* A mirror: two halves about a dashed axis. */}
      <Show when={props.id === 'flip'}>
        <path d="M17 4v26" {...stroke()} stroke-width="2" stroke-dasharray="2.5 3" />
        <path d="M13 9L5 25h8z" {...stroke()} />
        <path
          d="M21 9l8 16h-8z"
          fill={props.color}
          stroke={props.color}
          stroke-width="2.4"
          stroke-linejoin="round"
        />
      </Show>
      <Show when={props.id === 'output'}>
        <path d="M17 5v14M11 13l6 6 6-6" {...stroke()} />
        <path d="M6 22v6h22v-6" {...stroke()} />
      </Show>
    </svg>
  );
}

const mod = (symbol: string) => `${modIcons}#${symbol}`;
/** Each mod setting's icon: its menu icon, or for the aspect ratio our
 * outline mark, as the camera's is a plate. */
const MOD_ICON_SYMBOLS: Record<string, string> = {
  aspect_ratio: `${featureIcons}#aspect`,
  d_range_priority: mod('mod-d-range-priority'),
  clarity: mod('mod-clarity'),
  color_chrome: mod('mod-color-chrome-effect'),
  color_chrome_blue: mod('mod-color-chrome-blue'),
  film_grain: mod('mod-film-grain-effect-item'),
  halation: mod('mod-halation-item'),
  light_leaks: mod('mod-light-leaks-item'),
  borders: mod('mod-borders-item'),
  date_stamp: mod('mod-date-stamp-item'),
};

/** A mod's setting icon, or its word when it has none. */
function ModIcon(props: { slug: string; color: string }) {
  return (
    <Show
      when={MOD_ICON_SYMBOLS[props.slug]}
      fallback={<Wordmark word={ICON_WORDS[props.slug] ?? props.slug} color={props.color} />}
    >
      {(href) => (
        <svg class="h-[26px] w-[39px] shrink-0" style={{ color: props.color }} aria-hidden="true">
          <use href={href()} />
        </svg>
      )}
    </Show>
  );
}

export function RowIconView(props: { icon: RowIcon; color: string }) {
  const i = () => props.icon;
  const word = (key: string | number, badge?: string) => (
    <Wordmark word={ICON_WORDS[key] ?? String(key)} badge={badge} color={props.color} />
  );
  return (
    <Show
      when={'stock' in i() ? (i() as { stock: number }).stock : undefined}
      fallback={
        'word' in i() ? (
          <Wordmark
            word={(i() as { word: string }).word}
            badge={(i() as { badge?: string }).badge}
            color={props.color}
          />
        ) : (
          <ModIcon slug={(i() as { mod: string }).mod} color={props.color} />
        )
      }
    >
      {(stock) => (
        <Artwork
          src={stockArtwork(stock())}
          class="-mx-[8px] h-[34px] w-[54px]"
          color={props.color}
          fallback={word(stock())}
        />
      )}
    </Show>
  );
}
