import { createSignal } from 'solid-js';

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
import { LayerCamera } from './layer-camera';
import { UnifiedEditor } from '../../../features/playback/editor/unified-editor';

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
  if (props.layered) return <LayerCamera />;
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

  const send = (key: CameraKey) => setState(press(state(), key));
  props.connect?.(send);
  return (
    <>
      <Fit>
        <CameraScreen>
          <UnifiedEditor s={state()} set={setState} />
        </CameraScreen>
      </Fit>
      {props.keys !== false && <CameraKeys send={send} keys={PROTOTYPE_KEYS} />}
    </>
  );
}
