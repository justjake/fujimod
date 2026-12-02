/* EDIT: a shot's edit in the custom settings editor. Its column of sections
   runs down the left beside the picture: THIS FRAME (the frame, REVERT TO
   ORIGINAL, SAVE AS and how saved JPEGs are written), CROP, CUSTOM
   SETTINGS, the film with its tools in place, and the recipe's settings,
   LIGHT led by EXPOSURE. Every change is kept on the shot as it is made, in
   the version being edited, and can be undone; BACK leaves at any time and
   loses nothing. SAVE AS keeps that version as a new JPEG and stays. The
   camera's own JPEG is never replaced. */
import { Show, createMemo, createSignal } from 'solid-js';

import type { Key } from '../../../design/kit/keys';
import { menuScreen } from '../../../design/kit/menu';
import { questionScreen } from '../../../design/kit/question';
import type { Screen, Screens } from '../../../design/kit/screens';
import type { Item, Legend } from '../../../design/kit/terms';
import type { CameraKey } from '../../../design/screen';
import { UnifiedEditor } from '../../../docs/design/custom-settings-editor/unified-editor';
import {
  ASPECTS,
  CROP_OPTION,
  cloneFilm,
  createInitialState,
  enterSection,
  isFilmDirty,
  press,
  same,
  type UnifiedState,
} from './develop/model';
import { fno } from '../playback/sample-card';
import type { Photo } from '../playback/types';
import {
  PUSH_ZERO,
  asShot,
  moved,
  photoUrl,
  sameEdit,
  scaled,
  straightened,
  withAspect,
  type Crop,
  type Edit,
} from './edit';
import type { Library } from './library';
import { EditPicture, FILM_CATALOG } from './picture';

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

export interface EditorOptions {
  screens: Screens;
  photo: Photo;
  library: Library;
  /** The other frames of the shot's group, for COPY EDIT TO GROUP. */
  group?: readonly Photo[];
}

/** The editor's state with the shot's edit in it. `save` names the save row;
 * `saved` is whether the picture is a saved version. */
function withEdit(
  ui: UnifiedState,
  edit: Edit,
  saved: boolean,
  name: string,
  save: string,
): UnifiedState {
  const entry = ui.films.find((f) => f.id === edit.film) ?? ui.films[0];
  return {
    ...ui,
    frame: ui.frame && { ...ui.frame, name, save },
    filmId: entry.id,
    film: cloneFilm(edit.look ?? entry.film),
    /* LIGHT's EXPOSURE is the shot's push/pull processing, changed from
       none. */
    recipe: { ...edit.recipe, exposure: edit.push },
    savedRecipe: { ...ui.savedRecipe, exposure: PUSH_ZERO },
    raw: [
      edit.push,
      edit.output.space,
      edit.output.type,
      edit.output.size,
      edit.output.quality,
      edit.output.lmo,
      Math.max(
        0,
        ASPECTS.findIndex((a) => a.id === edit.crop.aspect),
      ),
    ],
    /* CREATED while the picture is a saved version. */
    created: saved ? ui.crop : 0,
  };
}

/** The shot's edit the editor's state makes. */
function editOf(s: UnifiedState, prev: Edit): Edit {
  const aspect = ASPECTS[s.raw[CROP_OPTION] ?? 0].id;
  const known = FILM_CATALOG.some((f) => f.id === s.filmId);
  const { exposure, ...recipe } = s.recipe;
  return {
    film: s.filmId,
    /* A film of the SD card's own, or one its tools changed, travels with
       the edit. */
    look: !known || isFilmDirty(s) ? cloneFilm(s.film) : undefined,
    recipe: recipe as Edit['recipe'],
    push: exposure ?? prev.push,
    output: {
      type: s.raw[2],
      size: s.raw[3],
      quality: s.raw[4],
      space: s.raw[1],
      lmo: s.raw[5],
    },
    crop: aspect === prev.crop.aspect ? prev.crop : withAspect(prev.crop, aspect),
  };
}

