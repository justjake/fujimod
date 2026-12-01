/* The custom settings editor as a page of the stack, opened by RAW
   CONVERSION on a frame. */
import { createSignal } from 'solid-js';

import type { Key } from '../../design/kit/keys';
import type { Screen, Screens } from '../../design/kit/screens';
import type { CameraKey } from '../../design/screen';
import {
  createInitialState,
  enterSection,
  press,
  same,
  type UnifiedState,
} from '../../docs/design/custom-settings-editor/model';
import { UnifiedEditor } from '../../docs/design/custom-settings-editor/unified-editor';
import type { Photo } from './playback/types';

const EDITOR_KEYS: Partial<Record<Key, CameraKey>> = {
  up: 'up',
  down: 'down',
  left: 'left',
  right: 'right',
  ok: 'ok',
  back: 'back',
  'rear-': 'dial-',
  'rear+': 'dial+',
  q: 'q',
  fn: 'fn',
};

export function editorScreen(o: { screens: Screens; photo: Photo }): Screen {
  const p = o.photo;
  const [state, setState] = createSignal<UnifiedState>(
    enterSection(
      createInitialState({
        mode: 'raw',
        frame: {
          name: `DSCF${String(p.no).padStart(4, '0')}.RAF`,
          info: `${p.f} · ${p.ss} · ${p.iso}`,
          photo: `/features/playback/img/${p.img}.webp`,
        },
        scrollTo: 'raw',
      }),
      'raw',
    ),
  );
  return {
    presentation: 'page',
    /* The editor draws its own legend under its focus. */
    legend: () => [],
    key: (key) => {
      /* PLAY leaves the editor for playback. */
      if (key === 'play') {
        o.screens.pop();
        return true;
      }
      const camera = EDITOR_KEYS[key];
      if (!camera) return false;
      const before = state();
      const after = press(before, camera);
      /* BACK with nothing left to step back from leaves the editor. */
      if (key === 'back' && same(before, after)) return false;
      setState(after);
      return true;
    },
    view: () => <UnifiedEditor s={state()} set={setState} leave={o.screens.pop} />,
  };
}
