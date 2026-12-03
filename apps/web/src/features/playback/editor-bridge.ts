import {
  BASES,
  BASE_RECIPE,
  CLARITY_STEPS,
  LEVELS,
  NEUTRAL_RECIPE,
  NR_LEVELS,
  RECIPE_SETTINGS,
  SPLIT,
  activeFilmEntry,
  activeRawFrame,
  cloneFilm,
  createInitialState,
  enterSection,
  fmtStep,
  initialFilmCatalog,
  isFilmDirty,
  isInFilmArea,
  isRecipeDirty,
  press,
  sectionOfFocus,
  settingValueName,
  stateRaws,
  switchRawFrame,
  turnFrontDialOnCrop,
  visibleRailIds,
  type EditVersion,
  type FilmEntry,
  type RawFrame,
  type RecipeValues,
  type SavedRecipe,
  type UnifiedState,
} from './editor/model';
import type { CameraKey } from '../../design/screen';
import { FULL_CROP, isFree } from './editor/crop';
import { fno } from './sample-card';
import {
  CUSTOM_SLOTS,
  type CustomSlot,
  type FilmSim,
  type HintMap,
  type KeyCode,
  type OpenEditorRequest,
  type Photo,
  type PhotoEditVersion,
} from './types';

const lv = (n: number) => LEVELS.indexOf(n);
const cl = (n: number) => CLARITY_STEPS.indexOf(n);
const nr = (n: number | string) => NR_LEVELS.indexOf(n);

interface RecipePreset {
  filmId: string;
  author: string;
  recipe: RecipeValues;
}

const RECIPE_PRESETS: Record<string, RecipePreset> = {
  'Kodachrome 64': {
    filmId: 'classic-chrome',
    author: 'FujiXWeekly',
    recipe: {
      ...BASE_RECIPE,
      dr: 2,
      highlight: lv(-1),
      shadow: lv(1),
      color: lv(1),
      chrome: 2,
      sharp: lv(1),
      clarity: cl(1),
      nr: nr(-2),
      grain: 1,
      shiftR: 2,
      shiftB: -4,
    },
  },
  'Velvia Sunset': {
    filmId: 'velvia',
    author: 'Fujimod',
    recipe: {
      ...NEUTRAL_RECIPE,
      dr: 2,
      highlight: lv(0),
      shadow: lv(1),
      color: lv(2),
      chrome: 2,
      fxblue: 1,
      sharp: lv(1),
      shiftR: 3,
      shiftB: -2,
    },
  },
  'Portra 400': {
    filmId: 'pro-neg-std',
    author: 'FujiXWeekly',
    recipe: {
      ...NEUTRAL_RECIPE,
      dr: 3,
      highlight: lv(-2),
      shadow: lv(-1),
      color: lv(1),
      chrome: 1,
      sharp: lv(-1),
      grain: 1,
      halation: 1,
      shiftR: 2,
      shiftB: -4,
    },
  },
  'Nostalgic Neg.': {
    filmId: 'leica-x',
    author: 'Fujimod',
    recipe: {
      ...BASE_RECIPE,
      dr: 2,
      highlight: lv(-1),
      shadow: lv(1),
      color: lv(1),
      chrome: 1,
      grain: 1,
      shiftR: 3,
      shiftB: -3,
    },
  },
  'Night Neutral': {
    filmId: 'pro-neg-hi',
    author: 'Fujimod',
    recipe: {
      ...NEUTRAL_RECIPE,
      dr: 2,
      highlight: lv(-1),
      shadow: lv(-1),
      color: lv(0),
      nr: nr(-1),
      halation: 1,
      shiftR: 0,
      shiftB: 1,
    },
  },
  'Tri-X 400': {
    filmId: 'acros',
    author: 'FujiXWeekly',
    recipe: {
      ...NEUTRAL_RECIPE,
      dr: 2,
      highlight: lv(1),
      shadow: lv(2),
      sharp: lv(1),
      clarity: cl(2),
      grain: 2,
      grainSize: 1,
      shiftR: 0,
      shiftB: 0,
    },
  },
  'PROVIA/STANDARD': {
    filmId: 'provia',
    author: 'FUJIFILM',
    recipe: { ...NEUTRAL_RECIPE },
  },
  'Velvia/VIVID': {
    filmId: 'velvia',
    author: 'FUJIFILM',
    recipe: { ...NEUTRAL_RECIPE },
  },
  ACROS: {
    filmId: 'acros',
    author: 'FUJIFILM',
    recipe: { ...NEUTRAL_RECIPE, grain: 1 },
  },
};

function filmIdFromSim(sim: FilmSim): string {
  switch (sim) {
    case 'PROVIA':
      return 'provia';
    case 'VELVIA':
      return 'velvia';
    case 'ACROS':
      return 'acros';
    case 'CLASSIC CHROME':
    default:
      return 'classic-chrome';
  }
}

export function presetForPhoto(p: Photo): RecipePreset {
  const byName = RECIPE_PRESETS[p.recipe];
  if (byName) return byName;
  return {
    filmId: filmIdFromSim(p.film),
    author: 'Fujimod',
    recipe: { ...NEUTRAL_RECIPE },
  };
}

