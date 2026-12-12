import { bodyId } from './specs';
import { createMemo, For } from 'solid-js';
import type { PhysicalControls } from 'fujimod';
import { chordViews, drawings, models } from './library';
import { CameraIllustration } from './Illustration';

/** Use the same physical control document as the adjacent key labels. */
export default function CameraBootChord(props: { controls: PhysicalControls }) {
  const model = () => models.find((name) => bodyId(name) === props.controls.body_id) ?? '';
  const views = createMemo(() => drawings(model()));
  const chord = createMemo(() => chordViews(views(), props.controls.boot?.sd?.hold ?? []));
  return (
    <div class="camera-chord">
      <For each={chord()}>
        {({ drawing, ids }) => (
          <CameraIllustration
            model={model()}
            drawing={drawing}
            span={views()[0].width + 12}
            highlight={ids}
            controls={props.controls}
          />
        )}
      </For>
    </div>
  );
}
