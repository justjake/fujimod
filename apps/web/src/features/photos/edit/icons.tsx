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
      {/* CUSTOM SETTINGS: the C-slot badge, a C and a placeholder X in a box. */}
      <Show when={props.id === 'recipe'}>
        <rect x="3.5" y="7.5" width="27" height="19" rx="3" {...stroke()} />
        <path d="M15.4 13.2a4.6 4.6 0 1 0 0 7.6" {...stroke()} />
        <path d="M19.5 12.5l6 9M25.5 12.5l-6 9" {...stroke()} />
      </Show>
      {/* FILM SIMULATION: a frame of 35 mm film, its sprocket holes above
          and below. */}
      <Show when={props.id === 'film'}>
        <rect x="3.5" y="6.5" width="27" height="21" rx="2.5" {...stroke()} />
        <rect x="8.5" y="13.8" width="17" height="6.4" rx="1" {...stroke()} stroke-width="2" />
        <path
          d="M7.5 9h2.5v2.2h-2.5zM13 9h2.5v2.2h-2.5zM18.5 9h2.5v2.2h-2.5zM24 9h2.5v2.2h-2.5zM7.5 22.8h2.5v2.2h-2.5zM13 22.8h2.5v2.2h-2.5zM18.5 22.8h2.5v2.2h-2.5zM24 22.8h2.5v2.2h-2.5z"
          fill={props.color}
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
      {/* LIGHT: the sun, eight even rays clear of its disc. */}
      <Show when={props.id === 'light'}>
        <circle cx="17" cy="17" r="5.5" {...stroke()} />
        <path
          d="M17 4.5v3M17 26.5v3M4.5 17h3M26.5 17h3M8.2 8.2l2.1 2.1M23.7 23.7l2.1 2.1M25.8 8.2l-2.1 2.1M10.3 23.7l-2.1 2.1"
          {...stroke()}
        />
      </Show>
      {/* COLOR: a drop with a highlight. */}
      <Show when={props.id === 'color'}>
        <path
          d="M17 4.5C13 9.5 8.5 15 8.5 20a8.5 8.5 0 0 0 17 0c0-5-4.5-10.5-8.5-15.5z"
          {...stroke()}
        />
        <path d="M12.8 20.5a4.3 4.3 0 0 0 3.2 4" {...stroke()} stroke-width="2" />
      </Show>
      <Show when={props.id === 'detail'}>
        <path d="M17 5 29 27H5z" {...stroke()} />
        <path d="M17 13v8" {...stroke()} stroke-width="2" />
      </Show>
      {/* EFFECTS: two sparkles, their sides drawn in. */}
      <Show when={props.id === 'effects'}>
        <path d="M14 8.5Q15 17 23.5 18Q15 19 14 27.5Q13 19 4.5 18Q13 17 14 8.5z" {...stroke()} />
        <path
          d="M25 4.5Q25.4 7.6 28.5 8Q25.4 8.4 25 11.5Q24.6 8.4 21.5 8Q24.6 7.6 25 4.5z"
          {...stroke()}
          stroke-width="2"
        />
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
  framing_guideline: `${featureIcons}#golden-ratio`,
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