export function buildSavedRecipesFromSlots(
  liveSlots: Record<CustomSlot, string>,
  overrides?: Partial<Record<CustomSlot, SavedRecipe>>,
): SavedRecipe[] {
  const out: SavedRecipe[] = [];
  for (const slot of CUSTOM_SLOTS) {
    const custom = overrides?.[slot];
    if (custom) {
      out.push({ ...custom, recipe: { ...custom.recipe } });
      continue;
    }
    const name = liveSlots[slot];
    if (!name) continue;
    const preset = RECIPE_PRESETS[name] ?? {
      filmId: 'classic-chrome',
      author: 'Fujimod',
      recipe: { ...BASE_RECIPE },
    };
    out.push({
      slot,
      name: name.toUpperCase(),
      author: preset.author,
      filmId: preset.filmId,
      recipe: { ...preset.recipe },
    });
  }
  return out;
}

const FILM_LOOK_TAGS: Record<string, string> = {
  provia: 'PRO',
  velvia: 'VEL',
  astia: 'AST',
  'classic-chrome': 'CC',
  'pro-neg-hi': 'PNH',
  'pro-neg-std': 'PNS',
  monochrome: 'MONO',
  acros: 'ACROS',
  eterna: 'ET',
  'classic-neg': 'NC',
  'nostalgic-neg': 'NN',
  'reala-ace': 'RA',
  'leica-x': 'LEI',
};

export function filmLookTag(filmId: string, films?: readonly FilmEntry[]): string {
  const direct = FILM_LOOK_TAGS[filmId];
  if (direct) return direct;
  const entry = films?.find((f) => f.id === filmId);
  if (entry) return entry.short.replace(/\s+/g, '').slice(0, 5).toUpperCase();
  return filmId.slice(0, 4).toUpperCase();
}

/** The number in a version label ("2 AST" -> 2); ORIG has none. */
export function versionNumber(label: string): number | undefined {
  const m = /^(\d+) /.exec(label);
  return m ? Number(m[1]) : undefined;
}

/** The number a new version takes: one above the highest the photo has ever issued. */
export function nextVersionNumber(
  versions: readonly { label: string; nextNumber?: number }[],
): number {
  let next = versions[0]?.nextNumber ?? 1;
  for (const v of versions) next = Math.max(next, (versionNumber(v.label) ?? 0) + 1);
  return next;
}

/** Label for a new version ("<next number> <film tag>"), or, with `relabelIndex`, that version's
 *  existing number with the new film tag. */
export function uniqueLookLabel(
  filmId: string,
  versions: readonly EditVersion[],
  films?: readonly FilmEntry[],
  relabelIndex = -1,
): string {
  const tag = filmLookTag(filmId, films);
  const kept = relabelIndex > 0 ? versionNumber(versions[relabelIndex]?.label ?? '') : undefined;
  return `${kept ?? nextVersionNumber(versions)} ${tag}`;
}

/** Append a new version; ORIG records the issued number so it is never reused after a delete. */
export function appendNumberedVersion<V extends { label: string; nextNumber?: number }>(
  versions: readonly V[],
  created: V,
): V[] {
  const issued = versionNumber(created.label) ?? 0;
  const [orig, ...rest] = versions;
  return [
    { ...orig, nextNumber: Math.max(nextVersionNumber(versions), issued + 1) },
    ...rest,
    created,
  ];
}

export function ensurePhotoVersions(
  p: Photo,
  films: readonly FilmEntry[],
): { versions: EditVersion[]; activeVersion: number } {
  if (p.versions && p.versions.length > 0) {
    const versions: EditVersion[] = p.versions.map((v) => ({
      id: v.id,
      label: v.label,
      filmId: v.filmId,
      film: cloneFilm(v.film),
      recipeName: v.recipeName,
      slot: v.slot,
      recipe: { ...v.recipe },
      filmOnly: v.filmOnly,
      crop: v.crop,
      nextNumber: v.nextNumber,
    }));
    const activeVersion = Math.max(0, Math.min(versions.length - 1, p.activeVersion ?? 0));
    return { versions, activeVersion };
  }
  const preset = presetForPhoto(p);
  const entry = films.find((f) => f.id === preset.filmId) ?? films[3];
  const asShot: EditVersion = {
    id: 'as-shot',
    label: 'ORIG',
    filmId: entry.id,
    film: cloneFilm(entry.film),
    recipeName: p.recipe.toUpperCase(),
    slot: p.c,
    recipe: { ...preset.recipe },
    filmOnly: false,
  };
  return { versions: [asShot], activeVersion: 0 };
}

export function photoToRawFrame(p: Photo, films?: readonly FilmEntry[]): RawFrame {
  const preset = presetForPhoto(p);
  // Always develop from the original unmodified source image, never double-grading a rendered JPEG
  const src = p.img !== undefined ? `/features/playback/img/${p.img}.webp` : p.developedUrl;
  const ver = films ? ensurePhotoVersions(p, films) : undefined;
  return {
    name: `DSCF${String(p.no).padStart(4, '0')}.RAF`,
    info: `${p.f} · ${p.ss} · ${p.iso}`,
    src,
    photoNo: p.no,
    picked: p.picked,
    filmId: ver ? ver.versions[ver.activeVersion].filmId : preset.filmId,
    recipeName: ver ? ver.versions[ver.activeVersion].recipeName : p.recipe.toUpperCase(),
    slot: ver ? ver.versions[ver.activeVersion].slot : p.c,
    recipe: ver ? { ...ver.versions[ver.activeVersion].recipe } : { ...preset.recipe },
    versions: ver?.versions,
    activeVersion: ver?.activeVersion,
  };
}

