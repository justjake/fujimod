/* Places: a mode's destinations. A theme draws them as tabs across the top
   or a rail at the side; in a narrow column they are a rail of icons at the
   column's edge, whose title names the place. The current one is on the
   focus plate; while the keys are on the places it takes the ring. A tap
   goes there. */
import { For, Show } from 'solid-js';
import type { JSX } from '@solidjs/web';

import { EditedDot } from './pieces';
import type { Places } from './terms';

function Place(props: { places: Places; index: number; class: string; shift?: number }) {
  const place = () => props.places.places[props.index];
  const on = () => props.index === props.places.index;
  return (
    <button
      type="button"
      role="tab"
      class={props.class}
      aria-label={place().name}
      aria-selected={on() ? 'true' : 'false'}
      data-on={on() ? '' : undefined}
      data-place={props.index}
      data-moved={on() && props.shift ? '' : undefined}
      style={on() && props.shift ? { '--k-place-shift': `${props.shift}px` } : undefined}
      onClick={() => props.places.set(props.index)}
    >
      <Show
        when={place().icon}
        fallback={
          <span class="k-rail-word">
            {place().name}
            <Show when={place().count !== undefined}>
              <span class="k-place-count">{place().count}</span>
            </Show>
          </span>
        }
      >
        {(icon) => icon()()}
      </Show>
      <Show when={place().edited}>
        <span class="k-rail-edited">
          <EditedDot />
        </span>
      </Show>
    </button>
  );
}

/** A rail of places. `full`: the side of a full screen, beside a title.
 * `float`: it lies over the screen rather than beside it, and `enter` when
 * it has just come in. `shift`: how far the current place's plate moved from
 * the previous one, in pixels. */
export function PlacesRail(props: {
  places: Places;
  room?: 'column' | 'full';
  focus?: boolean;
  float?: boolean;
  enter?: boolean;
  shift?: number;
}) {
  return (
    <div
      class={`k-rail ${props.room === 'full' ? 'k-rail-full' : ''}`}
      role="tablist"
      data-focus={props.focus ? '' : undefined}
      data-float={props.float ? '' : undefined}
      data-enter={props.enter ? '' : undefined}
    >
      <For each={props.places.places} keyed={(place) => place.name}>
        {(place, i) => (
          <>
            <Show when={place().apart}>
              <span class="k-places-apart" />
            </Show>
            <Place places={props.places} index={i()} class="k-rail-place" shift={props.shift} />
          </>
        )}
      </For>
    </div>
  );
}

/** Places as tabs across the top, with a note at the right: a count, or a
 * control for the place. `float` and `enter` as for the rail. */
export function PlacesTabs(props: {
  places: Places;
  note?: JSX.Element;
  focus?: boolean;
  float?: boolean;
  enter?: boolean;
}) {
  return (
    <div
      class="k-tabs"
      role="tablist"
      data-focus={props.focus ? '' : undefined}
      data-float={props.float ? '' : undefined}
      data-enter={props.enter ? '' : undefined}
    >
      <For each={props.places.places} keyed={(place) => place.name}>
        {(place, i) => (
          <>
            <Show when={place().apart}>
              <span class="k-places-apart" />
            </Show>
            <Place places={props.places} index={i()} class="k-tab" />
          </>
        )}
      </For>
      <span class="k-tabs-note">{props.note}</span>
    </div>
  );
}
