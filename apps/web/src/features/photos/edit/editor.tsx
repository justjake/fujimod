/* EDIT: a shot's edit, laid out as Lightroom lays out its panels. The whole
   picture stays in view at the right; a rail of panels and the panel in use
   run down the left. PRESETS holds the film simulations and the SD card's
   C1 to C7, each shown on this shot; LIGHT, COLOR, EFFECTS and DETAIL hold
   their settings in place, the tone curve and color wheel among them; CROP
   frames the picture. Every change is kept on the shot as it is made and
   can be undone; BACK leaves at any time and loses nothing. Q holds SAVE
   VERSION and the edit's other actions; the camera's own JPEG is never
   replaced. */
import type { JSX } from '@solidjs/web';
import { For, Show, createEffect, createSignal, onCleanup } from 'solid-js';

import { Artwork, stockArtwork } from '../../../design/artwork';
import { Choice, Slider, type ChoiceItem } from '../../../design/controls';
import '../../../design/design.css';
import type { Key } from '../../../design/kit/keys';
import { menuScreen } from '../../../design/kit/menu';
import { EditedDot, LegendChips } from '../../../design/kit/pieces';
import { questionScreen } from '../../../design/kit/question';
import type { Screen, Screens } from '../../../design/kit/screens';
import type { Item, Legend } from '../../../design/kit/terms';
import {
  CARD_RECIPES,
  CHROMA_SCALES,
  RAW_OPTIONS,
  RECIPE_SETTINGS,
  curveKnots,
  curveTilt,
  disp,
  fmtStep,
  fromDisp,
  setCurveData,
  type CurveChannel,
  type Film,
  type RecipeSetting,
  type SettingGroupId,
} from './develop/model';
import { ColorWheel, CurveChannelTabs, CurveGraph } from './develop/film-tools';
import { useHistogram } from './develop/picture';
import { fno } from '../playback/sample-card';
import type { Photo } from '../playback/types';
import {
  ASPECTS,
  FULL_CROP,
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
  type Output,
} from './edit';
import { RailIcon, RowIconView, type SectionIconId } from './icons';
import type { Library } from './library';
import { EditPicture, FILM_CATALOG, filmOf } from './picture';
import { onVersionImage, versionImage } from './render';
import './editor.css';

type PanelId = 'presets' | 'light' | 'color' | 'effects' | 'detail' | 'crop';

const PANELS: { id: PanelId; name: string; icon: SectionIconId | 'presets' }[] = [
  { id: 'presets', name: 'PRESETS', icon: 'presets' },
  { id: 'light', name: 'LIGHT', icon: 'light' },
  { id: 'color', name: 'COLOR', icon: 'color' },
  { id: 'effects', name: 'EFFECTS', icon: 'effects' },
  { id: 'detail', name: 'DETAIL', icon: 'detail' },
  { id: 'crop', name: 'CROP', icon: 'crop' },
];

/** The panel's width, beside the rail; the picture has the rest. */
const PANEL_W = 248;
const CONTROL_W = PANEL_W - 66;
/** The picture, fitted beside the panel. */
const VIEW_LEFT = 52 + PANEL_W;
const VIEW_SCALE = (720 - VIEW_LEFT - 8) / 720;

const SHIFT_MIN = -9;
const SHIFT_MAX = 9;
const CHANNELS: CurveChannel[] = ['all', 'r', 'g', 'b'];
const CROP_ACTIONS = ['ROTATE 90°', 'FLIP', 'RESET'] as const;

/** One row of a panel: how it is drawn, what the keys do on it, and the
 * caption over the picture while it has the focus. */
interface Row {
  id: string;
  view: (focused: boolean) => JSX.Element;
  /** ◀▶ and the rear dial: −1 or +1. */
  step?: (by: 1 | -1) => void;
  ok?: () => void;
  caption: () => string;
  /** Differs from the version it started from. */
  edited?: () => boolean;
}

/** A preset: a film simulation, or a custom setting from the SD card. */
interface Preset {
  name: string;
  apply: (e: Edit) => Edit;
}

export interface EditorOptions {
  screens: Screens;
  photo: Photo;
  library: Library;
  /** The other frames of the shot's group, for COPY EDIT TO GROUP. */
  group?: readonly Photo[];
}