export function buildEditorStateFromPlayback(
  req: OpenEditorRequest,
  liveSlots: Record<CustomSlot, string>,
  cardPhotos: readonly Photo[],
  overrides?: Partial<Record<CustomSlot, SavedRecipe>>,
): UnifiedState {
  const films = initialFilmCatalog();
  const copySources = cardPhotos
    .filter((p) => p.type !== 'movie')
    .map((p) => {
      const { versions: all, activeVersion: at } = ensurePhotoVersions(p, films);
      const shown = all[at] ?? all[0];
      return {
        name: fno(p),
        recipeName: shown.recipeName,
        filmId: shown.filmId,
        film: shown.film,
        recipe: shown.recipe,
      };
    });
  const rawFrames = req.photos.map((p) => photoToRawFrame(p, films));
  const activeIdx = Math.max(0, Math.min(rawFrames.length - 1, req.activeIndex));
  const activePhoto = req.photos[activeIdx] ?? req.photos[0];
  const activeFrame = rawFrames[activeIdx] ?? rawFrames[0];
  const versions = activeFrame.versions ?? ensurePhotoVersions(activePhoto, films).versions;
  const activeVersion = activeFrame.activeVersion ?? 0;
  const current = versions[activeVersion] ?? versions[0];
  const asShot = versions[0];
  const preset = presetForPhoto(activePhoto);
  const savedRecipes = buildSavedRecipesFromSlots(liveSlots, overrides);
  const slotMatch =
    current.slot || CUSTOM_SLOTS.find((s) => liveSlots[s] === activePhoto.recipe) || activePhoto.c;

  return createInitialState({
    mode: 'raw',
    crop: activeIdx + 1,
    rawFrames,
    savedRecipes,
    copySources,
    slot: slotMatch,
    recipeName: current.recipeName,
    recipeAuthor: preset.author,
    recipe: { ...current.recipe },
    savedRecipe: { ...asShot.recipe },
    savedFilmId: asShot.filmId,
    films,
    filmId: current.filmId,
    film: cloneFilm(current.film),
    filmOnly: current.filmOnly,
    shotCrop: current.crop ?? FULL_CROP,
    versioned: true,
    versions,
    activeVersion,
    versionDirty: false,
    collapsed: {
      raw: true,
      crop: true,
      recipe: true,
      film: true,
      light: false,
      color: false,
      detail: false,
      effects: false,
    },
    focus: { kind: 'film-tiles' },
    scrollTo: 'film',
  });
}

function nextEditId(versions: readonly EditVersion[]): string {
  let max = 0;
  for (const v of versions) {
    const m = /^edit-(\d+)$/i.exec(v.id);
    if (m) max = Math.max(max, Number(m[1]));
  }
  return `edit-${max + 1}`;
}

/** Sync live look edits into the non-destructive version stack:
 *  - Editing while on ORIG (index 0) auto-creates a new working look named after its Film Sim (e.g. CC, ACROS)
 *  - Editing while on an edit updates it in-place (re-labeling cleanly if you switch Film Sim)
 *  - ORIG stays immutable */
export function syncVersionAfterEdit(prev: UnifiedState, next: UnifiedState): UnifiedState {
  if (!next.versioned || !next.versions?.length) return next;
  const lookChanged =
    next.recipe !== prev.recipe ||
    next.film !== prev.film ||
    next.filmId !== prev.filmId ||
    next.filmOnly !== prev.filmOnly ||
    next.shotCrop !== prev.shotCrop;
  if (!lookChanged) return next;

  let versions = [...next.versions];
  let activeVersion = next.activeVersion ?? 0;

  if (activeVersion === 0) {
    const created: EditVersion = {
      id: nextEditId(versions),
      label: uniqueLookLabel(next.filmId, versions, next.films),
      filmId: next.filmId,
      film: cloneFilm(next.film),
      recipeName: next.recipeName,
      slot: next.slot,
      recipe: { ...next.recipe },
      filmOnly: next.filmOnly,
      crop: next.shotCrop,
    };
    versions = appendNumberedVersion(versions, created);
    activeVersion = versions.length - 1;
  } else {
    const cur = versions[activeVersion];
    const nextLabel =
      next.filmId !== cur.filmId
        ? uniqueLookLabel(next.filmId, versions, next.films, activeVersion)
        : cur.label;
    versions[activeVersion] = {
      ...cur,
      label: nextLabel,
      filmId: next.filmId,
      film: cloneFilm(next.film),
      recipeName: next.recipeName,
      slot: next.slot,
      recipe: { ...next.recipe },
      filmOnly: next.filmOnly,
      crop: next.shotCrop,
    };
  }

  const rawFrames = next.rawFrames
    ? next.rawFrames.map((f, i) =>
        i === next.crop - 1 ? { ...f, versions, activeVersion, edited: true } : f,
      )
    : undefined;

  return {
    ...next,
    versions,
    activeVersion,
    versionDirty: true,
    created: 0,
    createdAll: false,
    rawFrames,
  };
}