export function editorScreen(o: EditorOptions): Screen {
  const { screens, photo, library } = o;
  const [ui, setUi] = createSignal<UnifiedState>(
    enterSection(
      createInitialState({
        mode: 'raw',
        frame: {
          name: fno(photo),
          info: `${photo.f} · ${photo.ss} · ${photo.iso}`,
          photo: photoUrl(photo),
        },
        scrollTo: 'raw',
      }),
      'raw',
    ),
  );
  const [adjusting, setAdjusting] = createSignal(false);

  const edit = () => library.edit(photo);
  const change = (next: Edit) => library.change(photo, next);

  /** The version the picture is: the unsaved one, the saved one the edit
   * matches, or AS SHOT. */
  const stateName = () => {
    const versions = library.versions(photo);
    const unsaved = versions.find((v) => v.kind === 'unsaved');
    if (unsaved) return `V${unsaved.number}`;
    const saved = versions.filter((v) => v.kind === 'saved');
    return saved.length ? `V${saved[saved.length - 1].number}` : 'AS SHOT';
  };

  /* The save row names the version: SAVE AS V2 while V2 is being edited,
     SAVED AS V2 once it is kept; the next change starts V3. */
  const saveName = () => {
    const name = stateName();
    if (library.unsaved(photo)) return `SAVE AS ${name}`;
    return name === 'AS SHOT' ? 'SAVE AS V1' : `SAVED AS ${name}`;
  };

  const state = createMemo(() =>
    withEdit(
      ui(),
      edit(),
      !library.unsaved(photo) && stateName() !== 'AS SHOT',
      `${fno(photo)} · ${stateName()}`,
      saveName(),
    ),
  );

  const set = (next: UnifiedState) => {
    const before = state();
    setUi(next);
    const prev = edit();
    const made = editOf(next, prev);
    if (!sameEdit(made, prev)) change(made);
    /* CREATE JPEG keeps the unsaved version. */
    if (next.created === next.crop && before.created !== before.crop) {
      const number = library.save(photo);
      if (number !== null) screens.notify(`SAVED AS ${fno(photo)} · V${number}`);
    }
  };

  /* ---- the frame's row: the edit's actions ---- */

  const copyToGroup = () => {
    const others = (o.group ?? []).filter((p) => p.no !== photo.no && !p.erased);
    const look = edit();
    const apply = (frames: readonly Photo[]) => {
      for (const frame of frames)
        library.change(frame, {
          ...library.edit(frame),
          film: look.film,
          look: look.look,
          recipe: look.recipe,
          push: look.push,
          crop: look.crop,
        });
      screens.notify(`EDIT COPIED TO ${frames.length} FRAMES`);
    };
    const edited = others.filter((p) => library.unsaved(p));
    if (!edited.length) {
      apply(others);
      return;
    }
    const fresh = others.filter((p) => !library.unsaved(p));
    screens.push(
      questionScreen(screens, {
        title: 'COPY EDIT TO GROUP',
        message: `${edited.length} OF ${others.length} FRAMES\nHAVE UNSAVED EDITS`,
        answers: [
          { label: 'SKIP EDITED FRAMES', run: () => apply(fresh) },
          { label: 'APPLY TO ALL', destroys: true, run: () => apply(others) },
        ],
        safe: 0,
      }),
    );
  };

  const actions = (): Screen =>
    menuScreen({
      screens,
      presentation: 'sheet',
      declare: () => {
        const saved = library.versions(photo).filter((v) => v.kind === 'saved');
        const items: Item[] = [
          {
            term: 'action',
            id: 'undo',
            label: 'UNDO',
            follows: 'done',
            disabled: !library.canUndo(photo),
            run: () => library.undo(photo),
          },
          {
            term: 'action',
            id: 'redo',
            label: 'REDO',
            follows: 'done',
            disabled: !library.canRedo(photo),
            run: () => library.redo(photo),
          },
          {
            term: 'action',
            id: 'as-shot',
            label: 'BACK TO AS SHOT',
            follows: 'done',
            disabled: sameEdit(edit(), asShot(photo)),
            run: () => {
              change(asShot(photo));
              screens.pop();
            },
          },
          {
            term: 'action',
            id: 'copy',
            label: 'COPY EDIT TO GROUP',
            detail: o.group?.length ? `${o.group.length - 1} FRAMES` : undefined,
            follows: 'done',
            disabled: !o.group || o.group.length < 2,
            run: () => {
              screens.pop();
              copyToGroup();
            },
          },
        ];
        const from: Item[] = saved.map((v) => ({
          term: 'action' as const,
          id: `from:${v.number}`,
          label: `EDIT FROM V${v.number}`,
          follows: 'done' as const,
          disabled: sameEdit(v.edit, edit()),
          run: () => {
            change(v.edit);
            screens.pop();
          },
        }));
        return {
          title: `${fno(photo)} · ${stateName()}`,
          sections: [{ items }, ...(from.length ? [{ title: 'VERSIONS', items: from }] : [])],
        };
      },
    });

  /* ---- ADJUST CROP: the frame over the whole picture ---- */

  const setCrop = (crop: Crop) => change({ ...edit(), crop });
  const adjustKey = (key: Key): boolean => {
    const crop = edit().crop;
    switch (key) {
      case 'up':
      case 'down':
      case 'left':
      case 'right': {
        const step = 0.01;
        const dx = key === 'left' ? -step : key === 'right' ? step : 0;
        const dy = key === 'up' ? -step : key === 'down' ? step : 0;
        setCrop(moved(crop, dx, dy));
        return true;
      }
      case 'rear-':
      case 'rear+':
        setCrop(scaled(crop, key === 'rear+' ? 1.03 : 1 / 1.03));
        return true;
      case 'front-':
      case 'front+':
        setCrop(straightened(crop, crop.angle + (key === 'front+' ? 0.5 : -0.5)));
        return true;
      case 'q':
        setCrop({ ...crop, turns: ((crop.turns + 1) % 4) as Crop['turns'] });
        return true;
      case 'fn':
        setCrop({ ...crop, flip: !crop.flip });
        return true;
      case 'ok':
      case 'back':
        setAdjusting(false);
        return true;
      default:
        return true;
    }
  };

  const legend = (): Legend =>
    adjusting()
      ? [
          { cap: 'up-down', label: 'MOVE' },
          { cap: 'rear', label: 'SIZE' },
          { cap: 'front', label: 'STRAIGHTEN' },
          { cap: 'q', label: 'ROTATE' },
          { cap: 'fn', label: 'FLIP' },
          { cap: 'ok', label: 'DONE' },
        ]
      : /* The editor draws its own legend under its focus. */
        [];

  const revert = () => change(asShot(photo));

  const focusIs = (item: 'strip' | 'crop' | 'reflect') => {
    const f = state().focus;
    return f.kind === 'raw' && f.item === item && !state().picker;
  };

  return {
    presentation: 'page',
    legend,
    key: (key) => {
      if (adjusting()) return adjustKey(key);
      if (key === 'play') {
        screens.pop();
        return true;
      }
      if (key === 'ok' && focusIs('strip')) {
        screens.push(actions());
        return true;
      }
      if (key === 'ok' && focusIs('crop')) {
        setAdjusting(true);
        return true;
      }
      if (key === 'ok' && focusIs('reflect')) {
        revert();
        return true;
      }
      const camera = EDITOR_KEYS[key];
      if (!camera) return false;
      const before = state();
      const after = press(before, camera);
      /* BACK with nothing left to step back from leaves the editor. */
      if (key === 'back' && same(before, after)) return false;
      set(after);
      return true;
    },
    view: () => (
      <div class="absolute inset-0" data-testid="editor">
        <UnifiedEditor
          s={state()}
          set={set}
          leave={screens.pop}
          openFrame={() => screens.push(actions())}
          adjustCrop={() => setAdjusting(true)}
          revert={revert}
        />
        <Show when={adjusting()}>
          <div class="absolute inset-0 bg-black">
            <EditPicture edit={edit()} photo={photoUrl(photo)} adjusting setCrop={setCrop} />
          </div>
        </Show>
      </div>
    ),
  };
}
