/* EDIT: a shot's edit, drawn with the kit. The picture fills the screen; a
   column at the right holds the section in use, and the rail beside it the
   sections. Every change is kept as it is made and can be undone; BACK
   leaves at any time and loses nothing. SAVE keeps the unsaved version as a
   new JPEG and stays. The camera's own JPEG is never replaced. */
import { Show, createSignal } from 'solid-js';

import { Artwork, filmArtwork, stockArtwork } from '../../../design/artwork';
import type { Key } from '../../../design/kit/keys';
import { menuScreen } from '../../../design/kit/menu';
import { EditedDot } from '../../../design/kit/pieces';
import { PlacesRail } from '../../../design/kit/places';
import { questionScreen } from '../../../design/kit/question';
import type { Screen, Screens } from '../../../design/kit/screens';
import type { Item, Legend, Menu, Section, Setting } from '../../../design/kit/terms';
import {
  RECIPE_SETTINGS,
  fmtStep,
  type RecipeSetting,
  type SettingGroupId,
} from '../../../docs/design/custom-settings-editor/model';
import { fno } from '../playback/sample-card';
import type { Photo } from '../playback/types';
import {
  ASPECTS,
  FULL_CROP,
  OUTPUT_CHOICES,
  PUSH_STEPS,
  PUSH_ZERO,
  asShot,
  isFullFrame,
  moved,
  sameEdit,
  scaled,
  straightened,
  withAspect,
  type Crop,
  type Edit,
  type Output,
} from './edit';
import { RailIcon, RowIconView, type SectionIconId } from './icons';
import { SLOT_NAMES, type Library } from './library';
import { FILM_TOOLS, filmToolScreen, toolEdited } from './film-tools';
import { EditPicture, FILM_CATALOG, filmOf } from './picture';

type SectionId = 'film' | 'light' | 'color' | 'detail' | 'effects' | 'crop' | 'output';

const SECTIONS: { id: SectionId; name: string; icon: SectionIconId }[] = [
  { id: 'film', name: 'FILM', icon: 'film' },
  { id: 'light', name: 'LIGHT', icon: 'light' },
  { id: 'color', name: 'COLOR', icon: 'color' },
  { id: 'detail', name: 'DETAIL', icon: 'detail' },
  { id: 'effects', name: 'EFFECTS', icon: 'effects' },
  { id: 'crop', name: 'CROP', icon: 'crop' },
  { id: 'output', name: 'OUTPUT', icon: 'output' },
];

const STRAIGHTEN = Array.from({ length: 91 }, (_, i) => i - 45);
const SHIFT = Array.from({ length: 19 }, (_, i) => i - 9);

/** The picture of a shot. */
export const photoUrl = (photo: Photo) => `/features/playback/img/${photo.img}.webp`;

export interface EditorOptions {
  screens: Screens;
  photo: Photo;
  library: Library;
  /** The other frames of the shot's group, for COPY EDIT TO GROUP. */
  group?: readonly Photo[];
}