/** Switch to an existing look (0 = ORIG, 1..n = film-named edits). */
export function selectVersion(s: UnifiedState, index: number): UnifiedState {
  if (!s.versions?.length) return s;
  const clamped = Math.max(0, Math.min(s.versions.length - 1, index));
  const target = s.versions[clamped];
  if (!target) return s;
  const rawFrames = s.rawFrames
    ? s.rawFrames.map((f, i) =>
        i === s.crop - 1 ? { ...f, versions: s.versions, activeVersion: clamped, edited: true } : f,
      )
    : undefined;
  return {
    ...s,
    activeVersion: clamped,
    filmId: target.filmId,
    film: cloneFilm(target.film),
    recipeName: target.recipeName,
    slot: target.slot,
    recipe: { ...target.recipe },
    filmOnly: target.filmOnly,
    shotCrop: target.crop ?? FULL_CROP,
    versionDirty: true,
    rawFrames,
  };
}

/** Freeze the current look and fork a brand-new look starting from the current settings. */
export function forkNewVersion(s: UnifiedState): UnifiedState {
  if (!s.versions?.length) return s;
  const created: EditVersion = {
    id: nextEditId(s.versions),
    label: uniqueLookLabel(s.filmId, s.versions, s.films),
    filmId: s.filmId,
    film: cloneFilm(s.film),
    recipeName: s.recipeName,
    slot: s.slot,
    recipe: { ...s.recipe },
    filmOnly: s.filmOnly,
    crop: s.shotCrop,
  };
  const versions = appendNumberedVersion(s.versions, created);
  const activeVersion = versions.length - 1;
  const rawFrames = s.rawFrames
    ? s.rawFrames.map((f, i) =>
        i === s.crop - 1 ? { ...f, versions, activeVersion, edited: true } : f,
      )
    : undefined;
  return {
    ...s,
    versions,
    activeVersion,
    versionDirty: true,
    rawFrames,
  };
}

export function toPhotoEditVersions(
  versions: readonly EditVersion[],
  existing?: readonly PhotoEditVersion[],
): PhotoEditVersion[] {
  const byId = new Map((existing ?? []).map((v) => [v.id, v]));
  return versions.map((v) => {
    const prev = byId.get(v.id);
    return {
      id: v.id,
      label: v.label,
      filmId: v.filmId,
      film: cloneFilm(v.film),
      recipeName: v.recipeName,
      slot: v.slot,
      recipe: { ...v.recipe },
      filmOnly: v.filmOnly,
      crop: v.crop,
      nextNumber: v.nextNumber,
      developedUrl: prev?.developedUrl,
      summary: prev?.summary,
    };
  });
}

export function buildLiveEditorState(
  liveSlots: Record<CustomSlot, string>,
  fallbackPhoto: Photo | null,
  overrides?: Partial<Record<CustomSlot, SavedRecipe>>,
): UnifiedState {
  const savedRecipes = buildSavedRecipesFromSlots(liveSlots, overrides);
  const firstSlot = savedRecipes[0];
  const films = initialFilmCatalog();
  const filmId = firstSlot?.filmId ?? 'classic-chrome';
  const entry = films.find((f) => f.id === filmId) ?? films[3];
  const recipe = firstSlot ? { ...firstSlot.recipe } : { ...BASE_RECIPE };
  const rawFrames = fallbackPhoto ? [photoToRawFrame(fallbackPhoto)] : undefined;

  return createInitialState({
    mode: 'live',
    crop: 1,
    rawFrames,
    savedRecipes,
    slot: firstSlot?.slot ?? 'C1',
    recipeName: firstSlot?.name ?? 'KODAK GOLD 200',
    recipeAuthor: firstSlot?.author ?? 'FujiXWeekly',
    recipe,
    savedRecipe: { ...recipe },
    savedFilmId: entry.id,
    films,
    filmId: entry.id,
    film: cloneFilm(entry.film),
    focus: { kind: 'film-tiles' },
  });
}

export type ExitPromptAction =
  | 'create'
  | 'createAll'
  | 'createPicked'
  | 'newLook'
  | 'revertOrig'
  | 'save'
  | 'discard'
  | 'cancel';

export interface ExitPromptOption {
  id: ExitPromptAction;
  label: string;
}

export interface EditorAuxState {
  panelHidden: boolean;
  previewZoom: number;
  previewPan: [number, number];
  exitPrompt: { focus: number; kind?: 'exit' | 'quick' } | null;
}

export const DEFAULT_EDITOR_AUX: EditorAuxState = {
  panelHidden: false,
  previewZoom: 1,
  previewPan: [0.5, 0.5],
  exitPrompt: null,
};

export function formatPreviewZoom(z: number): string {
  const rounded = Math.round(z * 10) / 10;
  return Number.isInteger(rounded) ? String(rounded) : rounded.toFixed(1);
}