export function editorScreen(o: EditorOptions): Screen {
  const { screens, photo, library } = o;
  const [panel, setPanel] = createSignal<PanelId>('presets');
  const [rows, setRows] = createSignal<Record<PanelId, number>>({
    presets: 0,
    light: 0,
    color: 0,
    effects: 0,
    detail: 0,
    crop: 0,
  });
  const [presetTab, setPresetTab] = createSignal<'film' | 'slots'>('film');
  /** The tone curve's knots take the keys. */
  const [curving, setCurving] = createSignal(false);
  const [knot, setKnot] = createSignal(4);
  const [channel, setChannel] = createSignal<CurveChannel>('all');
  /** The crop's frame takes the keys. */
  const [framing, setFraming] = createSignal(false);
  const [cropAction, setCropAction] = createSignal(0);
  /** AF-L: the picture as shot. */
  const [before, setBefore] = createSignal(false);

  const edit = () => library.edit(photo);
  const baseline = () => library.baseline(photo);
  const change = (next: Edit) => library.change(photo, next);
  const film = (): Film => edit().look ?? filmOf(edit().film);
  const setLook = (look: Film) => change({ ...edit(), look });
  const setCrop = (crop: Crop) => change({ ...edit(), crop });
  const histogram = useHistogram(() => ({ photo: photoUrl(photo), zoom: 1, x: 0.5, y: 0.5 }));

  /* ---- presets ---- */

  const presets = (): Preset[] =>
    presetTab() === 'film'
      ? FILM_CATALOG.map((f) => ({
          name: f.name,
          apply: (e: Edit) => ({ ...e, film: f.id, look: undefined }),
        }))
      : CARD_RECIPES.map((r) => ({
          name: `${r.slot} ${r.name}`,
          apply: (e: Edit) => ({ ...e, film: r.filmId, look: undefined, recipe: { ...r.recipe } }),
        }));
  const presetAt = () => Math.min(rows().presets, presets().length - 1);
  const isCurrent = (p: Preset) => sameEdit(p.apply(edit()), edit());
  /** The picture previews the preset in focus. */
  const shown = (): Edit => {
    if (before()) return asShot(photo);
    if (panel() === 'presets') return presets()[presetAt()]?.apply(edit()) ?? edit();
    return edit();
  };

  /* ---- rows ---- */

  const setRow = (id: PanelId, index: number) => setRows((r) => ({ ...r, [id]: index }));
  const clampStep = (value: number, count: number) => Math.max(0, Math.min(count - 1, value));

  const settingRow = (setting: RecipeSetting): Row => {
    const index = () => edit().recipe[setting.id] ?? 0;
    const count = setting.kind === 'slider' ? setting.steps.length : setting.choices.length;
    const set = (i: number) =>
      change({ ...edit(), recipe: { ...edit().recipe, [setting.id]: clampStep(i, count) } });
    const edited = () => index() !== (baseline().recipe[setting.id] ?? 0);
    const valueName = () =>
      setting.kind === 'slider'
        ? fmtStep(setting.steps[index()])
        : (setting.choices[index()]?.name ?? '');
    const items: ChoiceItem[] =
      setting.kind === 'choice'
        ? setting.choices.map((c) =>
            c.icon === undefined
              ? c.name
              : {
                  name: c.name,
                  art: (ink) => (
                    <Artwork src={stockArtwork(c.icon!)} class="h-[24px] w-[40px]" color={ink()} />
                  ),
                },
          )
        : [];
    return {
      id: setting.id,
      step: (by) => set(index() + by),
      edited,
      caption: () => `${setting.name}  ${valueName()}`,
      view: (focused) => (
        <>
          <span class="ed-icon">
            <RowIconView icon={setting.icon} color={focused ? '#fff' : 'rgb(255 255 255 / 0.75)'} />
          </span>
          <Show
            when={setting.kind === 'slider' ? setting : undefined}
            fallback={
              <Choice
                items={items}
                value={index()}
                width={CONTROL_W}
                height={36}
                focused={focused}
                changed={edited()}
                bare
                pick={set}
              />
            }
          >
            {(slider) => (
              <Slider
                value={index()}
                min={0}
                max={slider().steps.length - 1}
                step={1}
                zero={Math.max(0, slider().steps.indexOf(0))}
                format={(i) => fmtStep(slider().steps[i])}
                width={CONTROL_W}
                height={36}
                focused={focused}
                changed={edited()}
                bare
                set={set}
              />
            )}
          </Show>
        </>
      ),
    };
  };

  /** A named numeric row: push/pull, the WB shift, straightening, the
   * film's color scales. */
  const numberRow = (o: {
    id: string;
    name: string;
    value: () => number;
    min: number;
    max: number;
    step: number;
    zero?: number;
    format?: (v: number) => string;
    set: (v: number) => void;
    edited?: () => boolean;
  }): Row => ({
    id: o.id,
    step: (by) => o.set(Math.max(o.min, Math.min(o.max, o.value() + by * o.step))),
    edited: o.edited,
    caption: () => `${o.name}  ${(o.format ?? fmtStep)(o.value())}`,
    view: (focused) => (
      <>
        <span class="ed-name">{o.name}</span>
        <Slider
          value={o.value()}
          min={o.min}
          max={o.max}
          step={o.step}
          zero={o.zero}
          format={o.format}
          width={CONTROL_W - 30}
          height={36}
          focused={focused}
          changed={o.edited?.() ?? false}
          bare
          set={o.set}
        />
      </>
    ),
  });

  const pushRow = (): Row =>
    numberRow({
      id: 'push',
      name: 'PUSH/PULL',
      value: () => edit().push,
      min: 0,
      max: RAW_OPTIONS[0].values.length - 1,
      step: 1,
      zero: PUSH_ZERO,
      format: (i) => RAW_OPTIONS[0].values[i].replace(' EV', ''),
      set: (push) => change({ ...edit(), push }),
      edited: () => edit().push !== baseline().push,
    });

  const shiftRow = (key: 'shiftR' | 'shiftB', name: string): Row =>
    numberRow({
      id: key,
      name,
      value: () => edit().recipe[key],
      min: SHIFT_MIN,
      max: SHIFT_MAX,
      step: 1,
      set: (v) => change({ ...edit(), recipe: { ...edit().recipe, [key]: v } }),
      edited: () => edit().recipe[key] !== baseline().recipe[key],
    });

  const curveRow = (): Row => ({
    id: 'curve',
    ok: () => setCurving(true),
    caption: () => (curving() ? `TONE CURVE  KNOT ${knot() + 1}` : 'TONE CURVE'),
    edited: () =>
      JSON.stringify(curveKnots(film(), 'all')) !==
      JSON.stringify(curveKnots(filmOf(edit().film), 'all')),
    view: () => (
      <div class="ed-tool">
        <div class="ed-tool-head">
          <span>TONE CURVE</span>
          <CurveChannelTabs channel={channel()} film={film()} onSelect={setChannel} />
        </div>
        <CurveGraph
          film={film()}
          opened={filmOf(edit().film)}
          channel={channel()}
          histogram={histogram()}
          width={PANEL_W - 20}
          height={124}
          focus={curving() ? knot() : -1}
          bend={false}
          set={setLook}
          focusKnot={(k) => {
            setKnot(k);
            setCurving(true);
          }}
          active={curving()}
        />
      </div>
    ),
  });

  const wheelRow = (): Row => ({
    id: 'wheel',
    caption: () => 'COLOR WHEEL',
    view: () => (
      <div class="ed-tool ed-wheel">
        <ColorWheel film={film()} set={setLook} />
      </div>
    ),
  });

  const chromaRows = (): Row[] =>
    CHROMA_SCALES.map((c) =>
      numberRow({
        id: `chroma:${c.name}`,
        name: c.name === 'WARM/COOL' ? 'WARM' : c.name.slice(0, 3),
        value: () => c.get(film()),
        min: c.min,
        max: c.max,
        step: c.step,
        set: (v) => setLook(c.put(film(), v)),
        edited: () => c.get(film()) !== c.get(filmOf(edit().film)),
      }),
    );

  const cropRows = (): Row[] => {
    const crop = () => edit().crop;
    const aspect = () =>
      Math.max(
        0,
        ASPECTS.findIndex((a) => a.id === crop().aspect),
      );
    return [
      {
        id: 'aspect',
        step: (by) =>
          setCrop(withAspect(crop(), ASPECTS[clampStep(aspect() + by, ASPECTS.length)].id)),
        caption: () => `SHAPE  ${ASPECTS[aspect()].name}`,
        edited: () => crop().aspect !== baseline().crop.aspect,
        view: (focused) => (
          <Choice
            items={ASPECTS.map((a) => a.name)}
            value={aspect()}
            width={PANEL_W - 16}
            height={36}
            focused={focused}
            bare
            pick={(i) => setCrop(withAspect(crop(), ASPECTS[i].id))}
          />
        ),
      },
      numberRow({
        id: 'straighten',
        name: 'STRAIGHTEN',
        value: () => crop().angle,
        min: -45,
        max: 45,
        step: 0.5,
        format: (v) => `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v)}°`,
        set: (angle) => setCrop(straightened(crop(), angle)),
        edited: () => crop().angle !== baseline().crop.angle,
      }),
      {
        id: 'crop-actions',
        step: (by) => setCropAction((i) => clampStep(i + by, CROP_ACTIONS.length)),
        ok: () => runCropAction(cropAction()),
        caption: () => CROP_ACTIONS[cropAction()],
        view: (focused) => (
          <div class="ed-actions">
            <For each={CROP_ACTIONS}>
              {(name, i) => (
                <button
                  type="button"
                  class="ed-action"
                  data-on={focused && cropAction() === i() ? '' : undefined}
                  onClick={() => {
                    setCropAction(i());
                    runCropAction(i());
                  }}
                >
                  {name}
                </button>
              )}
            </For>
          </div>
        ),
      },
      {
        id: 'frame',
        ok: () => setFraming(true),
        caption: () => 'ADJUST ON PICTURE',
        view: () => <span class="ed-name ed-wide">ADJUST ON PICTURE</span>,
      },
    ];
  };
  const runCropAction = (i: number) => {
    const crop = edit().crop;
    if (i === 0) setCrop({ ...crop, turns: ((crop.turns + 1) % 4) as Crop['turns'] });
    else if (i === 1) setCrop({ ...crop, flip: !crop.flip });
    else setCrop(FULL_CROP);
  };

  const group = (id: SettingGroupId) =>
    RECIPE_SETTINGS.filter((s) => s.group === id).map(settingRow);

  const panelRows = (id: PanelId): Row[] => {
    switch (id) {
      case 'presets':
        return [];
      case 'light':
        return [...group('light'), pushRow(), curveRow()];
      case 'color':
        return [
          ...group('color'),
          shiftRow('shiftR', 'WB R'),
          shiftRow('shiftB', 'WB B'),
          wheelRow(),
          ...chromaRows(),
        ];
      case 'effects':
        return group('effects');
      case 'detail':
        return group('detail');
      case 'crop':
        return cropRows();
    }
  };
  /* Each panel's rows are made once; they read the edit as they draw. */
  const made = new Map<PanelId, Row[]>();
  const rowsOf = (id: PanelId) => {
    let list = made.get(id);
    if (!list) {
      list = panelRows(id);
      made.set(id, list);
    }
    return list;
  };
  const rowAt = () => {
    const list = rowsOf(panel());
    return list[Math.min(rows()[panel()], list.length - 1)];
  };

  /* ---- Q: the edit's actions ---- */

  const versionName = () => {
    const versions = library.versions(photo);
    const unsaved = versions.find((v) => v.kind === 'unsaved');
    if (unsaved) return `V${unsaved.number}`;
    const saved = versions.filter((v) => v.kind === 'saved');
    return saved.length ? `V${saved[saved.length - 1].number}` : 'AS SHOT';
  };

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

  const OUTPUT_KEYS: { key: keyof Output; option: number }[] = [
    { key: 'type', option: 2 },
    { key: 'size', option: 3 },
    { key: 'quality', option: 4 },
    { key: 'space', option: 1 },
    { key: 'lmo', option: 5 },
  ];

  const actions = (): Screen =>
    menuScreen({
      screens,
      presentation: 'sheet',
      declare: () => {
        const items: Item[] = [
          {
            term: 'action',
            id: 'save',
            label: 'SAVE VERSION',
            detail: library.unsaved(photo) ? versionName() : undefined,
            follows: 'done',
            disabled: !library.unsaved(photo),
            run: () => {
              const number = library.save(photo);
              screens.pop();
              if (number !== null) screens.notify(`SAVED AS ${fno(photo)} · V${number}`);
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
        const output: Item[] = OUTPUT_KEYS.map(({ key, option }) => ({
          term: 'setting',
          id: `output:${key}`,
          label: RAW_OPTIONS[option].name,
          value: {
            kind: 'choices',
            choices: RAW_OPTIONS[option].values.map((name) => ({ name })),
            index: edit().output[key],
          },
          set: (i) => change({ ...edit(), output: { ...edit().output, [key]: i as number } }),
        }));
        return {
          title: `${fno(photo)} · ${versionName()}`,
          sections: [{ items }, { title: 'SAVED AS', items: output }],
        };
      },
    });

  /* ---- keys ---- */

  const goPanel = (by: 1 | -1) => {
    const at = PANELS.findIndex((p) => p.id === panel());
    setPanel(PANELS[clampStep(at + by, PANELS.length)].id);
    setCurving(false);
  };

  const curveKey = (key: Key): boolean => {
    const f = film();
    const ch = channel();
    if (key === 'left' || key === 'right')
      setKnot((k) => clampStep(k + (key === 'right' ? 1 : -1), 10));
    else if (key === 'up' || key === 'down') {
      const knots = [...curveKnots(f, ch)];
      knots[knot()] = fromDisp(disp(knots[knot()]) + (key === 'up' ? 1 : -1) / 70);
      setLook(setCurveData(f, ch, knots, curveTilt(f, ch)));
    } else if (key === 'rear-' || key === 'rear+') {
      const at = CHANNELS.indexOf(ch);
      setChannel(CHANNELS[clampStep(at + (key === 'rear+' ? 1 : -1), CHANNELS.length)]);
    } else if (key === 'ok' || key === 'back') setCurving(false);
    return true;
  };

  const frameKey = (key: Key): boolean => {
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
        setFraming(false);
        return true;
      default:
        return true;
    }
  };

  const presetKey = (key: Key): boolean => {
    const at = presetAt();
    const count = presets().length;
    switch (key) {
      case 'left':
      case 'rear-':
        setRow('presets', clampStep(at - 1, count));
        return true;
      case 'right':
      case 'rear+':
        setRow('presets', clampStep(at + 1, count));
        return true;
      case 'up':
        if (at < 2) setPresetTab('film');
        else setRow('presets', at - 2);
        return true;
      case 'down':
        setRow('presets', clampStep(at + 2, count));
        return true;
      case 'ok': {
        const p = presets()[at];
        if (p) change(p.apply(edit()));
        return true;
      }
      default:
        return false;
    }
  };

  const legend = (): Legend => {
    if (framing())
      return [
        { cap: 'up-down', label: 'MOVE' },
        { cap: 'rear', label: 'SIZE' },
        { cap: 'front', label: 'STRAIGHTEN' },
        { cap: 'ok', label: 'DONE' },
      ];
    if (curving())
      return [
        { cap: 'left-right', label: 'KNOT' },
        { cap: 'up-down', label: 'RAISE' },
        { cap: 'rear', label: 'CHANNEL' },
        { cap: 'ok', label: 'DONE' },
      ];
    if (panel() === 'presets')
      return [
        { cap: 'ok', label: 'APPLY' },
        { cap: 'q', label: 'ACTIONS' },
      ];
    return [
      ...(rowAt()?.ok ? [{ cap: 'ok' as const, label: 'ADJUST' }] : []),
      { cap: 'q', label: 'ACTIONS' },
      { cap: 'afl', label: before() ? 'EDITED' : 'BEFORE' },
    ];
  };

  const key = (key: Key): boolean => {
    if (framing()) return frameKey(key);
    if (curving()) return curveKey(key);
    if (before() && key !== 'afl') setBefore(false);
    switch (key) {
      case 'play':
        screens.pop();
        return true;
      case 'q':
        screens.push(actions());
        return true;
      case 'fn':
        library.undo(photo);
        return true;
      case 'afl':
        setBefore((b) => !b);
        return true;
      case 'front-':
      case 'front+':
        goPanel(key === 'front+' ? 1 : -1);
        return true;
      case 'back':
        return false;
    }
    if (panel() === 'presets') return presetKey(key);
    const list = rowsOf(panel());
    const at = Math.min(rows()[panel()], list.length - 1);
    const row = list[at];
    switch (key) {
      case 'up':
      case 'down':
        setRow(panel(), clampStep(at + (key === 'down' ? 1 : -1), list.length));
        return true;
      case 'left':
      case 'right':
      case 'rear-':
      case 'rear+':
        row?.step?.(key === 'right' || key === 'rear+' ? 1 : -1);
        return true;
      case 'ok':
        row?.ok?.();
        return true;
      default:
        return false;
    }
  };

  /* ---- view ---- */

  const PresetsPanel = () => {
    const [ready, setReady] = createSignal(0);
    onCleanup(onVersionImage(() => setReady((n) => n + 1)));
    const thumb = (p: Preset) => {
      ready();
      return versionImage(photo, p.apply(edit())) ?? photoUrl(photo);
    };
    return (
      <>
        <div class="ed-tabs">
          <button
            type="button"
            data-on={presetTab() === 'film' ? '' : undefined}
            onClick={() => {
              setPresetTab('film');
              setRow('presets', 0);
            }}
          >
            FILM
          </button>
          <button
            type="button"
            data-on={presetTab() === 'slots' ? '' : undefined}
            onClick={() => {
              setPresetTab('slots');
              setRow('presets', 0);
            }}
          >
            C1–C7
          </button>
        </div>
        <div class="ed-presets">
          <For each={presets()}>
            {(p, i) => (
              <button
                type="button"
                class="ed-preset"
                data-focus={presetAt() === i() ? '' : undefined}
                aria-label={p.name}
                onClick={() => {
                  if (presetAt() === i()) change(p.apply(edit()));
                  else setRow('presets', i());
                }}
              >
                <img src={thumb(p)} alt="" draggable={false} />
                <Show when={isCurrent(p)}>
                  <span class="ed-current">✓</span>
                </Show>
                <span class="ed-preset-name">{p.name}</span>
              </button>
            )}
          </For>
        </div>
      </>
    );
  };

  const RowsPanel = (props: { id: PanelId }) => {
    let column: HTMLDivElement | undefined;
    createEffect(
      () => rows()[props.id],
      () => {
        /* The focused row comes wholly into the column's view. */
        requestAnimationFrame(() => {
          const row = column?.querySelector<HTMLElement>('[data-focus]');
          if (!column || !row) return;
          const top = row.offsetTop - column.offsetTop;
          const bottom = top + row.offsetHeight + 8;
          if (top < column.scrollTop) column.scrollTop = top;
          else if (bottom > column.scrollTop + column.clientHeight)
            column.scrollTop = bottom - column.clientHeight;
        });
      },
    );
    return (
      <div class="ed-rows" ref={(el) => (column = el)}>
        <For each={rowsOf(props.id)}>
          {(row, i) => {
            const focused = () => rows()[props.id] === i();
            return (
              <div
                class="ed-row"
                data-row={row.id}
                data-focus={focused() ? '' : undefined}
                data-active={focused() && (curving() || framing()) ? '' : undefined}
                onPointerDown={() => setRow(props.id, i())}
              >
                {row.view(focused())}
                <Show when={row.edited?.()}>
                  <span class="ed-edited">
                    <EditedDot />
                  </span>
                </Show>
              </div>
            );
          }}
        </For>
      </div>
    );
  };

  const caption = () => {
    if (before()) return 'AS SHOT';
    if (panel() === 'presets') return presets()[presetAt()]?.name;
    return rowAt()?.caption();
  };

  return {
    presentation: 'page',
    legend,
    key,
    view: () => (
      <div class="ed" data-testid="editor">
        <div
          class="ed-picture"
          style={{ left: `${VIEW_LEFT + 4}px`, transform: `scale(${VIEW_SCALE})` }}
        >
          <EditPicture
            edit={shown()}
            photo={photoUrl(photo)}
            adjusting={panel() === 'crop'}
            setCrop={setCrop}
          />
        </div>
        <div class="ed-over" style={{ left: `${VIEW_LEFT + 10}px` }}>
          <span class="ed-title" data-testid="editor-title">
            {fno(photo)} · {versionName()}
            <Show when={library.unsaved(photo)}>
              <EditedDot />
            </Show>
          </span>
          <Show when={caption()}>{(text) => <span class="ed-caption">{text()}</span>}</Show>
        </div>
        <nav class="ed-rail">
          <For each={PANELS}>
            {(p) => (
              <button
                type="button"
                aria-label={p.name}
                data-on={panel() === p.id ? '' : undefined}
                onClick={() => {
                  setPanel(p.id);
                  setCurving(false);
                }}
              >
                <Show
                  when={p.icon !== 'presets'}
                  fallback={
                    <svg width="24" height="24" viewBox="0 0 24 24" class="ed-presets-icon">
                      <rect x="3" y="3" width="8" height="8" rx="1.5" />
                      <rect x="13" y="3" width="8" height="8" rx="1.5" />
                      <rect x="3" y="13" width="8" height="8" rx="1.5" />
                      <rect x="13" y="13" width="8" height="8" rx="1.5" />
                    </svg>
                  }
                >
                  <RailIcon id={p.icon as SectionIconId} color="currentColor" size={24} />
                </Show>
              </button>
            )}
          </For>
        </nav>
        <section class="ed-panel" style={{ width: `${PANEL_W}px` }}>
          <div class="ed-panel-title">{PANELS.find((p) => p.id === panel())!.name}</div>
          <Show when={panel() === 'presets'} fallback={<RowsPanel id={panel()} />}>
            <PresetsPanel />
          </Show>
        </section>
        <LegendChips legend={legend()} send={screens.press} corner="bottom-right" />
      </div>
    ),
  };
}