export function editorScreen(o: EditorOptions): Screen {
  const { screens, photo, library } = o;
  const [section, setSection] = createSignal<SectionId>('film');
  /** A panel of choices previews the choice under its cursor. */
  const [preview, setPreview] = createSignal<Edit | null>(null);
  const [adjusting, setAdjusting] = createSignal(false);
  const [comparing, setComparing] = createSignal(false);
  const [fullView, setFullView] = createSignal(false);
  const [focusedName, setFocusedName] = createSignal<string | null>(null);

  const edit = () => library.edit(photo);
  const shown = () => preview() ?? edit();
  const baseline = () => library.baseline(photo);
  const change = (next: Edit) => library.change(photo, next);
  const recipeOf = (e: Edit) => e.recipe;

  /* ---- what each section declares ---- */

  const icon = (setting: RecipeSetting) => () => (
    <RowIconView icon={setting.icon} color="currentColor" />
  );
  const recipeItem = (setting: RecipeSetting): Setting => {
    const e = edit();
    const index = e.recipe[setting.id] ?? 0;
    const edited = index !== (baseline().recipe[setting.id] ?? 0);
    const set = (next: number | boolean | string) =>
      change({ ...edit(), recipe: { ...edit().recipe, [setting.id]: next as number } });
    const previewAt = (i: number | null) =>
      setPreview(i === null ? null : { ...edit(), recipe: { ...edit().recipe, [setting.id]: i } });
    if (setting.kind === 'slider')
      return {
        term: 'setting',
        id: setting.id,
        label: setting.name,
        icon: icon(setting),
        value: {
          kind: 'steps',
          steps: setting.steps.map(fmtStep),
          index,
          zero: Math.max(0, setting.steps.indexOf(0)),
        },
        edited,
        set,
        preview: previewAt,
      };
    return {
      term: 'setting',
      id: setting.id,
      label: setting.name,
      icon: icon(setting),
      value: {
        kind: 'choices',
        choices: setting.choices.map((c) => ({
          name: c.name,
          art:
            c.icon === undefined
              ? undefined
              : () => <Artwork src={stockArtwork(c.icon!)} color="currentColor" />,
        })),
        index,
      },
      edited,
      set,
      preview: previewAt,
    };
  };
  const group = (id: SettingGroupId): Item[] =>
    RECIPE_SETTINGS.filter((s) => s.group === id).map(recipeItem);

  const shiftItem = (key: 'shiftR' | 'shiftB', label: string): Setting => ({
    term: 'setting',
    id: key,
    label,
    value: {
      kind: 'steps',
      steps: SHIFT.map(fmtStep),
      index: recipeOf(edit())[key] + 9,
      zero: 9,
    },
    edited: recipeOf(edit())[key] !== baseline().recipe[key],
    set: (i) => change({ ...edit(), recipe: { ...edit().recipe, [key]: (i as number) - 9 } }),
  });

  const filmItem = (): Setting => {
    const index = Math.max(
      0,
      FILM_CATALOG.findIndex((f) => f.id === edit().film),
    );
    return {
      term: 'setting',
      id: 'film',
      label: 'FILM SIMULATION',
      icon: () => <RowIconView icon={{ stock: 0x5f3 }} color="currentColor" />,
      value: {
        kind: 'choices',
        choices: FILM_CATALOG.map((f) => ({
          name: f.name,
          art: () => (
            <Artwork
              src={f.stockIcon === undefined ? filmArtwork(f.icon) : stockArtwork(f.stockIcon)}
              color="currentColor"
            />
          ),
        })),
        index,
      },
      edited: edit().film !== baseline().film,
      /* Another simulation starts from its own film. */
      set: (i) => change({ ...edit(), film: FILM_CATALOG[i as number].id, look: undefined }),
      preview: (i) =>
        setPreview(i === null ? null : { ...edit(), film: FILM_CATALOG[i].id, look: undefined }),
    };
  };

  const film = () => edit().look ?? filmOf(edit().film);
  const filmTools = (): Item[] => [
    ...FILM_TOOLS.map((tool) => ({
      term: 'action' as const,
      id: `tool:${tool.id}`,
      label: tool.name,
      detail: toolEdited(tool.id, film(), filmOf(edit().film)) ? 'EDITED' : undefined,
      follows: 'opens' as const,
      run: () =>
        screens.push(
          filmToolScreen(tool.id, {
            screens,
            film,
            stock: () => filmOf(edit().film),
            set: (look) => change({ ...edit(), look }),
            shot: () => ({ photo: photoUrl(photo), zoom: 1, x: 0.5, y: 0.5 }),
          }),
        ),
    })),
    {
      term: 'action',
      id: 'reset-film',
      label: 'RESET FILM',
      follows: 'done',
      disabled: edit().look === undefined,
      run: () => change({ ...edit(), look: undefined }),
    },
  ];

  const setCrop = (crop: Crop) => change({ ...edit(), crop });
  const cropItems = (): Item[] => {
    const crop = edit().crop;
    return [
      {
        term: 'setting',
        id: 'aspect',
        label: 'ASPECT RATIO',
        value: {
          kind: 'choices',
          choices: ASPECTS.map((a) => ({ name: a.name })),
          index: ASPECTS.findIndex((a) => a.id === crop.aspect),
        },
        edited: crop.aspect !== baseline().crop.aspect,
        set: (i) => setCrop(withAspect(crop, ASPECTS[i as number].id)),
      },
      {
        term: 'setting',
        id: 'straighten',
        label: 'STRAIGHTEN',
        value: { kind: 'steps', steps: STRAIGHTEN.map(fmtStep), index: crop.angle + 45, zero: 45 },
        edited: crop.angle !== baseline().crop.angle,
        set: (i) => setCrop(straightened(crop, (i as number) - 45)),
      },
      {
        term: 'action',
        id: 'adjust',
        label: 'ADJUST ON PICTURE',
        follows: 'opens',
        run: () => setAdjusting(true),
      },
      {
        term: 'action',
        id: 'rotate',
        label: 'ROTATE 90°',
        follows: 'done',
        run: () => setCrop({ ...crop, turns: ((crop.turns + 1) % 4) as Crop['turns'] }),
      },
      {
        term: 'setting',
        id: 'flip',
        label: 'FLIP',
        value: { kind: 'on-off', on: crop.flip },
        edited: crop.flip !== baseline().crop.flip,
        set: (on) => setCrop({ ...crop, flip: on as boolean }),
      },
      {
        term: 'action',
        id: 'reset-crop',
        label: 'RESET CROP',
        follows: 'done',
        disabled: isFullFrame(crop),
        run: () => setCrop(FULL_CROP),
      },
    ];
  };

  const outputItems = (): Item[] =>
    (Object.keys(OUTPUT_CHOICES) as (keyof Output)[]).map((key) => ({
      term: 'setting',
      id: `output:${key}`,
      label: OUTPUT_CHOICES[key].label,
      value: {
        kind: 'choices',
        choices: OUTPUT_CHOICES[key].names.map((name) => ({ name })),
        index: edit().output[key],
      },
      set: (i) => change({ ...edit(), output: { ...edit().output, [key]: i as number } }),
    }));

  const pushItem = (): Setting => ({
    term: 'setting',
    id: 'push',
    label: 'PUSH/PULL',
    value: { kind: 'steps', steps: PUSH_STEPS, index: edit().push, zero: PUSH_ZERO },
    edited: edit().push !== baseline().push,
    set: (i) => change({ ...edit(), push: i as number }),
  });

  const declare = (id: SectionId): Menu => {
    const sections: Section[] = (() => {
      switch (id) {
        case 'film':
          return [{ items: [filmItem()] }, { title: 'ADJUST FILM', items: filmTools() }];
        case 'light':
          return [{ items: [...group('light'), pushItem()] }];
        case 'color':
          return [
            { items: group('color') },
            { title: 'WB SHIFT', items: [shiftItem('shiftR', 'R'), shiftItem('shiftB', 'B')] },
          ];
        case 'detail':
          return [{ items: group('detail') }];
        case 'effects':
          return [{ items: group('effects') }];
        case 'crop':
          return [{ items: cropItems() }];
        case 'output':
          return [{ items: outputItems() }];
      }
    })();
    return { title: SECTIONS.find((s) => s.id === id)!.name, sections };
  };

  /* Each section keeps its own focus while the editor is open. */
  const sectionScreens = new Map<SectionId, Screen>();
  const sectionScreen = (id: SectionId) => {
    let screen = sectionScreens.get(id);
    if (!screen) {
      screen = menuScreen({
        screens,
        declare: () => declare(id),
        room: 'column',
        legend: () => [{ cap: 'q', label: 'EDIT' }],
        focused: (item) =>
          setFocusedName(item?.term === 'setting' && item.icon ? item.label : null),
      });
      sectionScreens.set(id, screen);
    }
    return screen;
  };

  /* ---- Q: the edit's actions ---- */

  const versionName = () => {
    const unsaved = library.versions(photo).find((v) => v.kind === 'unsaved');
    return unsaved ? `V${unsaved.number}` : null;
  };
  /** The version the picture is: the unsaved one, the saved one the edit
   * matches, or AS SHOT. */
  const stateName = () => {
    const unsaved = versionName();
    if (unsaved) return unsaved;
    const saved = library.versions(photo).filter((v) => v.kind === 'saved');
    return saved.length ? `V${saved[saved.length - 1].number}` : 'AS SHOT';
  };
  const save = () => {
    const number = library.save(photo);
    if (number !== null) screens.notify(`SAVED AS ${fno(photo)} · V${number}`);
  };
  const slotList = (verb: 'load' | 'save'): Screen =>
    menuScreen({
      screens,
      presentation: 'sheet',
      counter: true,
      declare: () => ({
        title: verb === 'load' ? 'LOAD CUSTOM SETTING' : 'SAVE TO CUSTOM SETTING',
        sections: [
          {
            items: SLOT_NAMES.map((name) => {
              const slot = library.slots()[name];
              return {
                term: 'action' as const,
                id: name,
                label: name,
                detail: slot?.name ?? 'EMPTY',
                follows: 'done' as const,
                disabled: verb === 'load' && !slot,
                run: () => {
                  if (verb === 'load' && slot) {
                    change({ ...edit(), film: slot.film, recipe: slot.recipe });
                    /* The slot list and the actions close. */
                    screens.pop();
                    screens.pop();
                    screens.notify(`${name} ${slot.name} LOADED`);
                    return;
                  }
                  const write = () => {
                    library.setSlot(name, {
                      name: `${fno(photo)}`,
                      film: edit().film,
                      recipe: edit().recipe,
                    });
                    screens.notify(`${name} SET TO ${fno(photo)}`);
                  };
                  if (!slot) {
                    write();
                    screens.pop();
                    return;
                  }
                  screens.push(
                    questionScreen(screens, {
                      title: 'SAVE CUSTOM SETTINGS',
                      message: `${name} holds "${slot.name}".\nReplace it?`,
                      answers: [
                        { label: 'CANCEL', run: () => {} },
                        {
                          label: 'REPLACE',
                          destroys: true,
                          run: () => {
                            write();
                            screens.pop();
                          },
                        },
                      ],
                      safe: 0,
                    }),
                  );
                },
              };
            }),
          },
        ],
      }),
    });

  const copyToGroup = () => {
    const others = (o.group ?? []).filter((p) => p.no !== photo.no && !p.erased);
    const look = edit();
    const apply = (frames: readonly Photo[]) => {
      for (const frame of frames)
        library.change(frame, {
          ...library.edit(frame),
          film: look.film,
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
            id: 'save',
            label: 'SAVE JPEG',
            detail: versionName() ?? stateName(),
            follows: 'done',
            disabled: !library.unsaved(photo),
            run: () => {
              save();
              screens.pop();
            },
          },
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
            id: 'compare',
            label: 'COMPARE WITH AS SHOT',
            follows: 'done',
            run: () => {
              setComparing(true);
              screens.pop();
            },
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
        ];
        const looks: Item[] = [
          {
            term: 'action',
            id: 'load',
            label: 'LOAD CUSTOM SETTING',
            follows: 'opens',
            run: () => screens.push(slotList('load')),
          },
          {
            term: 'action',
            id: 'store',
            label: 'SAVE TO CUSTOM SETTING',
            follows: 'opens',
            run: () => screens.push(slotList('save')),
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
          title: 'THIS EDIT',
          sections: [
            { items },
            { title: 'LOOK', items: looks },
            ...(from.length ? [{ title: 'VERSIONS', items: from }] : []),
          ],
        };
      },
    });

  /* ---- keys ---- */

  const sectionIndex = () => SECTIONS.findIndex((s) => s.id === section());
  const goSection = (index: number) => {
    const next = SECTIONS[Math.max(0, Math.min(SECTIONS.length - 1, index))];
    setSection(next.id);
    setFocusedName(null);
  };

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
      case 'ok':
      case 'back':
        setAdjusting(false);
        return true;
      default:
        return true;
    }
  };

  const legend = (): Legend => {
    if (adjusting())
      return [
        { cap: 'up-down', label: 'MOVE' },
        { cap: 'rear', label: 'SIZE' },
        { cap: 'front', label: 'STRAIGHTEN' },
        { cap: 'ok', label: 'DONE' },
      ];
    return sectionScreen(section()).legend();
  };

  const self: Screen = {
    presentation: 'page',
    legend,
    key: (key) => {
      if (adjusting()) return adjustKey(key);
      if (comparing() && (key === 'afl' || key === 'back')) {
        setComparing(false);
        return true;
      }
      switch (key) {
        case 'play':
          screens.pop();
          return true;
        case 'back':
          if (fullView()) {
            setFullView(false);
            return true;
          }
          return false;
        case 'front-':
        case 'front+':
          goSection(sectionIndex() + (key === 'front+' ? 1 : -1));
          return true;
        case 'rear-push':
          setFullView((v) => !v);
          return true;
        case 'afl':
          setComparing(true);
          return true;
        case 'q':
          screens.push(actions());
          return true;
        case 'fn':
          library.undo(photo);
          return true;
        case 'rear-':
        case 'rear+':
          return sectionScreen(section()).key(key === 'rear+' ? 'right' : 'left');
        default:
          if (fullView()) return false;
          return sectionScreen(section()).key(key);
      }
    },
    view: () => (
      <div class="absolute inset-0" data-testid="editor">
        <EditPicture
          edit={shown()}
          photo={photoUrl(photo)}
          adjusting={adjusting()}
          compare={comparing() ? asShot(photo) : undefined}
          setCrop={setCrop}
        />
        <Show when={!adjusting()}>
          <div class="edit-over k-over">
            <span class="edit-over-line">
              {fno(photo)}
              <span>· {stateName()}</span>
              <Show when={versionName()}>
                <EditedDot />
              </Show>
            </span>
            <Show when={comparing()}>
              <span class="edit-over-name">AS SHOT | EDIT</span>
            </Show>
            <Show when={!comparing() && !fullView() && focusedName()}>
              {(name) => <span class="edit-over-name">{name()}</span>}
            </Show>
          </div>
        </Show>
        <Show when={!adjusting() && !fullView()}>
          <div class="k-column">
            {(() => {
              const id = section();
              return sectionScreen(id).view();
            })()}
            <PlacesRail
              places={{
                places: SECTIONS.map((s) => ({
                  name: s.name,
                  icon: () => <RailIcon id={s.icon} color="currentColor" size={26} />,
                })),
                index: sectionIndex(),
                set: goSection,
              }}
            />
          </div>
        </Show>
      </div>
    ),
  };
  return self;
}