export interface EditorDispatchResult {
  state: UnifiedState;
  aux: EditorAuxState;
  exit?: boolean;
  exitAction?: ExitPromptAction;
  createJpegFrame?: RawFrame;
  createBatch?: { frames: RawFrame[]; label: string };
  syncedSlot?: { slot: CustomSlot; recipeName: string };
}

export function isEditorUnsaved(s: UnifiedState): boolean {
  // Versioned mode auto-saves seamlessly on exit — never nags with a Save/Discard modal.
  if (s.versioned) return false;
  const dirty = isRecipeDirty(s) || isFilmDirty(s);
  if (!dirty) return false;
  if (s.mode === 'raw' && (s.createdAll || (s.created === s.crop && s.created > 0))) return false;
  return true;
}

export function exitPromptOptions(s: UnifiedState): ExitPromptOption[] {
  const opts: ExitPromptOption[] = [];
  if (s.mode === 'raw') {
    const raws = stateRaws(s);
    if (raws.length > 1) {
      opts.push({ id: 'createAll', label: `CREATE ALL ${raws.length} & EXIT` });
      const picked = raws.filter((r) => r.picked);
      if (picked.length > 0 && picked.length < raws.length) {
        opts.push({ id: 'createPicked', label: `CREATE ${picked.length} PICKED & EXIT` });
      } else {
        opts.push({ id: 'create', label: 'CREATE THIS JPEG & EXIT' });
      }
    } else {
      opts.push({ id: 'create', label: 'CREATE JPEG & EXIT' });
    }
  }
  const isCustomSlot = (val: string): val is CustomSlot =>
    (CUSTOM_SLOTS as readonly string[]).includes(val);
  if (isCustomSlot(s.slot) && !s.recipeProtected) {
    opts.push({ id: 'save', label: `SAVE TO ${s.slot} & EXIT` });
  }
  opts.push({ id: 'discard', label: 'DISCARD & EXIT' });
  opts.push({ id: 'cancel', label: 'KEEP EDITING' });
  return opts;
}

export function quickMenuOptions(s: UnifiedState): ExitPromptOption[] {
  const opts: ExitPromptOption[] = [];
  if (s.versioned) {
    opts.push({ id: 'newLook', label: 'NEW VARIANT (FORK)' });
  }
  const isCustomSlot = (val: string): val is CustomSlot =>
    (CUSTOM_SLOTS as readonly string[]).includes(val);
  if (isCustomSlot(s.slot) && !s.recipeProtected) {
    opts.push({ id: 'save', label: `SAVE TO ${s.slot}` });
  }
  if (s.mode === 'raw') {
    const raws = stateRaws(s);
    if (raws.length > 1) {
      opts.push({ id: 'createAll', label: `APPLY TO ALL (${raws.length})` });
      const picked = raws.filter((r) => r.picked);
      if (picked.length > 0 && picked.length < raws.length) {
        opts.push({ id: 'createPicked', label: `APPLY TO PICKED (${picked.length})` });
      }
    }
  }
  if (s.versioned && (s.activeVersion ?? 0) > 0) {
    opts.push({ id: 'revertOrig', label: 'REVERT TO ORIG' });
  }
  opts.push({ id: 'cancel', label: 'CANCEL' });
  return opts;
}

export function activePromptOptions(
  s: UnifiedState,
  prompt: { focus: number; kind?: 'exit' | 'quick' },
): ExitPromptOption[] {
  return prompt.kind === 'quick' ? quickMenuOptions(s) : exitPromptOptions(s);
}
export function requestEditorExit(s: UnifiedState, aux: EditorAuxState): EditorDispatchResult {
  if (isEditorUnsaved(s)) {
    return {
      state: s,
      aux: { ...aux, panelHidden: false, exitPrompt: { focus: 0, kind: 'exit' } },
    };
  }
  return { state: s, aux: { ...DEFAULT_EDITOR_AUX }, exit: true };
}

function hasBlockingOverlay(s: UnifiedState): boolean {
  return Boolean(
    s.keyboard ||
    s.pad ||
    s.switchModal ||
    s.reflectModal ||
    s.picker ||
    s.qr ||
    s.control ||
    s.numbers ||
    s.wbShift.open ||
    s.fullCurve ||
    s.inside,
  );
}

function toCameraKey(k: KeyCode): CameraKey | null {
  switch (k) {
    case 'up':
    case 'down':
    case 'left':
    case 'right':
    case 'ok':
    case 'back':
    case 'q':
    case 'fn':
    case 'play':
      return k;
    case 'rl':
      return 'dial-';
    case 'rr':
      return 'dial+';
    default:
      return null;
  }
}

