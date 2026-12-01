/* Places: a mode's destinations. In a narrow column they are a rail of icons
   at the column's edge, the current one on the focus plate; the column's
   title names it. A tap goes there. */
import { For, Show } from 'solid-js';

import { EditedDot } from './pieces';
import type { Places } from './terms';

export function PlacesRail(props: { places: Places }) {
  return (
    <div class="k-rail" role="tablist">
      <For each={props.places.places}>
        {(place, i) => (
          <button
            type="button"
            role="tab"
            class="k-rail-place"
            aria-label={place.name}
            aria-selected={i() === props.places.index ? 'true' : 'false'}
            data-on={i() === props.places.index ? '' : undefined}
            onClick={() => props.places.set(i())}
          >
            <Show when={place.icon} fallback={<span class="k-rail-word">{place.name}</span>}>
              {(icon) => icon()()}
            </Show>
            <Show when={place.edited}>
              <span class="k-rail-edited">
                <EditedDot />
              </span>
            </Show>
          </button>
        )}
      </For>
    </div>
  );
}
