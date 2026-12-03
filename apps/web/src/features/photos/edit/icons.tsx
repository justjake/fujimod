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
      {/* CUSTOM SETTINGS: a C slot in front of the slots stacked behind it. */}
      <Show when={props.id === 'recipe'}>
        <path d="M9 5.5h17.5a3 3 0 0 1 3 3V22" {...stroke()} />
        <rect x="4.5" y="10" width="21" height="18.5" rx="3" {...stroke()} />
        <path d="M18.6 15.6a4.4 4.4 0 1 0 0 6.3" {...stroke()} />
      </Show>
      {/* FILM SIMULATION: a 35 mm cartridge, solid, its leader drawn out
          with the sprocket holes cut through it. */}
      <Show when={props.id === 'film'}>
        <path
          fill={props.color}
          fill-rule="evenodd"
          d="M8.4 7.6h5.1v1.8H8.4zM4.4 9.4H17.1v1.9h-1.3v12.5h1.3v2.1H4.4v-2.1h1v-12.5h-1zM15.8 11.3H29.1L30.2 12.3V17.1Q30.2 17.9 29.2 18.4L27.7 19.5Q26.6 19.9 26.6 21.1V22.6Q26.6 23.3 25.6 23.8H15.8zM19.3 12.6h2.3v1.8h-2.3zM22.8 12.6h2.3v1.8h-2.3zM26.2 12.6h2.3v1.8h-2.3zM19.3 20.7h2.3v1.8h-2.3zM22.8 20.7h2.3v1.8h-2.3z"
        />
      </Show>
      {/* TONE CURVE: a solid plate, a steep S cut through it, flat at black
          and white. */}
      <Show when={props.id === 'curve'}>
        <path
          fill={props.color}
          fill-rule="evenodd"
          d="M6 6H28V28H6ZM6 21.8H9C16.5 21.8 13.5 9.4 21 9.4H28V12.2H23C15.5 12.2 18.5 24.6 11 24.6H6Z"
        />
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
      {/* LIGHT: the sun, half lit, eight even rays clear of its disc. */}
      <Show when={props.id === 'light'}>
        <circle cx="17" cy="17" r="6.5" {...stroke()} />
        <path d="M17 17V10.5A6.5 6.5 0 0 1 17 23.5z" fill={props.color} />
        <path
          d="M17 3.5v2.5M17 28v2.5M3.5 17H6M28 17h2.5M7.5 7.5l1.8 1.8M24.7 24.7l1.8 1.8M26.5 7.5l-1.8 1.8M9.3 24.7l-1.8 1.8"
          {...stroke()}
        />
      </Show>
      {/* COLOR: a thermometer and its scale, for white balance. */}
      <Show when={props.id === 'color'}>
        <path d="M14 20.6V8a3 3 0 0 1 6 0v12.6a5.6 5.6 0 1 1-6 0z" {...stroke()} />
        <circle cx="17" cy="25.2" r="2.6" fill={props.color} />
        <path d="M17 22.5v-8" {...stroke()} />
        <path d="M23.5 9h3.5M23.5 13.5h2.5M23.5 18h3.5" {...stroke()} stroke-width="2" />
      </Show>
      {/* DETAIL: a sharp edge, the triangle's one half solid. */}
      <Show when={props.id === 'detail'}>
        <path d="M17 5 29 27H5z" {...stroke()} />
        <path d="M17 5v22H5z" {...stroke()} fill={props.color} />
      </Show>
      {/* EFFECTS: two solid sparkles. */}
      <Show when={props.id === 'effects'}>
        <path
          d="M14 7Q15.2 16.8 24.5 18Q15.2 19.2 14 29Q12.8 19.2 3.5 18Q12.8 16.8 14 7z"
          fill={props.color}
        />
        <path
          d="M25.5 3.5Q26 7.5 30 8Q26 8.5 25.5 12.5Q25 8.5 21 8Q25 7.5 25.5 3.5z"
          fill={props.color}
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
