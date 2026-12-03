/* EDIT: a shot's edit in the custom settings editor. Its column of sections
   runs down the left beside the picture: THIS FRAME (the frame, REVERT TO
   AS SHOT, SAVE AS and how saved JPEGs are written), CROP, CUSTOM
   SETTINGS (C1 to C7, SAVE TO and COPY FROM), the film with its tools in place, and the recipe's settings,
   LIGHT led by EXPOSURE. Every change is kept on the shot as it is made, in
   the version being edited, and can be undone; BACK leaves at any time and
   loses nothing. SAVE AS keeps that version as a new JPEG and stays. The
   camera's own JPEG is never replaced. */
import { Show, createMemo, createSignal } from 'solid-js';

import type { Key } from '../../../design/kit/keys';
import { LegendBar } from '../../../design/kit/pieces';
import { menuScreen } from '../../../design/kit/menu';
import { questionScreen } from '../../../design/kit/question';
import type { Screen, Screens } from '../../../design/kit/screens';
import type { Item, Legend } from '../../../design/kit/terms';
import type { CameraKey } from '../../../design/screen';
import {
  ANGLE_STEP,
  UnifiedEditor,
  type CropControls,
  type CustomControls,
} from '../../../docs/design/custom-settings-editor/unified-editor';
import { CUSTOM_SLOTS } from '../playback/types';
import {
  ASPECTS,
  PICTURE_LEFT,
  cloneFilm,
  createInitialState,
  enterSection,
  isCropItem,
  isCustomSlot,
  isFilmDirty,
  press,
  same,
  type RawItem,
  type SavedRecipe,
  type UnifiedState,
} from './develop/model';
import { fno } from '../playback/sample-card';
import type { Photo } from '../playback/types';
import {
  FULL_CROP,
  PUSH_ZERO,
  asShot,
  isFullFrame,
  moved,
  photoUrl,
  resized,
  sameEdit,
  scaled,
  straightened,
  turned,
  withAspect,
  type Crop,
  type Edit,
} from './edit';
import type { CustomSettings } from './customs';
import type { Library } from './library';
import { GUIDES } from './guides';
import { EditPicture, FILM_CATALOG } from './picture';

/** The crop's preview, fitted beside the column. */
const PREVIEW_SCALE = (720 - PICTURE_LEFT) / 720;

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
  /** The camera's custom settings, for CUSTOM SETTINGS' rows. */
  customs: CustomSettings;
  /** Every frame on the SD card, for COPY FROM FRAME…. */
  frames: () => readonly Photo[];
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
  copied: string | undefined,
): UnifiedState {
  const entry = ui.films.find((f) => f.id === edit.film) ?? ui.films[0];
  return {
    ...ui,
    frame: ui.frame && { ...ui.frame, name, save, copied },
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
    ],
    /* CREATED while the picture is a saved version. */
    created: saved ? ui.crop : 0,
  };
}

