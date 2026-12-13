import { createSignal, onSettled, untrack } from 'solid-js';

import {
  CameraKeys,
  PROTOTYPE_KEYS,
  CameraScreen,
  Fit,
  type CameraKey,
} from '../../../design/screen';
import {
  createInitialState,
  press,
  type UnifiedState,
} from '../../../features/playback/editor/model';
import { mountLayers } from './layers';
import css from './layers.css?inline';
import { UnifiedEditor, type EditorLayers } from '../../../features/playback/editor/unified-editor';

/** The unified Custom Settings + Film Simulation Editor, live, with the
 * camera's keys. `connect` receives the app's key input for another page's
 * keys; `film` starts with the Film Simulation tools expanded; `keys: false`
 * leaves the on-screen keys to that page. */
export function CustomSettingsApp(props: {
  layered?: boolean;
  connect?: (send: (key: CameraKey) => void) => void;
  film?: boolean;
  keys?: boolean;
}) {
  const [state, setState] = createSignal<UnifiedState>(
    props.film
      ? createInitialState({
          collapsed: {
            raw: false,
            crop: false,
            recipe: false,
            film: false,
            light: false,
            color: false,
            detail: false,
            effects: false,
          },
          focus: { kind: 'film-curve' },
          scrollTo: 'film',
        })
      : createInitialState(),
  );

  const [layers, setLayers] = createSignal<EditorLayers>();
  let host!: HTMLDivElement;
  let manager: ReturnType<typeof mountLayers> | undefined;
  onSettled(() => {
    if (!props.layered || host.shadowRoot) return;
    const root = host.attachShadow({ mode: 'open' });
    const style = document.createElement('style');
    style.textContent = css;
    root.append(style);
    manager = mountLayers(root, {
      read: () => untrack(state),
      publish: (s, view) => {
        setState(s);
        setLayers(view);
      },
    });
    if (['#layers', '#controls', '#controls-edit', '#edited'].includes(location.hash))
      host.scrollIntoView({ block: 'start' });
  });
  const update = (next: UnifiedState) => {
    if (!manager?.update(state(), next)) setState(next);
  };
  const send = (key: CameraKey) => {
    const s = state();
    if (
      key === 'ok' &&
      s.mode === 'live' &&
      s.focus.kind === 'recipe' &&
      !s.picker &&
      !s.keyboard &&
      !s.qr &&
      !s.ask &&
      manager?.action(s.focus.item)
    )
      return;
    update(press(s, key));
  };
  props.connect?.(send);

  return (
    <>
      <div class={props.layered ? 'layer-workspace' : ''}>
        <div>
          <Fit>
            <CameraScreen>
              <UnifiedEditor
                s={state()}
                set={update}
                layers={state().mode === 'live' ? layers() : undefined}
              />
            </CameraScreen>
          </Fit>
          {props.keys !== false && <CameraKeys send={send} keys={PROTOTYPE_KEYS} />}
        </div>
        {props.layered && (
          <div id="layers" hidden={state().mode !== 'live'} ref={(node) => (host = node)} />
        )}
      </div>
    </>
  );
}