export function dispatchEditorKey(
  s: UnifiedState,
  k: KeyCode,
  aux: EditorAuxState,
): EditorDispatchResult {
  // Unsaved-changes or Q-hold Look Actions modal
  if (aux.exitPrompt) {
    const opts = activePromptOptions(s, aux.exitPrompt);
    const cur = aux.exitPrompt.focus;
    if (k === 'up' || k === 'rl') {
      return {
        state: s,
        aux: { ...aux, exitPrompt: { ...aux.exitPrompt, focus: Math.max(0, cur - 1) } },
      };
    }
    if (k === 'down' || k === 'rr') {
      return {
        state: s,
        aux: {
          ...aux,
          exitPrompt: { ...aux.exitPrompt, focus: Math.min(opts.length - 1, cur + 1) },
        },
      };
    }
    if (k === 'back' || k === 'q') {
      return { state: s, aux: { ...aux, exitPrompt: null } };
    }
    if (k === 'ok') {
      const chosen = opts[cur]?.id ?? 'cancel';
      if (chosen === 'cancel') return { state: s, aux: { ...aux, exitPrompt: null } };
      return { state: s, aux: { ...aux, exitPrompt: null }, exitAction: chosen };
    }
    return { state: s, aux };
  }

  // Hold Q: open Look Actions quick menu inside the editor (fork, save to slot, batch apply, revert)
  if (k === 'qLong' && !hasBlockingOverlay(s)) {
    return {
      state: s,
      aux: { ...aux, panelHidden: false, exitPrompt: { focus: 0, kind: 'quick' } },
    };
  }

  // Full-screen photo peek: AE-L toggles; BACK reveals panel
  if (k === 'ael' && !hasBlockingOverlay(s)) {
    return { state: s, aux: { ...aux, panelHidden: !aux.panelHidden } };
  }
  if (aux.panelHidden && k === 'back') {
    return { state: s, aux: { ...aux, panelHidden: false } };
  }

  // PLAY and Q both return cleanly to Playback in embedded mode (symmetric with Q opening the editor)
  if ((k === 'play' || k === 'q') && !hasBlockingOverlay(s)) {
    return requestEditorExit(s, aux);
  }

  // Rear push: cycle preview zoom 1x -> 2x -> 4x -> 1x (outside typing/modals)
  if (k === 'rp' && !s.keyboard && !s.pad && !s.qr && !s.control) {
    const nextZoom = aux.previewZoom < 1.9 ? 2 : aux.previewZoom < 3.9 ? 4 : 1;
    return {
      state: s,
      aux: {
        ...aux,
        previewZoom: nextZoom,
        previewPan: nextZoom <= 1 ? [0.5, 0.5] : aux.previewPan,
      },
    };
  }

  // AF-L: toggle A|B Split Compare (matching Playback's Compare button!)
  if (k === 'afl' && !hasBlockingOverlay(s)) {
    if (s.compare) {
      return { state: { ...s, compare: null }, aux };
    }
    // When nothing is edited yet (on AS SHOT), compare against a contrasting base film
    // so the split immediately shows a live difference; once edited (V1+), compare against AS SHOT.
    const edited = s.versioned ? (s.activeVersion ?? 0) > 0 : isRecipeDirty(s) || isFilmDirty(s);
    const defaultB: 'opened' | number = edited ? 'opened' : s.filmId === 'provia' ? 1 : 0;
    return {
      state: { ...s, compare: { b: defaultB, split: SPLIT } },
      aux,
    };
  }

  // Front dial: context-smart secondary dial!
  if ((k === 'fl' || k === 'fr') && !hasBlockingOverlay(s)) {
    const step = k === 'fr' ? 1 : -1;
    if (s.cropAdjust) return { state: turnFrontDialOnCrop(s, step), aux };
    // 1) In A|B compare -> cycle Compare B source (SAVED + base films)
    if (s.compare) {
      const total = BASES.length + 1;
      const curIdx = s.compare.b === 'opened' ? 0 : s.compare.b + 1;
      const nextIdx = (curIdx + step + total) % total;
      return {
        state: {
          ...s,
          compare: { ...s.compare, b: nextIdx === 0 ? 'opened' : nextIdx - 1 },
        },
        aux,
      };
    }
    // 2) In RAW mode with multiple frames -> switch RAW frame cleanly
    const raws = stateRaws(s);
    if (s.mode === 'raw' && raws.length > 1) {
      const nextCrop = ((s.crop - 1 + step + raws.length) % raws.length) + 1;
      return { state: switchRawFrame(s, nextCrop), aux };
    }
    // 3) Otherwise -> jump between sections
    const ids = visibleRailIds(s);
    const curSec = sectionOfFocus(s.focus);
    const at = Math.max(0, ids.indexOf(curSec));
    const nextId = ids[(at + step + ids.length) % ids.length];
    const entered = enterSection(s, nextId);
    return { state: { ...entered, scrollTo: nextId }, aux };
  }

  // BACK from rail (when no overlay is open) exits back to Playback (with unsaved check)
  if (k === 'back' && !hasBlockingOverlay(s) && s.focus.kind === 'rail') {
    return requestEditorExit(s, aux);
  }

  // D-pad / rear-dial switching on the Photo Looks strip inside VERSIONS & RAW
  if (
    s.versioned &&
    !hasBlockingOverlay(s) &&
    s.focus.kind === 'raw' &&
    s.focus.item === 'version'
  ) {
    const count = s.versions?.length ?? 1;
    if (k === 'left' || k === 'right' || k === 'rl' || k === 'rr') {
      const step = k === 'right' || k === 'rr' ? 1 : -1;
      const cur = s.activeVersion ?? 0;
      const nextIdx = Math.max(0, Math.min(count - 1, cur + step));
      return { state: selectVersion(s, nextIdx), aux };
    }
    if (k === 'ok') {
      return { state: forkNewVersion(s), aux };
    }
  }

  // Detect CREATE JPEG / CREATE ALL / CREATE PICKED triggered via OK
  const triggeringCreate =
    k === 'ok' && !hasBlockingOverlay(s) && s.focus.kind === 'raw' && s.focus.item === 'create';
  const triggeringCreateAll =
    k === 'ok' && !hasBlockingOverlay(s) && s.focus.kind === 'raw' && s.focus.item === 'createAll';
  const triggeringCreatePicked =
    k === 'ok' &&
    !hasBlockingOverlay(s) &&
    s.focus.kind === 'raw' &&
    s.focus.item === 'createPicked';

  const triggeringNewVersion =
    k === 'ok' && !hasBlockingOverlay(s) && s.focus.kind === 'raw' && s.focus.item === 'newVersion';

  const ck = toCameraKey(k);
  if (!ck) return { state: s, aux };

  let next = triggeringNewVersion ? forkNewVersion(s) : press(s, ck);
  if (next.versioned) {
    next = syncVersionAfterEdit(s, next);
  } else if (next.recipe !== s.recipe || next.film !== s.film || next.filmId !== s.filmId) {
    next = { ...next, created: 0, createdAll: false };
  }

  // Detect slot sync (MOVE TO or SAVE on a C1-C7 slot)
  let syncedSlot: { slot: CustomSlot; recipeName: string } | undefined;
  if (next.savedSlot) {
    syncedSlot = { slot: next.savedSlot, recipeName: titleCaseRecipe(next.recipeName) };
    next = { ...next, savedSlot: undefined };
  }
  const isCustomSlot = (val: string): val is CustomSlot =>
    (CUSTOM_SLOTS as readonly string[]).includes(val);
  if (
    !next.versioned &&
    (next.slot !== s.slot ||
      next.savedRecipe !== s.savedRecipe ||
      next.recipeName !== s.recipeName) &&
    isCustomSlot(next.slot)
  ) {
    syncedSlot = { slot: next.slot, recipeName: titleCaseRecipe(next.recipeName) };
  }

  let createBatch: { frames: RawFrame[]; label: string } | undefined;
  if (triggeringCreateAll) {
    createBatch = { frames: stateRaws(next), label: 'ALL' };
  } else if (triggeringCreatePicked) {
    createBatch = { frames: stateRaws(next).filter((r) => r.picked), label: 'PICKED' };
  }

  return {
    state: next,
    aux,
    createJpegFrame: triggeringCreate ? activeRawFrame(next) : undefined,
    createBatch,
    syncedSlot,
  };
}