/** The shot's edit the editor's state makes. */
function editOf(s: UnifiedState, prev: Edit): Edit {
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
    /* CROP's rows change the crop itself. */
    crop: prev.crop,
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
        /* A shot's look is its own until a custom setting is applied. */
        slot: '',
      }),
      'raw',
    ),
  );
  const [adjusting, setAdjusting] = createSignal(false);
  /** The frame COPY FROM FRAME copied last. */
  const [copied, setCopied] = createSignal<Photo | undefined>();
  /** The pad resizes instead of moving: SIZE, or OK in POSITION. */
  const [resizing, setResizing] = createSignal(false);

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
      copied() ? fno(copied()!) : undefined,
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

  /* ---- CUSTOM SETTINGS: the camera's custom settings and other frames' looks ---- */

  /** A film and recipe on the frame; its EXPOSURE and crop stay. */
  const look = (film: string, filmLook: Edit['look'], recipe: Edit['recipe']) =>
    change({ ...edit(), film, look: filmLook, recipe: { ...recipe } });
  const recipeOf = (r: SavedRecipe): Edit['recipe'] => {
    const { exposure, ...recipe } = r.recipe;
    void exposure;
    return recipe as Edit['recipe'];
  };
  const filmName = (id: string) => FILM_CATALOG.find((f) => f.id === id)?.name ?? id;
  const cancel = { label: 'CANCEL', run: () => {} };

  const custom: CustomControls = {
    get saved() {
      return o.customs.saved();
    },
    apply: (slot) => {
      const r = o.customs.find(slot);
      if (!r) return;
      screens.push(
        questionScreen(screens, {
          title: `APPLY ${slot}?`,
          message: `${r.name}\nTO ${fno(photo)}`,
          answers: [
            {
              label: 'APPLY',
              run: () => {
                look(r.filmId, undefined, recipeOf(r));
                setUi({
                  ...ui(),
                  slot,
                  recipeName: r.name,
                  recipeAuthor: r.author,
                  savedRecipe: { ...r.recipe },
                  savedFilmId: r.filmId,
                });
              },
            },
            cancel,
          ],
          safe: 1,
        }),
      );
    },
    saveTo: () =>
      screens.push(
        menuScreen({
          screens,
          presentation: 'sheet',
          declare: () => ({
            title: 'SAVE TO',
            sections: [
              {
                items: CUSTOM_SLOTS.map((slot): Item => ({
                  term: 'action',
                  id: `save:${slot}`,
                  label: slot,
                  detail: o.customs.find(slot)?.name,
                  follows: 'done',
                  run: () => {
                    screens.pop();
                    const old = o.customs.find(slot);
                    const save = () => {
                      const s = state();
                      o.customs.save({
                        slot,
                        name: s.slot ? s.recipeName : fno(photo),
                        author: s.recipeAuthor,
                        filmId: s.filmId,
                        recipe: { ...s.recipe },
                      });
                      setUi({ ...ui(), slot });
                      screens.notify(`SAVED TO ${slot}`);
                    };
                    screens.push(
                      questionScreen(screens, {
                        title: `SAVE TO ${slot}?`,
                        message: old ? `REPLACES ${old.name}` : fno(photo),
                        answers: [{ label: 'SAVE', destroys: Boolean(old), run: save }, cancel],
                        safe: 1,
                      }),
                    );
                  },
                })),
              },
            ],
          }),
        }),
      ),
    copyFrame: () =>
      screens.push(
        menuScreen({
          screens,
          presentation: 'sheet',
          declare: () => ({
            title: 'COPY FROM FRAME',
            sections: [
              {
                items: o
                  .frames()
                  .filter((p) => p.no !== photo.no)
                  .map((p): Item => ({
                    term: 'action',
                    id: `copy:${p.no}`,
                    label: fno(p),
                    detail: filmName(library.edit(p).film),
                    follows: 'done',
                    run: () => {
                      screens.pop();
                      copyFrom(p);
                    },
                  })),
              },
            ],
          }),
        }),
      ),
    copyLast: () => {
      const p = copied();
      if (p) copyFrom(p);
    },
  };
  const copyFrom = (p: Photo) => {
    const from = library.edit(p);
    look(from.film, from.look, from.recipe);
    setUi({ ...ui(), slot: '' });
    setCopied(p);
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

  /* ---- CROP ---- */

  const setCrop = (crop: Crop) => change({ ...edit(), crop });
  /** The framing guideline over the crop: the editor's, not the shot's. */
  const [guide, setGuide] = createSignal(GUIDES.findIndex((g) => g.id === 'grid9'));
  const aspectIndex = () =>
    Math.max(
      0,
      ASPECTS.findIndex((a) => a.id === edit().crop.aspect),
    );
  const free = () => ASPECTS[aspectIndex()].ratio === null;
  const crop: CropControls = {
    get aspect() {
      return aspectIndex();
    },
    get angle() {
      return edit().crop.angle;
    },
    get cropped() {
      return !isFullFrame(edit().crop);
    },
    setAspect: (i) =>
      setCrop(withAspect(edit().crop, ASPECTS[Math.max(0, Math.min(ASPECTS.length - 1, i))].id)),
    setAngle: (degrees) => setCrop(straightened(edit().crop, degrees)),
    turn: (by) => setCrop(turned(edit().crop, by)),
    mirror: () => setCrop({ ...edit().crop, flip: !edit().crop.flip }),
    edit: (size) => {
      setResizing(size);
      setAdjusting(true);
    },
    reset: () => setCrop(FULL_CROP),
    get guide() {
      return guide();
    },
    setGuide: (i) => setGuide(Math.max(0, Math.min(GUIDES.length - 1, i))),
  };

  /** POSITION and SIZE: the pad moves the crop; the rear dial sizes it, or sets its
   * width when its shape is FREE, and the front dial sets its height, or
   * straightens a fixed shape. OK turns the pad to resizing: ▲▼ the height,
   * ◀▶ the width. BACK is done. */
  const SIZE_STEP = 1.03;
  const adjustKey = (key: Key): boolean => {
    const c = edit().crop;
    const grow = (k: number) => (key === 'up' || key === 'right' || key.endsWith('+') ? k : 1 / k);
    switch (key) {
      case 'up':
      case 'down':
        if (resizing()) setCrop(resized(c, 1, grow(SIZE_STEP)));
        else setCrop(moved(c, 0, key === 'up' ? -0.01 : 0.01));
        return true;
      case 'left':
      case 'right':
        if (resizing()) setCrop(resized(c, grow(SIZE_STEP), 1));
        else setCrop(moved(c, key === 'left' ? -0.01 : 0.01, 0));
        return true;
      case 'rear-':
      case 'rear+':
        setCrop(free() ? resized(c, grow(SIZE_STEP), 1) : scaled(c, grow(SIZE_STEP)));
        return true;
      case 'front-':
      case 'front+':
        setCrop(
          free()
            ? resized(c, 1, grow(SIZE_STEP))
            : straightened(c, c.angle + (key === 'front+' ? ANGLE_STEP : -ANGLE_STEP)),
        );
        return true;
      case 'ok':
        setResizing((r) => !r);
        return true;
      case 'back':
        setAdjusting(false);
        return true;
      default:
        return true;
    }
  };

  const legend = (): Legend => {
    if (!adjusting()) return /* The editor draws its own legend under its focus. */ [];
    if (resizing())
      return [
        { cap: 'up-down', label: 'HEIGHT' },
        { cap: 'left-right', label: 'WIDTH' },
        { cap: 'ok', label: 'MOVE' },
        { cap: 'back', label: 'DONE' },
      ];
    return [
      { cap: 'up-down', label: 'MOVE' },
      { cap: 'rear', label: free() ? 'WIDTH' : 'SIZE' },
      { cap: 'front', label: free() ? 'HEIGHT' : 'ANGLE' },
      { cap: 'ok', label: 'RESIZE' },
      { cap: 'back', label: 'DONE' },
    ];
  };

  const revert = () => change(asShot(photo));

  const focusIs = (item: RawItem) => {
    const f = state().focus;
    return f.kind === 'raw' && f.item === item && !state().picker;
  };
  const cropFocused = () => {
    const f = state().focus;
    return (
      ((f.kind === 'raw' && isCropItem(f.item)) || (f.kind === 'header' && f.section === 'crop')) &&
      !state().picker
    );
  };

  /** CROP's own keys: ◀▶ and the rear dial change the shape, the angle and the guide;
   * OK acts on the rest. */
  const cropKey = (key: Key): boolean => {
    const f = state().focus;
    if (f.kind !== 'raw' || !isCropItem(f.item)) return false;
    const by = key === 'right' || key === 'rear+' ? 1 : key === 'left' || key === 'rear-' ? -1 : 0;
    if (f.item === 'aspect' && by) crop.setAspect(crop.aspect + by);
    else if (f.item === 'angle' && by) crop.setAngle(crop.angle + by * ANGLE_STEP);
    else if (f.item === 'guide' && by) crop.setGuide(crop.guide + by);
    else if (key !== 'ok') return false;
    else if (f.item === 'rotl' || f.item === 'rotr') crop.turn(f.item === 'rotl' ? -1 : 1);
    else if (f.item === 'flip') crop.mirror();
    else if (f.item === 'position' || f.item === 'size') crop.edit(f.item === 'size');
    else if (f.item === 'uncrop') crop.reset();
    else return false;
    return true;
  };

  /** OK on one of CUSTOM SETTINGS' rows. */
  const customKey = (): boolean => {
    const f = state().focus;
    if (f.kind !== 'recipe' || state().picker) return false;
    if (isCustomSlot(f.item)) custom.apply(f.item);
    else if (f.item === 'saveto') custom.saveTo();
    else if (f.item === 'copyframe') custom.copyFrame();
    else if (f.item === 'copylast') custom.copyLast();
    else return false;
    return true;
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
      if (!state().picker && cropKey(key)) return true;
      if (key === 'ok' && customKey()) return true;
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
          crop={crop}
          custom={custom}
          revert={revert}
          over={
            /* While CROP has the focus, the picture beside the column is the
               whole frame with the crop's rectangle. */
            <Show when={cropFocused() && !adjusting()}>
              <div
                class="absolute top-0 overflow-hidden bg-black"
                style={{ left: `${PICTURE_LEFT}px`, right: '0', height: '480px' }}
              >
                <div
                  class="absolute left-0 origin-top-left"
                  style={{
                    width: '720px',
                    height: '480px',
                    top: `${(480 - 480 * PREVIEW_SCALE) / 2}px`,
                    transform: `scale(${PREVIEW_SCALE})`,
                  }}
                >
                  <EditPicture
                    edit={edit()}
                    photo={photoUrl(photo)}
                    adjusting
                    guide={GUIDES[guide()].id}
                    setCrop={setCrop}
                  />
                </div>
              </div>
            </Show>
          }
        />
        <Show when={adjusting()}>
          <div class="absolute inset-0 bg-black">
            <EditPicture
              edit={edit()}
              photo={photoUrl(photo)}
              adjusting
              guide={GUIDES[guide()].id}
              setCrop={setCrop}
            />
            <div class="absolute inset-x-0 bottom-0">
              <LegendBar legend={legend()} send={screens.press} />
            </div>
          </div>
        </Show>
      </div>
    ),
  };
}
