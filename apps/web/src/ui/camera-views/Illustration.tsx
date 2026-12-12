import { createUniqueId, For, Show } from 'solid-js';
import type { PhysicalControls } from 'fujimod';
import { label } from './labels';
import { type Drawing, markup, viewNames } from './library';
import './strokes.css';
import './illustration.css';

/** Use the same span for all elevations placed together, including narrow ends. */
export function CameraIllustration(props: {
  model: string;
  drawing: Drawing;
  span: number;
  highlight: readonly string[];
  controls?: PhysicalControls;
  select?: (id: string) => void;
}) {
  const prefix = createUniqueId();
  const view = () => viewNames[props.drawing.view];
  const names = () =>
    props.highlight.map((id) => label(props.model, id, props.controls)).join(' + ');
  const title = () => view() + (names() ? ', ' + names() : '');
  return (
    <section class="camera-elevation" data-view={props.drawing.view}>
      <div class="elevation-caption">
        <span>{view()}</span>
        <Show when={props.select} fallback={<strong>{names()}</strong>}>
          <label>
            <span>{names() || 'Choose control'}</span>
            <select
              aria-label={view()}
              value={props.highlight[0] ?? ''}
              onChange={(e) => props.select?.(e.currentTarget.value)}
            >
              <option value="">Choose control</option>
              <For each={props.drawing.parts}>
                {(id) => <option value={id}>{label(props.model, id, props.controls)}</option>}
              </For>
            </select>
          </label>
        </Show>
      </div>
      <svg
        role="img"
        aria-label={title()}
        class="camera-drawing"
        viewBox={[
          (props.drawing.width - props.span) / 2,
          -3,
          props.span,
          props.drawing.height + 6,
        ].join(' ')}
        data-interactive={props.select ? '' : undefined}
        onClick={(e) => {
          const id = (e.target as Element).closest('[data-part]')?.getAttribute('data-part');
          if (id) props.select?.(id);
        }}
        innerHTML={markup(props.drawing, props.highlight, prefix)}
      />
    </section>
  );
}