export function editorHints(s: UnifiedState, aux: EditorAuxState): HintMap {
  if (aux.exitPrompt) {
    return { ud: 'Choice', ok: 'Confirm', disp: 'Cancel', rd: 'Choice' };
  }
  if (s.keyboard) {
    return {
      lr: 'Key',
      ud: 'Row',
      ok: 'Type',
      disp: 'Cancel',
      rd: 'Cursor',
    };
  }
  if (s.pad) {
    return { lr: 'Key', ud: 'Row', ok: 'Enter', disp: 'Cancel' };
  }
  if (s.qr) {
    return { ok: 'Close', disp: 'Close' };
  }
  if (s.cropAdjust && s.shotCrop) {
    const free = isFree(s.shotCrop);
    return s.cropAdjust === 'size'
      ? { lr: 'Width', ud: 'Height', ok: 'Move', disp: 'Done' }
      : {
          lr: 'Move',
          ud: 'Move',
          ok: 'Resize',
          disp: 'Done',
          rd: free ? 'Width' : 'Size',
          fd: free ? 'Height' : 'Angle',
        };
  }
  if (s.switchModal || s.reflectModal) {
    return { ud: 'Choice', ok: 'Confirm', disp: 'Cancel' };
  }
  if (s.picker) {
    return { ud: 'Choice', ok: 'Select', disp: 'Cancel', rd: 'Choice' };
  }
  if (s.wbShift.open) {
    return { lr: 'Red / Cyan', ud: 'Blue / Amber', ok: 'Done', disp: 'Cancel' };
  }
  if (s.control) {
    return { ud: 'Setting', ok: 'Change', disp: 'Close' };
  }
  if (s.numbers) {
    return { lr: 'Cell', ud: 'Row', ok: 'Edit value', disp: 'Close', rd: 'Adjust' };
  }
  if (s.inside) {
    if (s.focus.kind === 'film-curve') {
      return {
        lr: 'Select knot',
        ud: 'Raise / lower',
        ok: s.fullCurve ? 'Sidebar' : 'Full screen',
        disp: s.fullCurve ? 'Sidebar' : 'Done',
        rd: 'Curve tilt',
        afl: s.compare ? 'Exit A|B' : 'A|B compare',
      };
    }
    return {
      lr: 'Select band',
      ud: 'Saturation',
      ok: 'Done',
      disp: 'Done',
      afl: s.compare ? 'Exit A|B' : 'A|B compare',
    };
  }
  const qExitLabel = isEditorUnsaved(s) ? 'Save / Exit' : 'Playback / hold';
  if (aux.panelHidden) {
    return {
      disp: 'Show panel',
      ael: 'Show panel',
      rp: aux.previewZoom > 1 ? `Zoom ${formatPreviewZoom(aux.previewZoom)}×` : 'Zoom 2×',
      q: qExitLabel,
      afl: s.compare ? 'Exit A|B' : 'A|B compare',
    };
  }

  const raws = stateRaws(s);
  const f = s.focus;
  const frontLabel = s.compare
    ? 'Swap B variant'
    : s.mode === 'raw' && raws.length > 1
      ? 'RAW frame'
      : 'Jump section';
  const fnLabel =
    f.kind === 'setting' && f.id === 'wb'
      ? 'WB shift'
      : isInFilmArea(f) || s.filmOnly
        ? s.filmOnly
          ? 'Show recipe'
          : 'Film only'
        : '';

  if (f.kind === 'rail') {
    return {
      lr: '▶ Enter section',
      ud: 'Section',
      ok: 'Enter section',
      disp: isEditorUnsaved(s) ? 'Save / Exit' : 'Back to Playback',
      rd: 'Section',
      rp: aux.previewZoom > 1 ? `Zoom ${formatPreviewZoom(aux.previewZoom)}×` : 'Zoom 2×',
      fd: frontLabel,
      q: qExitLabel,
      fn: fnLabel,
      ael: 'Peek photo',
      afl: s.compare ? 'Exit A|B' : 'A|B compare',
    };
  }

  const okAction =
    f.kind === 'header'
      ? s.collapsed[f.section]
        ? 'Expand'
        : 'Collapse'
      : f.kind === 'film-tiles'
        ? s.collapsed.film
          ? 'Film tools'
          : 'Close tools'
        : f.kind === 'raw' && f.item === 'version'
          ? 'New variant'
          : f.kind === 'raw' && f.item === 'create'
            ? 'Create JPEG'
            : f.kind === 'raw' && f.item === 'newVersion'
              ? 'New variant'
              : f.kind === 'raw' && f.item === 'createAll'
                ? `Apply all ${raws.length}`
                : f.kind === 'raw' && f.item === 'createPicked'
                  ? 'Apply picked'
                  : f.kind === 'film-curve' || f.kind === 'film-luma'
                    ? 'Edit graph'
                    : f.kind === 'setting'
                      ? RECIPE_SETTINGS.find((r) => r.id === f.id)?.kind === 'choice'
                        ? 'Open list'
                        : ''
                      : 'Select';

  return {
    lr:
      f.kind === 'raw' && f.item === 'version'
        ? 'Switch variant'
        : f.kind === 'recipe' || f.kind === 'film-action' || f.kind === 'raw'
          ? 'Column'
          : 'Adjust',
    ud: 'Row',
    ok: okAction,
    disp: 'Rail / Exit',
    rd: f.kind === 'raw' && f.item === 'version' ? 'Switch variant' : 'Dial value',
    rp: aux.previewZoom > 1 ? `Zoom ${aux.previewZoom}×` : 'Zoom 2×',
    fd: frontLabel,
    q: qExitLabel,
    fn: fnLabel,
    ael: 'Peek photo',
    afl: s.compare ? 'Exit A|B' : 'A|B compare',
  };
}

