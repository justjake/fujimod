import { bodyId } from './specs';
import { createMemo, createSignal, For, Show, onSettled } from 'solid-js';
import type { PhysicalControls } from 'fujimod';
import { CameraIllustration } from './Illustration';
import { chordViews, drawings, type Drawing } from './library';
import './explorer.css';

const catalogs = import.meta.glob<PhysicalControls>(
  '../../../../../catalog/bodies/*/controls.json',
  { import: 'default' },
);
export function loadControls(model: string) {
  const get = catalogs['../../../../../catalog/bodies/' + bodyId(model) + '/controls.json'];
  return get ? get() : Promise.resolve(undefined);
}
const isEnd = (d: Drawing) => d.view === 'left' || d.view === 'right' || d.view === 'chamber';
type Mode = 'boot' | 'explore' | 'ports';
export function Explorer(props: { model: string; initialPart?: string }) {
  const { model } = props;
  const [controls, setControls] = createSignal<PhysicalControls>();
  const initialMode = props.initialPart
    ? drawings(model).some((d) => isEnd(d) && d.parts.includes(props.initialPart!))
      ? 'ports'
      : 'explore'
    : 'boot';
  const [mode, setMode] = createSignal<Mode>(initialMode);
  const [part, setPart] = createSignal(props.initialPart ?? '');
  const views = createMemo(() => drawings(model));
  const boot = createMemo(() => chordViews(views(), controls()?.boot?.sd?.hold ?? []));
  const ports = createMemo(() =>
    views()
      .filter(isEnd)
      .sort((a, b) => Number(b.parts.includes('hdmi')) - Number(a.parts.includes('hdmi'))),
  );
  const active = (): Mode => (mode() === 'boot' && !boot().length ? 'explore' : mode());
  const sections = createMemo(() => {
    if (active() === 'boot') return boot();
    return (active() === 'ports' ? ports() : views().filter((d) => !isEnd(d))).map((drawing) => ({
      drawing,
      ids: [] as string[],
    }));
  });
  function highlights(drawing: Drawing, ids: string[]) {
    if (active() === 'boot') return ids;
    return drawing.parts.includes(part()) ? [part()] : [];
  }
  function switchTo(next: Mode) {
    setMode(next);
    setPart(next === 'ports' && ports().some((d) => d.parts.includes('hdmi')) ? 'hdmi' : '');
  }
  onSettled(() => {
    let disposed = false;
    loadControls(model)
      .then((doc) => {
        if (!disposed) setControls(doc);
      })
      .catch(() => {
        if (!disposed) setControls(undefined);
      });
    return () => {
      disposed = true;
    };
  });
  return (
    <div class="camera-explorer">
      <div class="camera-toolbar">
        <nav aria-label="Camera views">
          <Show when={boot().length > 0}>
            <button
              type="button"
              aria-pressed={active() === 'boot' ? 'true' : 'false'}
              onClick={() => switchTo('boot')}
            >
              SD card boot
            </button>
          </Show>
          <button
            type="button"
            aria-pressed={active() === 'explore' ? 'true' : 'false'}
            onClick={() => switchTo('explore')}
          >
            Explore
          </button>
          <button
            type="button"
            aria-pressed={active() === 'ports' ? 'true' : 'false'}
            onClick={() => switchTo('ports')}
          >
            Ports
          </button>
        </nav>
      </div>
      <div class="camera-views">
        <For each={sections()}>
          {(entry) => (
            <CameraIllustration
              model={model}
              drawing={entry.drawing}
              span={Math.max(...views().map((v) => v.width)) + 12}
              controls={controls()}
              highlight={highlights(entry.drawing, entry.ids)}
              select={active() === 'boot' ? undefined : setPart}
            />
          )}
        </For>
      </div>
    </div>
  );
}