export function editorFilmSim(s: UnifiedState): FilmSim {
  const id = activeFilmEntry(s).id;
  if (id === 'provia') return 'PROVIA';
  if (id === 'velvia') return 'VELVIA';
  if (id === 'acros' || id === 'mono') return 'ACROS';
  return 'CLASSIC CHROME';
}

export function titleCaseRecipe(name: string): string {
  const trimmed = name.trim();
  if (!trimmed) return 'Custom Look';
  if (trimmed !== trimmed.toUpperCase()) return trimmed;
  return trimmed.toLowerCase().replace(/\b([a-z])/g, (m) => m.toUpperCase());
}

export function summarizeDevelopedRecipe(s: UnifiedState): Record<string, string> {
  const val = (id: string) => {
    const spec = RECIPE_SETTINGS.find((r) => r.id === id);
    return spec ? settingValueName(spec, s.recipe) : '0';
  };
  const shiftR = s.recipe.shiftR;
  const shiftB = s.recipe.shiftB;
  const wbShift = shiftR === 0 && shiftB === 0 ? '0' : `R${fmtStep(shiftR)} B${fmtStep(shiftB)}`;
  return {
    FILM: activeFilmEntry(s).short.toUpperCase(),
    GRAIN: val('grain'),
    DR: val('dr'),
    WB: val('wb').split(' ')[0] ?? 'AUTO',
    'WB SHIFT': wbShift,
    COLOR: val('color'),
    HIGHLIGHT: val('highlight'),
    SHADOW: val('shadow'),
    SHARP: val('sharp'),
    NR: val('nr'),
    'CHROME FX': val('chrome'),
    CLARITY: val('clarity'),
  };
}
