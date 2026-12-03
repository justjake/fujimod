import { createSignal, For, onSettled, Show } from 'solid-js';
import { getRequestEvent } from '@solidjs/web';
import { Confirmation } from '../../design/confirmation';
import {
  SPLIT,
  activeRawFrame,
  stateRaws,
  switchRawFrame,
  type RawFrame,
  type SavedRecipe,
  type UnifiedState,
} from './editor/model';
import { isFullFrame } from './editor/crop';
import { developFrameToDataUrl } from './editor/picture';
import { UnifiedEditor } from './editor/unified-editor';
import {
  DEFAULT_EDITOR_AUX,
  activePromptOptions,
  buildEditorStateFromPlayback,
  buildLiveEditorState,
  dispatchEditorKey,
  editorFilmSim,
  editorHints,
  forkNewVersion,
  formatPreviewZoom,
  requestEditorExit,
  selectVersion,
  summarizeDevelopedRecipe,
  syncVersionAfterEdit,
  titleCaseRecipe,
  toPhotoEditVersions,
  uniqueLookLabel,
  appendNumberedVersion,
  type EditorAuxState,
  type ExitPromptAction,
} from './editor-bridge';
import { PlaybackEngine } from './engine';
import { followTour, hintSlotKey, TOUR_STEPS, type TourStepId } from './tour';
import {
  CUSTOM_SLOTS,
  HINT_SLOTS,
  type CustomSlot,
  type GridHeadsMode,
  type GridSpacing,
  type GroupEditMode,
  type HintSlotId,
  type HistOverlayMode,
  type HudStyleMode,
  type KeyCode,
  type LayoutMode,
  type OpenEditorRequest,
  type OrderMode,
  type Photo,
  type ScreenSizeMode,
  type ThemeMode,
  type ThumbAspect,
  type ThumbInfoMode,
  type UiSnapshot,
} from './types';
import './playback.css';
import './editor-theme.css';

const LCD_W_IN = (3 * 3) / Math.sqrt(13); // 3.0" 3:2 LCD = 2.496" (63.4 mm) wide
const PPI_STORAGE_KEY = 'fujimod-playback-ppi';

function readStoredPpi(): number {
  if (typeof window === 'undefined') return 96;
  try {
    const saved = Number(window.localStorage.getItem(PPI_STORAGE_KEY));
    if (saved >= 70 && saved <= 190) return Math.round(saved);
  } catch {
    /* ignore storage errors */
  }
  return 96;
}

function writeStoredPpi(ppi: number | null): void {
  if (typeof window === 'undefined') return;
  try {
    if (ppi === null) window.localStorage.removeItem(PPI_STORAGE_KEY);
    else window.localStorage.setItem(PPI_STORAGE_KEY, String(ppi));
  } catch {
    /* ignore storage errors */
  }
}

const LAYOUT_OPTIONS: readonly { readonly v: LayoutMode; readonly label: string }[] = [
  { v: 'tabs', label: 'Top tabs' },
  { v: 'rail', label: 'Side rail' },
  { v: 'film', label: 'Filmstrip' },
];

const THEME_OPTIONS: readonly { readonly v: ThemeMode; readonly label: string }[] = [
  { v: 'fuji', label: 'Fuji dark' },
  { v: 'default', label: 'Focal' },
  { v: 'glass', label: 'Glass' },
];

const HUD_OPTIONS: readonly { readonly v: HudStyleMode; readonly label: string }[] = [
  { v: 'soft', label: 'Soft shadow' },
  { v: 'outline', label: 'Crisp outline' },
  { v: 'pills', label: 'Tight pills' },
  { v: 'scrim', label: 'Gradient scrim' },
];

const HIST_OVERLAY_OPTIONS: readonly { readonly v: HistOverlayMode; readonly label: string }[] = [
  { v: 'combined', label: 'Combined RGB' },
  { v: 'channels', label: 'Individual Y/R/G/B' },
];

const GROUP_EDIT_OPTIONS: readonly { readonly v: GroupEditMode; readonly label: string }[] = [
  { v: 'ingroup', label: 'Add to group' },
  { v: 'promote', label: 'Promote to gallery' },
  { v: 'inplace', label: 'In-place' },
];

const SIZE_OPTIONS: readonly { readonly v: ScreenSizeMode; readonly label: string }[] = [
  { v: 'fit', label: 'Fit' },
  { v: 'native', label: '1:1 (720×480)' },
  { v: 'actual', label: 'Actual 3.0″' },
];

const STEPPED_OPTIONS: readonly { readonly v: 'slider' | 'tape'; readonly label: string }[] = [
  { v: 'slider', label: 'Sliders' },
  { v: 'tape', label: 'Tape dials' },
];

const COLS_OPTIONS: readonly { readonly v: number; readonly label: string }[] = [
  { v: 3, label: '3 per row' },
  { v: 4, label: '4 per row' },
  { v: 6, label: '6 per row' },
];

const THUMB_OPTIONS: readonly { readonly v: ThumbAspect; readonly label: string }[] = [
  { v: '3:2', label: '3:2' },
  { v: '1:1', label: 'Square' },
];

const SPACING_OPTIONS: readonly { readonly v: GridSpacing; readonly label: string }[] = [
  { v: 'WIDE', label: 'Wide' },
  { v: 'TIGHT', label: 'Tight' },
  { v: 'NONE', label: 'None' },
];

const INFO_OPTIONS: readonly { readonly v: ThumbInfoMode; readonly label: string }[] = [
  { v: 'ALL', label: 'All' },
  { v: 'MARKS', label: 'Marks only' },
  { v: 'OFF', label: 'Off' },
];

const HEADS_OPTIONS: readonly { readonly v: GridHeadsMode; readonly label: string }[] = [
  { v: 'SESSION', label: 'By session' },
  { v: 'DAY', label: 'By day' },
  { v: 'OFF', label: 'Off' },
];

const ORDER_OPTIONS: readonly { readonly v: OrderMode; readonly label: string }[] = [
  { v: 'BOTTOM', label: 'Bottom' },
  { v: 'TOP', label: 'Top' },
];

export function PlaybackDemo() {
  let boxEl: HTMLDivElement | undefined;
  let screenEl: HTMLDivElement | undefined;
  let eraseHoldTimer: ReturnType<typeof setTimeout> | undefined;
  let eraseLongFired = false;
  let hintEraseHoldTimer: ReturnType<typeof setTimeout> | undefined;
  let hintEraseLongFired = false;
  let qHoldTimer: ReturnType<typeof setTimeout> | undefined;
  let qLongFired = false;
  let hintQHoldTimer: ReturnType<typeof setTimeout> | undefined;
  let hintQLongFired = false;
  let pulseTimer: ReturnType<typeof setTimeout> | undefined;
  let tourSeqTimers: ReturnType<typeof setTimeout>[] = [];
  let tourCleanup: (() => void) | null = null;
  let tourActive: TourStepId | null = null;

  const [tourOpen, setTourOpen] = createSignal(true);
  const [tourIdx, setTourIdx] = createSignal(0);
  const [tourPlaying, setTourPlaying] = createSignal(false);
  const [tourCaption, setTourCaption] = createSignal<string | null>(null);
  const [doneIds, setDoneIds] = createSignal<readonly TourStepId[]>([]);
  const [pulsedKey, setPulsedKey] = createSignal<KeyCode | null>(null);

  const [editorState, setEditorState] = createSignal<UnifiedState | null>(null);
  const [editorAux, setEditorAux] = createSignal<EditorAuxState>({ ...DEFAULT_EDITOR_AUX });
  const [editorToast, setEditorToast] = createSignal<string | null>(null);
  const [editorStepped, setEditorStepped] = createSignal<'slider' | 'tape'>('slider');
  let editorSourcePhotos: Photo[] = [];
  let editorToastTimer: ReturnType<typeof setTimeout> | undefined;
  let customSlotRecipes: Partial<Record<CustomSlot, SavedRecipe>> = {};
  let latestEditor: UnifiedState | null = null;
  let latestAux: EditorAuxState = { ...DEFAULT_EDITOR_AUX };

  const flashEditorToast = (msg: string, ms = 2200) => {
    setEditorToast(msg);
    if (editorToastTimer) clearTimeout(editorToastTimer);
    editorToastTimer = setTimeout(() => {
      editorToastTimer = undefined;
      setEditorToast(null);
    }, ms);
  };

  const setEditorSync = (ed: UnifiedState | null, aux?: EditorAuxState) => {
    latestEditor = ed;
    if (aux) {
      latestAux = aux;
      setEditorAux(aux);
    }
    setEditorState(ed);
  };

  const stopTourPlayback = () => {
    for (const timer of tourSeqTimers) clearTimeout(timer);
    tourSeqTimers = [];
    if (tourCleanup) {
      const fn = tourCleanup;
      tourCleanup = null;
      fn();
    }
    setTourPlaying(false);
    setTourCaption(null);
  };

  const buildCombinedSnapshot = (
    base: UiSnapshot,
    ed: UnifiedState | null,
    aux: EditorAuxState,
  ): UiSnapshot => {
    if (!ed) {
      return {
        ...base,
        editorOpen: false,
        editorMode: null,
        editorCompare: false,
        editorFilmExpanded: false,
        editorCropped: false,
        editorCreated: false,
      };
    }
    return {
      ...base,
      hints: editorHints(ed, aux),
      editorOpen: true,
      editorMode: ed.mode,
      editorCompare: Boolean(ed.compare),
      editorFilmExpanded: !ed.collapsed.film,
      editorCropped: Boolean(ed.shotCrop && !isFullFrame(ed.shotCrop)),
      editorCreated: ed.created > 0,
    };
  };

  const syncTourProgress = (prevSnap: UiSnapshot, next: UiSnapshot) => {
    const prev = doneIds();
    const newlyDone: TourStepId[] = [];
    for (const step of TOUR_STEPS) {
      if (!prev.includes(step.id) && step.done(next)) {
        newlyDone.push(step.id);
      }
    }
    const done = newlyDone.length ? [...prev, ...newlyDone] : prev;
    if (newlyDone.length) setDoneIds(done);
    // A "Show me" run drives the keys itself; the bar stays on its step.
    if (tourPlaying()) return;
    const followed = followTour(prevSnap, next, { idx: tourIdx(), active: tourActive }, done);
    tourActive = followed.active;
    if (followed.idx !== tourIdx()) setTourIdx(followed.idx);
  };

  const openEditorFromRequest = (req: OpenEditorRequest) => {
    const prevCombined = snap();
    editorSourcePhotos = req.photos;
    const nextEd = buildEditorStateFromPlayback(
      req,
      engine.liveSlots,
      engine.photos,
      customSlotRecipes,
    );
    const nextAux: EditorAuxState = { ...DEFAULT_EDITOR_AUX };
    setEditorSync(nextEd, nextAux);
    const combined = buildCombinedSnapshot(engine.snapshot(), nextEd, nextAux);
    setSnap(combined);
    syncTourProgress(prevCombined, combined);
  };

  const openLiveEditor = () => {
    const prevCombined = snap();
    const curPhoto = engine.st.photo;
    editorSourcePhotos = curPhoto ? [curPhoto] : [];
    const nextEd = buildLiveEditorState(engine.liveSlots, curPhoto, customSlotRecipes);
    const nextAux: EditorAuxState = { ...DEFAULT_EDITOR_AUX };
    setEditorSync(nextEd, nextAux);
    const combined = buildCombinedSnapshot(engine.snapshot(), nextEd, nextAux);
    setSnap(combined);
    syncTourProgress(prevCombined, combined);
  };

  /** Saves every frame whose variants changed, each with its own variants. */
  const flushVersionOnExit = (ed: UnifiedState) => {
    if (!ed.versioned || !ed.versionDirty) return;
    if (!ed.rawFrames) return flushFrame(ed);
    ed.rawFrames.forEach((frame, i) => {
      if (frame.edited) flushFrame(switchRawFrame(ed, i + 1));
    });
  };

  const flushFrame = (ed: UnifiedState) => {
    if (!ed.versions?.length) return;
    const frame = activeRawFrame(ed);
    const sourcePhoto =
      editorSourcePhotos.find((p) => p.no === frame.photoNo) ??
      editorSourcePhotos[Math.max(0, ed.crop - 1)] ??
      engine.st.photo;
    if (!sourcePhoto) return;
    const activeIdx = Math.max(0, Math.min(ed.versions.length - 1, ed.activeVersion ?? 0));
    const versions = toPhotoEditVersions(ed.versions, sourcePhoto.versions);
    const recipeName = titleCaseRecipe(ed.recipeName);
    const film = editorFilmSim(ed);
    const summary = summarizeDevelopedRecipe(ed);
    const slot = ed.slot;

    if (activeIdx === 0) {
      engine.applyPhotoVersion(sourcePhoto, {
        versions,
        activeVersion: 0,
        recipeName,
        film,
        slot,
        summary,
      });
      return;
    }

    // Persist version metadata synchronously (instant badge, instant re-open, zero race),
    // then drop in the rendered 720x480 JPEG silently as soon as the canvas pass completes.
    const saved = engine.applyPhotoVersion(sourcePhoto, {
      versions,
      activeVersion: activeIdx,
      recipeName,
      film,
      slot,
      summary,
    });
    void developFrameToDataUrl(ed.film, ed.recipe, ed.filmOnly, ed.crop, frame).then((dataUrl) => {
      engine.applyPhotoVersion(saved ?? sourcePhoto, {
        versions,
        activeVersion: activeIdx,
        dataUrl,
        recipeName,
        film,
        slot,
        summary,
        silent: true,
      });
    });
  };

  const closeEditor = () => {
    const ed = latestEditor;
    if (!ed) return;
    flushVersionOnExit(ed);
    const prevCombined = snap();
    setEditorToast(null);
    const nextAux: EditorAuxState = { ...DEFAULT_EDITOR_AUX };
    setEditorSync(null, nextAux);
    const combined = buildCombinedSnapshot(engine.snapshot(), null, nextAux);
    setSnap(combined);
    syncTourProgress(prevCombined, combined);
  };

  const runExitAction = (ed: UnifiedState, action: ExitPromptAction, stayInEditor = false) => {
    const clearPromptAux: EditorAuxState = { ...latestAux, exitPrompt: null };
    if (action === 'cancel') {
      setEditorSync(ed, clearPromptAux);
      setSnap(buildCombinedSnapshot(engine.snapshot(), ed, clearPromptAux));
      return;
    }
    if (action === 'newLook') {
      const prevLbl = ed.versions?.[ed.activeVersion ?? 0]?.label ?? 'ORIG';
      const nextEd = forkNewVersion(ed);
      const nextLbl = nextEd.versions?.[nextEd.activeVersion ?? 0]?.label ?? 'VARIANT';
      setEditorSync(nextEd, clearPromptAux);
      setSnap(buildCombinedSnapshot(engine.snapshot(), nextEd, clearPromptAux));
      flashEditorToast(`NEW VARIANT · ${nextLbl} (FROM ${prevLbl})`, 1800);
      return;
    }
    if (action === 'revertOrig') {
      const nextEd = selectVersion(ed, 0);
      setEditorSync(nextEd, clearPromptAux);
      setSnap(buildCombinedSnapshot(engine.snapshot(), nextEd, clearPromptAux));
      flashEditorToast('REVERTED TO ORIGINAL', 1600);
      return;
    }
    if (action === 'create') {
      handleCreateJpeg(ed, activeRawFrame(ed));
      if (!stayInEditor) closeEditor();
      else {
        setEditorSync(ed, clearPromptAux);
        setSnap(buildCombinedSnapshot(engine.snapshot(), ed, clearPromptAux));
      }
      return;
    }
    if (action === 'createAll') {
      handleCreateBatch(ed, stateRaws(ed), 'ALL');
      if (!stayInEditor) closeEditor();
      else {
        setEditorSync(ed, clearPromptAux);
        setSnap(buildCombinedSnapshot(engine.snapshot(), ed, clearPromptAux));
      }
      return;
    }
    if (action === 'createPicked') {
      handleCreateBatch(
        ed,
        stateRaws(ed).filter((r) => r.picked),
        'PICKED',
      );
      if (!stayInEditor) closeEditor();
      else {
        setEditorSync(ed, clearPromptAux);
        setSnap(buildCombinedSnapshot(engine.snapshot(), ed, clearPromptAux));
      }
      return;
    }
    if (action === 'save') {
      const isCustomSlot = (val: string): val is CustomSlot =>
        (CUSTOM_SLOTS as readonly string[]).includes(val);
      if (isCustomSlot(ed.slot)) {
        rememberSlotRecipe(ed, ed.slot);
      }
      if (!stayInEditor) closeEditor();
      else {
        setEditorSync(ed, clearPromptAux);
        setSnap(buildCombinedSnapshot(engine.snapshot(), ed, clearPromptAux));
      }
      return;
    }
    closeEditor();
  };

  const requestExitEditor = () => {
    const ed = latestEditor;
    if (!ed) return;
    const res = requestEditorExit(ed, latestAux);
    if (res.exit) {
      closeEditor();
      return;
    }
    setEditorSync(res.state, res.aux);
    setSnap(buildCombinedSnapshot(engine.snapshot(), res.state, res.aux));
  };

  const rememberSlotRecipe = (ed: UnifiedState, slot: CustomSlot) => {
    customSlotRecipes[slot] = {
      slot,
      name: ed.recipeName,
      author: ed.recipeAuthor,
      filmId: ed.filmId,
      recipe: { ...ed.recipe },
    };
    const label = titleCaseRecipe(ed.recipeName);
    engine.syncSlot(slot, label);
    flashEditorToast(`${slot} SAVED · ${label.toUpperCase()}`);
  };

  const handleCreateJpeg = (ed: UnifiedState, frame: RawFrame) => {
    const sourcePhoto =
      editorSourcePhotos.find((p) => p.no === frame.photoNo) ??
      editorSourcePhotos[Math.max(0, ed.crop - 1)] ??
      engine.st.photo;
    const recipeName = titleCaseRecipe(ed.recipeName);
    const film = editorFilmSim(ed);
    const summary = summarizeDevelopedRecipe(ed);
    const slot = ed.slot;
    void developFrameToDataUrl(ed.film, ed.recipe, ed.filmOnly, ed.crop, frame).then((dataUrl) => {
      const created = engine.addDevelopedPhoto(sourcePhoto, {
        dataUrl,
        recipeName,
        film,
        slot,
        summary,
      });
      flashEditorToast(`CREATED DSCF${String(created.no).padStart(4, '0')}.JPG · ADDED TO CARD`);
    });
  };

  const handleCreateBatch = (ed: UnifiedState, frames: RawFrame[], label: string) => {
    if (!frames.length) return;
    const recipeName = titleCaseRecipe(ed.recipeName);
    const film = editorFilmSim(ed);
    const summary = summarizeDevelopedRecipe(ed);
    const slot = ed.slot;
    flashEditorToast(
      `APPLYING VARIANT TO ${frames.length} ${label === 'PICKED' ? 'PICKED ' : ''}FRAMES…`,
      1800,
    );
    void (async () => {
      let count = 0;
      for (let i = 0; i < frames.length; i++) {
        const frame = frames[i];
        const sourcePhoto =
          editorSourcePhotos.find((p) => p.no === frame.photoNo) ??
          editorSourcePhotos[i] ??
          engine.st.photo;
        const dataUrl = await developFrameToDataUrl(ed.film, ed.recipe, ed.filmOnly, i + 1, frame);
        if (ed.versioned && sourcePhoto) {
          const baseVers = toPhotoEditVersions(
            frame.versions ?? ed.versions ?? [],
            sourcePhoto.versions,
          );
          const nextNum =
            baseVers.reduce((m, v) => {
              const hit = /^edit-(\d+)$/i.exec(v.id);
              return hit ? Math.max(m, Number(hit[1])) : m;
            }, 0) + 1;
          const activeIdx =
            (frame.activeVersion ?? 0) > 0 && (frame.activeVersion ?? 0) < baseVers.length
              ? (frame.activeVersion as number)
              : baseVers.length;
          const lbl = uniqueLookLabel(
            ed.filmId,
            baseVers,
            ed.films,
            activeIdx < baseVers.length ? activeIdx : -1,
          );
          const nextVer = {
            id: activeIdx < baseVers.length ? baseVers[activeIdx].id : `edit-${nextNum}`,
            label: lbl,
            filmId: ed.filmId,
            film: ed.film,
            recipeName: ed.recipeName,
            slot: ed.slot,
            recipe: { ...ed.recipe },
            filmOnly: ed.filmOnly,
            crop: ed.shotCrop,
            developedUrl: dataUrl,
            summary,
          };
          const updatedVers =
            activeIdx < baseVers.length
              ? baseVers.map((v, k) => (k === activeIdx ? nextVer : v))
              : appendNumberedVersion(baseVers, nextVer);
          engine.applyPhotoVersion(sourcePhoto, {
            versions: updatedVers,
            activeVersion: activeIdx,
            dataUrl,
            recipeName,
            film,
            slot,
            summary,
            silent: true,
          });
        } else {
          engine.addDevelopedPhoto(sourcePhoto, {
            dataUrl,
            recipeName,
            film,
            slot,
            summary,
            select: i === 0,
          });
        }
        count++;
      }
      const tag = label === 'PICKED' ? 'PICKED ' : '';
      flashEditorToast(`APPLIED TO ${count} ${tag}FRAME${count === 1 ? '' : 'S'}`, 2400);
    })();
  };

  const updateEditorState = (nextEd: UnifiedState) => {
    const prevEd = latestEditor;
    const prevCombined = snap();
    let normalized = nextEd;
    if (prevEd) {
      if (normalized.versioned) {
        normalized = syncVersionAfterEdit(prevEd, normalized);
      } else if (
        (nextEd.recipe !== prevEd.recipe ||
          nextEd.film !== prevEd.film ||
          nextEd.filmId !== prevEd.filmId) &&
        nextEd.created === prevEd.created
      ) {
        normalized = { ...nextEd, created: 0, createdAll: false };
      }
    }
    const savedSlot = normalized.savedSlot;
    if (savedSlot) normalized = { ...normalized, savedSlot: undefined };
    setEditorSync(normalized);
    if (savedSlot) rememberSlotRecipe(normalized, savedSlot);
    const isCustomSlot = (val: string): val is CustomSlot =>
      (CUSTOM_SLOTS as readonly string[]).includes(val);
    if (
      prevEd &&
      !normalized.versioned &&
      (normalized.slot !== prevEd.slot ||
        normalized.savedRecipe !== prevEd.savedRecipe ||
        normalized.recipeName !== prevEd.recipeName) &&
      isCustomSlot(normalized.slot)
    ) {
      rememberSlotRecipe(normalized, normalized.slot);
    }
    const combined = buildCombinedSnapshot(engine.snapshot(), normalized, latestAux);
    setSnap(combined);
    syncTourProgress(prevCombined, combined);
  };

  const engine = new PlaybackEngine(
    96,
    (next) => {
      const prevSnap = snap();
      const combined = buildCombinedSnapshot(next, latestEditor, latestAux);
      setSnap(combined);
      syncTourProgress(prevSnap, combined);
    },
    {
      onOpenEditor: openEditorFromRequest,
      onKeyIntercept: (k) => {
        if (!latestEditor) return false;
        pressKey(k, true);
        return true;
      },
    },
  );

  // Apply optional URL deep-link params during setup so SSR and client initial state match cleanly
  const initUrl =
    getRequestEvent()?.request.url ??
    (typeof window !== 'undefined' ? window.location.href : undefined);
  if (initUrl) {
    try {
      const params = new URL(initUrl).searchParams;
      const qTheme = params.get('theme');
      if (qTheme === 'fuji' || qTheme === 'glass') engine.OPT.theme = qTheme;
      else if (qTheme === 'focal' || qTheme === 'default') engine.OPT.theme = 'default';
      const qScene = params.get('scene');
      if (qScene) {
        const match = engine.photos.find(
          (p) => !p.erased && String(p.img ?? '').startsWith(qScene),
        );
        if (match) engine.st.photo = match;
      }
      if (params.get('hist') === '1') {
        engine.st.histOverlay = true;
      }
      if (params.get('histmode') === 'channels') {
        engine.OPT.histOverlayMode = 'channels';
      }
      const qEditMode = params.get('editmode');
      if (qEditMode === 'promote' || qEditMode === 'ingroup' || qEditMode === 'inplace') {
        engine.OPT.groupEditMode = qEditMode;
      }
      const qEditor = params.get('editor');
      if (qEditor === '1' || qEditor === 'raw' || qEditor === 'live') {
        const p = engine.st.photo;
        let initEd: UnifiedState;
        if (qEditor === 'live' || !p || p.type === 'movie') {
          editorSourcePhotos = p ? [p] : [];
          initEd = buildLiveEditorState(engine.liveSlots, p);
        } else {
          const g = p.group && engine.S.grouped && !p.group.ungrouped ? p.group : null;
          const raws = g ? g.frames.filter((f) => !f.erased && f.raw) : p.raw ? [p] : [];
          editorSourcePhotos = raws.length ? raws : [p];
          const activeIdx = Math.max(0, editorSourcePhotos.indexOf(p));
          initEd = buildEditorStateFromPlayback(
            { photos: editorSourcePhotos, activeIndex: activeIdx, group: g },
            engine.liveSlots,
            engine.photos,
          );
        }
        if (params.get('compare') === '1') {
          initEd = { ...initEd, compare: { b: initEd.filmId === 'provia' ? 1 : 0, split: SPLIT } };
        }
        if (params.get('film') === '1') {
          initEd = {
            ...initEd,
            collapsed: { ...initEd.collapsed, film: false },
            focus: { kind: 'film-curve' },
            scrollTo: 'film',
          };
        }
        if (params.get('v1') === '1' && initEd.versioned) {
          initEd = syncVersionAfterEdit(initEd, {
            ...initEd,
            recipe: {
              ...initEd.recipe,
              highlight: Math.max(0, (initEd.recipe.highlight ?? 4) - 2),
            },
          });
        }
        if (params.get('raw') === '1') {
          initEd = {
            ...initEd,
            collapsed: { ...initEd.collapsed, raw: false },
            focus: { kind: 'raw', item: initEd.versioned ? 'version' : 'strip' },
          };
        }
        latestEditor = initEd;
        setEditorState(initEd);
        const devIdx = TOUR_STEPS.findIndex((s) => s.id === 'develop');
        if (devIdx >= 0) setTourIdx(devIdx);
      }
    } catch {
      /* ignore malformed URLs */
    }
  }

  const [snap, setSnap] = createSignal<UiSnapshot>(
    buildCombinedSnapshot(engine.snapshot(), latestEditor, latestAux),
  );
  const [scale, setScale] = createSignal(1);

  const updateScale = () => {
    if (!boxEl) return;
    const width = boxEl.clientWidth;
    if (width > 0) setScale(width / 720);
  };

  const pulseButton = (k: KeyCode) => {
    const visualKey: KeyCode = k === 'eraseLong' ? 'erase' : k === 'qLong' ? 'q' : k;
    setPulsedKey(visualKey);
    if (pulseTimer) clearTimeout(pulseTimer);
    pulseTimer = setTimeout(() => {
      pulseTimer = undefined;
      setPulsedKey(null);
    }, 360);
  };

  onSettled(() => {
    const saved = readStoredPpi();
    if (saved !== engine.OPT.cssPpi) {
      engine.setOption('cssPpi', saved);
    }
    // A component screen cannot be mounted while the page settles.
    let gone = false;
    queueMicrotask(() => {
      if (!gone && screenEl) engine.mount(screenEl);
    });
    updateScale();

    let observer: ResizeObserver | undefined;
    if (boxEl && typeof ResizeObserver !== 'undefined') {
      observer = new ResizeObserver(updateScale);
      observer.observe(boxEl);
    }
    return () => {
      gone = true;
      observer?.disconnect();
      if (eraseHoldTimer) clearTimeout(eraseHoldTimer);
      if (hintEraseHoldTimer) clearTimeout(hintEraseHoldTimer);
      if (qHoldTimer) clearTimeout(qHoldTimer);
      if (hintQHoldTimer) clearTimeout(hintQHoldTimer);
      if (pulseTimer) clearTimeout(pulseTimer);
      if (editorToastTimer) clearTimeout(editorToastTimer);
      stopTourPlayback();
      engine.unmount();
    };
  });

  const screenClass = () => {
    const o = snap().options;
    const classes = ['pb-screen'];
    if (o.theme === 'fuji') classes.push('theme-fuji');
    if (o.theme === 'glass') classes.push('theme-glass');
    if (o.hudStyle !== 'scrim') classes.push('novig');
    if (o.hudStyle === 'soft') classes.push('hud-soft');
    if (o.hudStyle === 'outline') classes.push('hud-outline');
    if (o.hudStyle === 'pills') classes.push('hud-pills');
    return classes.join(' ');
  };

  const editorHostClass = () => {
    const t = snap().options.theme;
    const themeCls = t === 'fuji' ? 'theme-fuji' : t === 'glass' ? 'theme-glass' : 'theme-focal';
    return `fm-screen pb-editor-host ${themeCls}`;
  };

  const actualSize = () => {
    const w = Math.round(LCD_W_IN * snap().options.cssPpi);
    return { w, h: Math.round((w * 2) / 3) };
  };

  const boxWidth = () => {
    const mode = snap().options.screenSize;
    if (mode === 'actual') return `${actualSize().w}px`;
    if (mode === 'native') return '720px';
    return undefined;
  };

  const pressKey = (k: KeyCode, withPulse = false, fromTour = false) => {
    if (!fromTour && tourPlaying()) stopTourPlayback();
    if (withPulse) pulseButton(k);
    const ed = latestEditor;
    if (ed) {
      const prevCombined = snap();
      const res = dispatchEditorKey(ed, k, latestAux);
      if (res.exit) {
        closeEditor();
        return;
      }
      if (res.exitAction) {
        const stayInEditor = latestAux.exitPrompt?.kind === 'quick';
        runExitAction(res.state, res.exitAction, stayInEditor);
        return;
      }
      if (res.aux.previewZoom !== latestAux.previewZoom) {
        flashEditorToast(
          res.aux.previewZoom > 1
            ? `PREVIEW ZOOM ×${formatPreviewZoom(res.aux.previewZoom)}`
            : 'PREVIEW FIT',
          1400,
        );
      }
      setEditorSync(res.state, res.aux);
      if (res.syncedSlot) {
        rememberSlotRecipe(res.state, res.syncedSlot.slot);
      }
      if (res.createJpegFrame) {
        handleCreateJpeg(res.state, res.createJpegFrame);
      }
      if (res.createBatch) {
        handleCreateBatch(res.state, res.createBatch.frames, res.createBatch.label);
      }
      const combined = buildCombinedSnapshot(engine.snapshot(), res.state, res.aux);
      setSnap(combined);
      syncTourProgress(prevCombined, combined);
      return;
    }
    engine.press(k);
  };

  const clearEraseHold = () => {
    if (eraseHoldTimer) {
      clearTimeout(eraseHoldTimer);
      eraseHoldTimer = undefined;
    }
  };

  const clearHintEraseHold = () => {
    if (hintEraseHoldTimer) {
      clearTimeout(hintEraseHoldTimer);
      hintEraseHoldTimer = undefined;
    }
  };

  const clearQHold = () => {
    if (qHoldTimer) {
      clearTimeout(qHoldTimer);
      qHoldTimer = undefined;
    }
  };

  const clearHintQHold = () => {
    if (hintQHoldTimer) {
      clearTimeout(hintQHoldTimer);
      hintQHoldTimer = undefined;
    }
  };

  const blurAnd = (event: MouseEvent, fn: () => void) => {
    if (event.currentTarget instanceof HTMLElement) event.currentTarget.blur();
    fn();
  };

  const currentStep = () => TOUR_STEPS[tourIdx()] ?? TOUR_STEPS[0];
  const allTourDone = () => doneIds().length >= TOUR_STEPS.length;
  const currentStepDone = () => doneIds().includes(currentStep().id);

  const ctlClass = (base: string, k: KeyCode) => {
    const parts = [base];
    if (pulsedKey() === k) parts.push('is-pulsed');
    if (
      tourOpen() &&
      !tourPlaying() &&
      !allTourDone() &&
      currentStep().targets(snap()).includes(k)
    ) {
      parts.push('tour-target');
    }
    return parts.filter(Boolean).join(' ');
  };

  const stepTour = (delta: number) => {
    stopTourPlayback();
    const idx = (tourIdx() + delta + TOUR_STEPS.length) % TOUR_STEPS.length;
    const step = TOUR_STEPS[idx];
    tourActive = step && step.done(snap()) ? step.id : null;
    setTourIdx(idx);
  };

  const runTourDemo = (id: TourStepId) => {
    if (tourPlaying()) {
      stopTourPlayback();
      return;
    }
    stopTourPlayback();
    setTourPlaying(true);

    const TOUR_PACE = 1.5;
    let t = 0;
    const step = (delayMs: number, fn: () => void) => {
      t += Math.round(delayMs * TOUR_PACE);
      const handle = setTimeout(fn, t);
      tourSeqTimers.push(handle);
    };
    const key = (delayMs: number, k: KeyCode, caption?: string) => {
      step(delayMs, () => {
        if (caption) setTourCaption(caption);
        pressKey(k, true, true);
      });
    };
    const finish = (delayMs: number) => {
      step(delayMs, () => {
        tourSeqTimers = [];
        tourCleanup = null;
        setTourPlaying(false);
        setTourCaption(null);
      });
    };

    const startPhoto = engine.st.photo;
    const restoreStart = () => {
      closeEditor();
      engine.focusPhoto(startPhoto);
    };
    const ensureSingle = () => {
      closeEditor();
      if (engine.st.view !== 'single' || engine.st.disp !== 0 || engine.st.inGroup) {
        engine.focusPhoto(engine.st.photo);
      }
    };
    const scrollSteps = (delta: number, caption?: string) => {
      const count = Math.abs(delta);
      if (!count) return;
      const dir: KeyCode = delta > 0 ? 'right' : 'left';
      const perStep = count <= 2 ? 420 : count <= 4 ? 320 : 240;
      for (let i = 0; i < count; i++) {
        key(i === 0 ? 480 : perStep, dir, i === 0 ? caption : undefined);
      }
    };
    const scrollToScene = (prefix: string, caption: string) => {
      ensureSingle();
      const delta = engine.stepsToScene(prefix);
      if (delta === 0) {
        setTourCaption(caption);
      } else if (Math.abs(delta) > 10) {
        setTourCaption(caption);
        engine.focusScene(prefix);
      } else {
        scrollSteps(delta, caption);
      }
    };
    const scrollBackHome = (delayMs: number) => {
      step(delayMs, () => {
        ensureSingle();
        const delta = engine.stepsToPhoto(startPhoto);
        if (delta === 0 || Math.abs(delta) > 10) {
          if (delta !== 0) restoreStart();
          const endHandle = setTimeout(() => {
            tourSeqTimers = [];
            tourCleanup = null;
            setTourPlaying(false);
            setTourCaption(null);
          }, 500);
          tourSeqTimers.push(endHandle);
          return;
        }
        setTourCaption('Scrolling back to where we began…');
        const count = Math.abs(delta);
        const dir: KeyCode = delta > 0 ? 'right' : 'left';
        const perStep = Math.round((count <= 2 ? 380 : count <= 4 ? 280 : 210) * TOUR_PACE);
        for (let i = 0; i < count; i++) {
          const handle = setTimeout(
            () => pressKey(dir, true, true),
            Math.round(320 * TOUR_PACE) + i * perStep,
          );
          tourSeqTimers.push(handle);
        }
        const endHandle = setTimeout(
          () => {
            tourSeqTimers = [];
            tourCleanup = null;
            setTourPlaying(false);
            setTourCaption(null);
          },
          Math.round(650 * TOUR_PACE) + count * perStep,
        );
        tourSeqTimers.push(endHandle);
      });
    };

    switch (id) {
      case 'burst':
        tourCleanup = restoreStart;
        scrollToScene('ot', 'Scrolling to the 5-frame river otter burst…');
        key(900, 'up', 'Press ▲ to open the bottom burst strip.');
        key(1500, 'right', 'Step through burst frames with ◀ ▶ (stops cleanly at the burst edge).');
        key(1100, 'right');
        key(1300, 'ael', 'Tap AE-L to pick a keeper (green dot).');
        key(1500, 'fn', 'Tap Fn to set the stack’s cover key frame.');
        key(1600, 'ael', 'Tap AE-L again to toggle the pick off.');
        key(1100, 'left');
        key(900, 'left');
        key(900, 'fn');
        key(1100, 'up', 'Press ▲ again (or REAR left) to expand into the full Burst Grid.');
        key(1500, 'right', 'Browse all frames at once with the selector.');
        key(1700, 'back', 'Press DISP/BACK to step back to the strip…');
        key(1100, 'back', '…and DISP/BACK (or ▼) again to exit the burst cleanly.');
        scrollBackHome(1000);
        break;
      case 'compare':
        tourCleanup = restoreStart;
        scrollToScene('pb', 'Scrolling to the 12-frame pebble splash burst…');
        key(950, 'afl', 'Press AF-L to compare two burst frames side-by-side.');
        key(1800, 'fr', 'Turn FRONT dial to swap the comparison frame.');
        key(1300, 'fr');
        key(1500, 'rr', 'Turn REAR right to zoom both frames together (2×)…');
        key(1300, 'rr', '…and 4× linked zoom.');
        key(1400, 'left', 'Pan both frames in sync with arrows or touch drag.');
        key(1000, 'right');
        key(1100, 'up');
        key(1400, 'afl', 'Press AF-L to unlink pan and adjust one side independently.');
        key(1500, 'afl', 'Press AF-L again to re-link.');
        key(1400, 'back', 'Press DISP/BACK to return to the photo.');
        scrollBackHome(950);
        break;
      case 'qgroup':
        tourCleanup = restoreStart;
        scrollToScene('iv', 'Scrolling to the 8-frame sunset interval stack…');
        key(950, 'ok', 'Press MENU/OK on any stack or photo to raise THIS FRAME.');
        key(1700, 'right', 'Move along the tools with ◀ ▶ and use one with OK…');
        key(900, 'ok', 'RATING swaps the tools for five stars.');
        key(1100, 'right');
        key(1300, 'ok', 'OK puts the stars away.');
        key(1700, 'fn', 'On a stack, Fn turns the tools to the whole group.');
        key(1700, 'down', 'Step down through Protect, RAW Conversion, and Load Recipe…');
        key(550, 'down');
        key(550, 'down');
        key(1400, 'ok', 'Open LOAD RECIPE TO SHOOT to save Velvia Sunset to any C1–C7 slot.');
        key(2100, 'back', 'Press DISP/BACK to cancel back to Actions.');
        key(
          1100,
          'down',
          'Group actions also include Set Key Frame, Compare Picks, and Mark Others Reject.',
        );
        key(550, 'down');
        key(550, 'down');
        key(1700, 'back', 'Close Actions, then open the strip and raise a frame inside the stack.');
        key(1000, 'up');
        key(1100, 'ok', 'Inside a stack the drawer is still THIS FRAME…');
        key(1700, 'fr', '…turn FRONT dial to step to the next shot with the drawer up.');
        key(1900, 'back', 'Press DISP/BACK twice to return cleanly.');
        key(900, 'back');
        scrollBackHome(950);
        break;
      case 'develop':
        tourCleanup = restoreStart;
        scrollToScene('iv', 'Scrolling to the sunset interval stack for live RAW development…');
        key(
          950,
          'q',
          'Press Q (just like stock Fuji) to open the Custom Settings Editor on this RAW.',
        );
        key(1800, 'right', 'Dial Film Simulations live on the actual photo…');
        key(1200, 'right');
        key(1400, 'down', 'Step down through Light, Color, Detail, and Effects…');
        key(700, 'down');
        key(700, 'down');
        key(1100, 'right', 'Adjust Highlight & Shadow tone in real time.');
        key(1200, 'afl', 'Press AF-L for live A|B split compare against the original.');
        key(1800, 'fr', 'Turn FRONT dial to compare against any base Film Simulation.');
        key(1500, 'afl', 'Press AF-L again to close A|B compare.');
        key(1200, 'ael', 'Press AE-L to hide the panel and inspect the full 720×480 photo…');
        key(1800, 'ael', '…and AE-L again to bring the panel back.');
        key(
          1100,
          'q',
          'Press Q (or PLAY) to return — edits auto-save seamlessly as V1 (no popup).',
        );
        scrollBackHome(800);
        break;
      case 'crop':
        tourCleanup = restoreStart;
        scrollToScene('iv', 'Scrolling to the sunset interval stack for cropping…');
        key(950, 'q', 'Press Q to open the editor on this RAW.');
        key(1500, 'up', 'Move up to the CROP section…');
        key(700, 'up');
        key(700, 'up');
        key(900, 'ok', '…and press OK to open it.');
        key(1100, 'down', 'Pick a shape with ◀ ▶.');
        key(1000, 'right');
        key(1000, 'right');
        key(1200, 'down', 'Choose the guideline, then POSITION and SIZE to place the frame.');
        key(900, 'down');
        key(1200, 'ok', 'Press OK to open the whole frame — the pad moves the crop.');
        key(1400, 'left');
        key(900, 'left');
        key(1100, 'ok', 'OK toggles resizing.');
        key(1200, 'left');
        key(1100, 'back', 'Press DISP/BACK when done.');
        key(1200, 'q', 'Press Q to return — the crop is saved with the photo.');
        scrollBackHome(800);
        break;
      case 'recipe':
        tourCleanup = restoreStart;
        scrollToScene('ol', 'Scrolling to the 5-frame skateboard burst…');
        key(950, 'back', 'Press DISP/BACK once for Clean view (no HUD).');
        key(1400, 'back', 'Press DISP/BACK again for Histogram, focus point & Recipe.');
        key(2000, 'ok', 'Press OK to switch to the CAMERA tab.');
        key(1800, 'ok', 'Press OK again for the FILE tab.');
        key(1800, 'up', '▲ still opens the burst strip right from Histogram view.');
        key(1700, 'down', '▼ closes the strip…');
        key(1100, 'back', '…and DISP/BACK returns to Standard view.');
        scrollBackHome(950);
        break;
      case 'library':
        tourCleanup = restoreStart;
        ensureSingle();
        setTourCaption('Zooming out from single view…');
        key(1100, 'rl', 'Turn REAR left to open the Library (4 per row, grouped by session).');
        key(2600, 'rl', 'Turn REAR left for a denser 6-per-row grid.');
        key(2400, 'rl', 'Turn REAR left again for the 9-per-row contact sheet.');
        key(2500, 'rr', 'Turn REAR right to zoom back in (6 per row)…');
        key(2100, 'rr', '…and back to 4 per row.');
        key(2100, 'fn', 'Press Fn to fan out all 56 frames in Flat view…');
        key(2900, 'fn', '…and Fn again to collapse bursts smoothly back into stacks.');
        key(2400, 'fr', 'Turn FRONT right for the Picks tab.');
        key(2500, 'fr', 'Turn FRONT right again for the visual Calendar view.');
        key(2800, 'fr', 'One more click opens the Playback Menu.');
        key(2500, 'back', 'Press DISP/BACK to return to the photo.');
        finish(900);
        break;
      case 'rejects': {
        const markedByDemo: { rejected: boolean }[] = [];
        const markCurrentRejected = (caption: string) => {
          setTourCaption(caption);
          const before = engine.st.photo;
          const wasRejected = before?.rejected ?? false;
          pressKey('erase', true, true);
          if (before && !wasRejected && before.rejected) {
            markedByDemo.push(before);
          }
        };
        const restoreDemoRejects = () => {
          for (const p of markedByDemo) p.rejected = false;
          markedByDemo.length = 0;
        };
        tourCleanup = () => {
          restoreDemoRejects();
          restoreStart();
        };

        scrollToScene('pb', 'Scrolling to the pebble burst to show safe culling across shots…');
        key(1000, 'up', 'Open the 12-frame pebble burst strip with ▲.');
        key(1300, 'left');
        step(1200, () =>
          markCurrentRejected('Tap ERASE to soft-reject a burst frame — nothing is deleted yet.'),
        );
        key(2100, 'down', 'Close the strip and move to a single portrait.');
        key(1100, 'left');
        step(1400, () =>
          markCurrentRejected('Tap ERASE to soft-reject this single portrait as well.'),
        );
        key(2100, 'left', 'Move to another burst (5-frame skateboard sequence)…');
        key(1300, 'up', 'Open its strip with ▲…');
        key(1200, 'left');
        step(1200, () => markCurrentRejected('…and soft-reject a frame from this burst too.'));
        key(2200, 'eraseLong', 'Hold ERASE for the Erase menu (safely defaults to CANCEL).');
        key(2100, 'up', 'Move up to ERASE REJECTS…');
        key(1600, 'ok', 'Press OK for the confirmation sheet.');
        key(1700, 'down', 'Choose REVIEW REJECTS…');
        key(
          1500,
          'ok',
          'Dedicated Reject Review grid — collects rejects from all bursts & photos.',
        );
        key(3000, 'erase', 'Tap ERASE right in the review grid to rescue (un-reject) a frame…');
        key(1500, 'back', 'Close Reject Review without deleting.');
        step(900, () => {
          restoreDemoRejects();
        });
        scrollBackHome(400);
        break;
      }
      case 'styles': {
        const prevTheme = engine.OPT.theme;
        const prevHud = engine.OPT.hudStyle;
        tourCleanup = () => {
          engine.setOption('theme', prevTheme);
          engine.setOption('hudStyle', prevHud);
          restoreStart();
        };
        scrollToScene('dg', 'Scrolling to the coastal dock-dive scene for HUD & theme styles…');
        step(1000, () => {
          setTourCaption('Photo HUD — Soft shadow (default).');
          engine.setOption('hudStyle', 'soft');
        });
        step(2100, () => {
          setTourCaption('Photo HUD — Crisp outline.');
          engine.setOption('hudStyle', 'outline');
        });
        step(2100, () => {
          setTourCaption('Photo HUD — Tight pills.');
          engine.setOption('hudStyle', 'pills');
        });
        step(2100, () => {
          setTourCaption('Photo HUD — Gradient scrim.');
          engine.setOption('hudStyle', 'scrim');
        });
        step(2100, () => {
          engine.setOption('hudStyle', prevHud);
          setTourCaption('Custom Settings Editor — Fuji dark theme.');
          engine.setOption('theme', 'fuji');
          pressKey('q', true, true);
        });
        step(2300, () => {
          setTourCaption('Custom Settings Editor — Focal theme.');
          engine.setOption('theme', 'default');
        });
        step(2300, () => {
          setTourCaption('Custom Settings Editor — Glass theme (OpenVG alpha + hairlines).');
          engine.setOption('theme', 'glass');
        });
        step(2400, () => {
          closeEditor();
        });
        step(1000, () => {
          setTourCaption('Library grid — Fuji dark theme.');
          engine.setOption('theme', 'fuji');
          pressKey('rl', true, true);
        });
        step(2300, () => {
          setTourCaption('Library grid — Focal theme.');
          engine.setOption('theme', 'default');
        });
        step(2300, () => {
          setTourCaption('Library grid — Glass theme.');
          engine.setOption('theme', 'glass');
        });
        step(2500, () => {
          setTourCaption('Restoring your original theme and HUD.');
          engine.setOption('theme', prevTheme);
          engine.setOption('hudStyle', prevHud);
          pressKey('back', true, true);
        });
        scrollBackHome(800);
        break;
      }
    }
  };

  const triggerHintSlot = (id: HintSlotId) => {
    const label = snap().hints[id];
    if (!label) return;
    const key = hintSlotKey(id, snap());
    pressKey(key, true);
  };

  return (
    <>
      <header class="pb-header">
        <h1>Fujimod Playback Demo</h1>
        <div class="pb-header-right">
          <div class="pb-mode-switch" role="tablist" aria-label="Camera mode">
            <button
              type="button"
              role="tab"
              aria-selected={!editorState() ? 'true' : 'false'}
              onClick={(e) =>
                blurAnd(e, () => {
                  stopTourPlayback();
                  closeEditor();
                })
              }
            >
              Playback
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={editorState() ? 'true' : 'false'}
              onClick={(e) =>
                blurAnd(e, () => {
                  stopTourPlayback();
                  if (!editorState()) {
                    if (!engine.openEditorForCurrent()) openLiveEditor();
                  }
                })
              }
            >
              Custom Settings
            </button>
          </div>
          <button
            type="button"
            class={`pb-tour-toggle${allTourDone() ? ' done' : ''}${tourOpen() ? ' active' : ''}`}
            aria-expanded={tourOpen() ? 'true' : 'false'}
            onClick={(e) =>
              blurAnd(e, () => {
                stopTourPlayback();
                setTourOpen((v) => !v);
              })
            }
          >
            <span class="pb-tour-dot" aria-hidden="true">
              {allTourDone() ? '✓' : ''}
            </span>
            <span>
              {allTourDone()
                ? `Tour complete · ${TOUR_STEPS.length}/${TOUR_STEPS.length}`
                : `Guided tour · ${doneIds().length}/${TOUR_STEPS.length}`}
            </span>
          </button>
        </div>
      </header>

      <Show when={tourOpen()}>
        <div class="pb-tour-bar" role="region" aria-label="Guided tour">
          <div class="pb-tour-main">
            <span class={`pb-tour-badge${currentStepDone() ? ' done' : ''}`}>
              {currentStepDone() ? '✓' : `${tourIdx() + 1}/${TOUR_STEPS.length}`}
            </span>
            <strong class="pb-tour-title">{currentStep().title}</strong>
            <span class="pb-tour-prompt">{tourCaption() ?? currentStep().prompt(snap())}</span>
          </div>
          <div class="pb-tour-actions">
            <button
              type="button"
              class={`pb-tour-try${tourPlaying() ? ' playing' : ''}`}
              onClick={(e) => blurAnd(e, () => runTourDemo(currentStep().id))}
            >
              {tourPlaying() ? 'Stop' : 'Show me'}
            </button>
            <button
              type="button"
              class="pb-tour-nav"
              aria-label="Previous tip"
              onClick={(e) => blurAnd(e, () => stepTour(-1))}
            >
              ‹
            </button>
            <button
              type="button"
              class={`pb-tour-nav${currentStepDone() && !tourPlaying() && !allTourDone() ? ' next-ready' : ''}`}
              aria-label="Next tip"
              onClick={(e) => blurAnd(e, () => stepTour(1))}
            >
              ›
            </button>
            <button
              type="button"
              class="pb-tour-nav"
              aria-label="Close guided tour"
              onClick={(e) =>
                blurAnd(e, () => {
                  stopTourPlayback();
                  setTourOpen(false);
                })
              }
            >
              ×
            </button>
          </div>
        </div>
      </Show>

      <div class="pb-lockup">
        <div class="pb-screen-col">
          <div class={`pb-bezel${snap().options.screenSize !== 'fit' ? ' sized' : ''}`}>
            <div class="pb-screen-box" ref={(el) => (boxEl = el)} style={{ width: boxWidth() }}>
              <div
                class={screenClass()}
                ref={(el) => (screenEl = el)}
                role="img"
                aria-label="Camera screen"
                style={{
                  transform: `scale(${scale()})`,
                  visibility: editorState() ? 'hidden' : undefined,
                }}
              />
              <Show when={editorState()}>
                {(ed) => (
                  <div class={editorHostClass()} style={{ transform: `scale(${scale()})` }}>
                    <UnifiedEditor
                      s={ed()}
                      set={updateEditorState}
                      embedded
                      flushRows={snap().options.theme !== 'glass'}
                      opaquePanel={snap().options.theme !== 'glass'}
                      stepped={editorStepped()}
                      panelHidden={editorAux().panelHidden}
                      previewZoom={editorAux().previewZoom}
                      previewPan={editorAux().previewPan}
                      onPreviewViewport={(zoom, pan) => {
                        const nextAux: EditorAuxState = {
                          ...latestAux,
                          previewZoom: zoom,
                          previewPan: pan,
                        };
                        setEditorSync(latestEditor, nextAux);
                        setSnap(buildCombinedSnapshot(engine.snapshot(), latestEditor, nextAux));
                      }}
                      onTogglePanel={() => {
                        const nextAux = { ...latestAux, panelHidden: !latestAux.panelHidden };
                        setEditorSync(latestEditor, nextAux);
                        setSnap(buildCombinedSnapshot(engine.snapshot(), latestEditor, nextAux));
                      }}
                      onExit={requestExitEditor}
                      onCreateJpeg={(frame) => handleCreateJpeg(ed(), frame)}
                      onCreateBatch={(frames, label) => handleCreateBatch(ed(), frames, label)}
                      onSelectVersion={(idx) => {
                        const nextEd = selectVersion(ed(), idx);
                        const lbl = nextEd.versions?.[idx]?.label ?? 'ORIG';
                        setEditorSync(nextEd);
                        setSnap(buildCombinedSnapshot(engine.snapshot(), nextEd, latestAux));
                        flashEditorToast(`VARIANT · ${lbl === 'ORIG' ? 'ORIGINAL' : lbl}`, 1400);
                      }}
                      onNewVersion={() => {
                        const prevLbl = ed().versions?.[ed().activeVersion ?? 0]?.label ?? 'ORIG';
                        const nextEd = forkNewVersion(ed());
                        const nextLbl =
                          nextEd.versions?.[nextEd.activeVersion ?? 0]?.label ?? 'VARIANT';
                        setEditorSync(nextEd);
                        setSnap(buildCombinedSnapshot(engine.snapshot(), nextEd, latestAux));
                        flashEditorToast(`NEW VARIANT · ${nextLbl} (FROM ${prevLbl})`, 1800);
                      }}
                    />
                    <Show when={editorAux().exitPrompt}>
                      {(prompt) => {
                        const isQuick = () => prompt().kind === 'quick';
                        const opts = () => activePromptOptions(ed(), prompt());
                        return (
                          <Confirmation
                            title={isQuick() ? 'VARIANT ACTIONS' : 'UNSAVED EDITS'}
                            message={
                              isQuick()
                                ? 'Fork a new variant, save this recipe to the custom slot, apply across the group, or revert to original.'
                                : 'Export a JPEG, save this recipe to the custom slot, or discard your tweaks before returning to Playback.'
                            }
                            actions={opts().map((o) => ({ label: o.label }))}
                            focused={prompt().focus}
                            dark={snap().options.theme !== 'glass'}
                            onSelect={(i) => {
                              const chosen = opts()[i];
                              if (chosen) runExitAction(ed(), chosen.id, isQuick());
                            }}
                            onCancel={() => runExitAction(ed(), 'cancel', isQuick())}
                          />
                        );
                      }}
                    </Show>
                    <Show when={editorToast()}>
                      {(msg) => (
                        <div class="pb-ed-toast" role="status">
                          {msg()}
                        </div>
                      )}
                    </Show>
                  </div>
                )}
              </Show>
            </div>
          </div>

          <div class="pb-hint" aria-live="polite">
            <For each={HINT_SLOTS}>
              {([id, keyLabel]) => {
                const label = () => snap().hints[id] ?? '';
                const isErase = id === 'erase';
                const isQ = id === 'q';
                return (
                  <button
                    type="button"
                    class={`hs${label() ? '' : ' off'}`}
                    data-h={id}
                    disabled={!label()}
                    onPointerDown={
                      isErase
                        ? () => {
                            if (!label()) return;
                            hintEraseLongFired = false;
                            clearHintEraseHold();
                            hintEraseHoldTimer = setTimeout(() => {
                              hintEraseLongFired = true;
                              pressKey('eraseLong', true);
                            }, 550);
                          }
                        : isQ
                          ? () => {
                              if (!label() || !latestEditor) return;
                              hintQLongFired = false;
                              clearHintQHold();
                              hintQHoldTimer = setTimeout(() => {
                                hintQLongFired = true;
                                pressKey('qLong', true);
                              }, 450);
                            }
                          : undefined
                    }
                    onPointerUp={isErase ? clearHintEraseHold : isQ ? clearHintQHold : undefined}
                    onPointerLeave={isErase ? clearHintEraseHold : isQ ? clearHintQHold : undefined}
                    onPointerCancel={
                      isErase ? clearHintEraseHold : isQ ? clearHintQHold : undefined
                    }
                    onClick={(e) =>
                      blurAnd(e, () => {
                        if (isErase && hintEraseLongFired) {
                          hintEraseLongFired = false;
                          return;
                        }
                        if (isQ && hintQLongFired) {
                          hintQLongFired = false;
                          return;
                        }
                        triggerHintSlot(id);
                      })
                    }
                  >
                    <kbd>{keyLabel}</kbd>
                    <span>{label()}</span>
                  </button>
                );
              }}
            </For>
          </div>
        </div>

        <div class="pb-controls" role="group" aria-label="Camera controls">
          <div class="ctl-row">
            <div class="dial">
              <div class="dial-face">
                <button
                  type="button"
                  class={ctlClass('', 'fl')}
                  data-k="fl"
                  aria-label="Front dial left"
                  onClick={() => pressKey('fl')}
                >
                  ‹
                </button>
                <button
                  type="button"
                  class={ctlClass('', 'fr')}
                  data-k="fr"
                  aria-label="Front dial right"
                  onClick={() => pressKey('fr')}
                >
                  ›
                </button>
              </div>
              <div class="ctl-label">FRONT DIAL</div>
            </div>
            <div class="dial">
              <button
                type="button"
                class={ctlClass('key small', 'afl')}
                data-k="afl"
                onClick={() => pressKey('afl')}
              >
                AF-L
              </button>
              <div class="ctl-label">&nbsp;</div>
            </div>
            <div class="dial">
              <button
                type="button"
                class={ctlClass('key small', 'ael')}
                data-k="ael"
                onClick={() => pressKey('ael')}
              >
                AE-L
              </button>
              <div class="ctl-label">&nbsp;</div>
            </div>
          </div>

          <div class="ctl-row" style={{ 'justify-content': 'center' }}>
            <div class="dial">
              <div class="dial-face">
                <button
                  type="button"
                  class={ctlClass('', 'rl')}
                  data-k="rl"
                  aria-label="Rear dial left"
                  onClick={() => pressKey('rl')}
                >
                  ‹
                </button>
                <button
                  type="button"
                  class={ctlClass('push', 'rp')}
                  data-k="rp"
                  aria-label="Rear dial push"
                  onClick={() => pressKey('rp')}
                >
                  PUSH
                </button>
                <button
                  type="button"
                  class={ctlClass('', 'rr')}
                  data-k="rr"
                  aria-label="Rear dial right"
                  onClick={() => pressKey('rr')}
                >
                  ›
                </button>
              </div>
              <div class="ctl-label">REAR DIAL</div>
            </div>
          </div>

          <div class="ctl-row" style={{ 'justify-content': 'center', gap: '28px' }}>
            <button
              type="button"
              class={ctlClass('key', 'q')}
              data-k="q"
              onPointerDown={() => {
                if (!latestEditor) return;
                qLongFired = false;
                clearQHold();
                qHoldTimer = setTimeout(() => {
                  qLongFired = true;
                  pressKey('qLong', true);
                }, 450);
              }}
              onPointerUp={clearQHold}
              onPointerLeave={clearQHold}
              onPointerCancel={clearQHold}
              onContextMenu={(e) => e.preventDefault()}
              onClick={() => {
                if (qLongFired) {
                  qLongFired = false;
                  return;
                }
                pressKey('q');
              }}
            >
              Q
            </button>
            <button
              type="button"
              class={ctlClass('key', 'fn')}
              data-k="fn"
              onClick={() => pressKey('fn')}
            >
              Fn
            </button>
          </div>

          <div class="pad">
            <button
              type="button"
              class={ctlClass('u', 'up')}
              data-k="up"
              aria-label="Up"
              onClick={() => pressKey('up')}
            >
              ▲
            </button>
            <button
              type="button"
              class={ctlClass('l', 'left')}
              data-k="left"
              aria-label="Left"
              onClick={() => pressKey('left')}
            >
              ◀
            </button>
            <button
              type="button"
              class={ctlClass('ok', 'ok')}
              data-k="ok"
              onClick={() => pressKey('ok')}
            >
              MENU
              <br />
              OK
            </button>
            <button
              type="button"
              class={ctlClass('r', 'right')}
              data-k="right"
              aria-label="Right"
              onClick={() => pressKey('right')}
            >
              ▶
            </button>
            <button
              type="button"
              class={ctlClass('d', 'down')}
              data-k="down"
              aria-label="Down"
              onClick={() => pressKey('down')}
            >
              ▼
            </button>
          </div>

          <div class="ctl-row" style={{ 'justify-content': 'center', gap: '22px' }}>
            <button
              type="button"
              class={ctlClass('key', 'play')}
              data-k="play"
              aria-label="Playback"
              onClick={() => pressKey('play')}
            >
              ▶︎
            </button>
            <button
              type="button"
              class={ctlClass('key red', 'erase')}
              data-k="erase"
              aria-label="Erase"
              onPointerDown={() => {
                eraseLongFired = false;
                clearEraseHold();
                eraseHoldTimer = setTimeout(() => {
                  eraseLongFired = true;
                  pressKey('eraseLong');
                }, 550);
              }}
              onPointerUp={clearEraseHold}
              onPointerLeave={clearEraseHold}
              onPointerCancel={clearEraseHold}
              onContextMenu={(e) => e.preventDefault()}
              onClick={() => {
                if (eraseLongFired) {
                  eraseLongFired = false;
                  return;
                }
                pressKey('erase');
              }}
            >
              ERASE
            </button>
            <button
              type="button"
              class={ctlClass('key', 'back')}
              data-k="back"
              onClick={() => pressKey('back')}
            >
              DISP
              <br />
              BACK
            </button>
          </div>
        </div>
      </div>

      <div class="pb-opts">
        <section class="opt-card">
          <div class="opt-head">
            <h2>Display</h2>
            <span>Demo appearance</span>
          </div>

          <div class="opt-row">
            <span class="lbl">Layout</span>
            <span class="seg">
              <For each={LAYOUT_OPTIONS}>
                {(item) => (
                  <button
                    type="button"
                    aria-pressed={snap().options.layout === item.v ? 'true' : 'false'}
                    onClick={(e) => blurAnd(e, () => engine.setOption('layout', item.v))}
                  >
                    {item.label}
                  </button>
                )}
              </For>
            </span>
          </div>

          <div class={`opt-row${snap().options.layout === 'film' ? ' dim' : ''}`}>
            <label class="lbl" for="pb-rail-hide">
              {snap().options.layout === 'rail' ? 'Auto-hide rail' : 'Auto-hide tabs'}
            </label>
            <input
              id="pb-rail-hide"
              type="checkbox"
              class="switch"
              checked={snap().options.railHide}
              disabled={snap().options.layout === 'film'}
              onChange={(e) => engine.setOption('railHide', e.currentTarget.checked)}
            />
          </div>

          <div class="opt-row">
            <span class="lbl">Theme</span>
            <span class="seg">
              <For each={THEME_OPTIONS}>
                {(item) => (
                  <button
                    type="button"
                    aria-pressed={snap().options.theme === item.v ? 'true' : 'false'}
                    onClick={(e) => blurAnd(e, () => engine.setOption('theme', item.v))}
                  >
                    {item.label}
                  </button>
                )}
              </For>
            </span>
          </div>

          <div class="opt-row">
            <span class="lbl">Photo HUD</span>
            <span class="seg">
              <For each={HUD_OPTIONS}>
                {(item) => (
                  <button
                    type="button"
                    aria-pressed={snap().options.hudStyle === item.v ? 'true' : 'false'}
                    onClick={(e) => blurAnd(e, () => engine.setOption('hudStyle', item.v))}
                  >
                    {item.label}
                  </button>
                )}
              </For>
            </span>
          </div>

          <div class="opt-row">
            <span class="lbl">Histogram overlay</span>
            <span class="seg">
              <For each={HIST_OVERLAY_OPTIONS}>
                {(item) => (
                  <button
                    type="button"
                    aria-pressed={snap().options.histOverlayMode === item.v ? 'true' : 'false'}
                    onClick={(e) => blurAnd(e, () => engine.setOption('histOverlayMode', item.v))}
                  >
                    {item.label}
                  </button>
                )}
              </For>
            </span>
          </div>

          <div class="opt-row">
            <span class="lbl">Edited photos</span>
            <span class="seg">
              <For each={GROUP_EDIT_OPTIONS}>
                {(item) => (
                  <button
                    type="button"
                    aria-pressed={snap().options.groupEditMode === item.v ? 'true' : 'false'}
                    onClick={(e) => blurAnd(e, () => engine.setOption('groupEditMode', item.v))}
                  >
                    {item.label}
                  </button>
                )}
              </For>
            </span>
          </div>

          <div class="opt-row">
            <span class="lbl">Editor controls</span>
            <span class="seg">
              <For each={STEPPED_OPTIONS}>
                {(item) => (
                  <button
                    type="button"
                    aria-pressed={editorStepped() === item.v ? 'true' : 'false'}
                    onClick={(e) => blurAnd(e, () => setEditorStepped(item.v))}
                  >
                    {item.label}
                  </button>
                )}
              </For>
            </span>
          </div>

          <div class="opt-row last">
            <span class="lbl">Screen size</span>
            <span class="seg">
              <For each={SIZE_OPTIONS}>
                {(item) => (
                  <button
                    type="button"
                    aria-pressed={snap().options.screenSize === item.v ? 'true' : 'false'}
                    onClick={(e) =>
                      blurAnd(e, () => {
                        engine.setOption('screenSize', item.v);
                        requestAnimationFrame(updateScale);
                      })
                    }
                  >
                    {item.label}
                  </button>
                )}
              </For>
            </span>
          </div>

          <Show when={snap().options.screenSize === 'actual'}>
            <div class="cal">
              <div class="cal-top">
                <span style={{ color: 'var(--pb-fg)' }}>3.0″ LCD · 63.4 × 42.3 mm</span>
                <span>
                  {actualSize().w}×{actualSize().h} px · {snap().options.cssPpi} CSS ppi
                </span>
              </div>
              <div class="cal-ctrl">
                <input
                  type="range"
                  min="70"
                  max="190"
                  step="1"
                  value={snap().options.cssPpi}
                  aria-label="Calibrate physical screen size (CSS PPI)"
                  onInput={(e) => {
                    const ppi = Number(e.currentTarget.value) || 96;
                    writeStoredPpi(ppi);
                    engine.setOption('cssPpi', ppi);
                    requestAnimationFrame(updateScale);
                  }}
                />
                <button
                  type="button"
                  class="mini"
                  onClick={(e) =>
                    blurAnd(e, () => {
                      writeStoredPpi(null);
                      engine.setOption('cssPpi', 96);
                      requestAnimationFrame(updateScale);
                    })
                  }
                >
                  Reset 96
                </button>
              </div>
              <span style={{ 'font-size': '11.5px', color: '#8e8c87' }}>
                Browsers hide true monitor DPI — slide to match 63.4 mm (or hold your camera up to
                the screen).
              </span>
            </div>
          </Show>
        </section>

        <section class="opt-card">
          <div class="opt-head">
            <h2>Grid layout</h2>
            <span>Synced with Menu → GRID</span>
          </div>

          <div class="opt-row">
            <span class="lbl">Grid size</span>
            <span class="seg">
              <For each={COLS_OPTIONS}>
                {(item) => (
                  <button
                    type="button"
                    aria-pressed={snap().settings.cols === item.v ? 'true' : 'false'}
                    onClick={(e) => blurAnd(e, () => engine.setGridSetting('cols', item.v))}
                  >
                    {item.label}
                  </button>
                )}
              </For>
            </span>
          </div>

          <div class="opt-row">
            <span class="lbl">Thumbnails</span>
            <span class="seg">
              <For each={THUMB_OPTIONS}>
                {(item) => (
                  <button
                    type="button"
                    aria-pressed={snap().settings.thumb === item.v ? 'true' : 'false'}
                    onClick={(e) => blurAnd(e, () => engine.setGridSetting('thumb', item.v))}
                  >
                    {item.label}
                  </button>
                )}
              </For>
            </span>
          </div>

          <div class="opt-row">
            <span class="lbl">Spacing</span>
            <span class="seg">
              <For each={SPACING_OPTIONS}>
                {(item) => (
                  <button
                    type="button"
                    aria-pressed={snap().settings.spacing === item.v ? 'true' : 'false'}
                    onClick={(e) => blurAnd(e, () => engine.setGridSetting('spacing', item.v))}
                  >
                    {item.label}
                  </button>
                )}
              </For>
            </span>
          </div>

          <div class="opt-row">
            <span class="lbl">Thumb info</span>
            <span class="seg">
              <For each={INFO_OPTIONS}>
                {(item) => (
                  <button
                    type="button"
                    aria-pressed={snap().settings.info === item.v ? 'true' : 'false'}
                    onClick={(e) => blurAnd(e, () => engine.setGridSetting('info', item.v))}
                  >
                    {item.label}
                  </button>
                )}
              </For>
            </span>
          </div>

          <div class="opt-row">
            <span class="lbl">Divide grid</span>
            <span class="seg">
              <For each={HEADS_OPTIONS}>
                {(item) => (
                  <button
                    type="button"
                    aria-pressed={snap().settings.heads === item.v ? 'true' : 'false'}
                    onClick={(e) => blurAnd(e, () => engine.setGridSetting('heads', item.v))}
                  >
                    {item.label}
                  </button>
                )}
              </For>
            </span>
          </div>

          <div class="opt-row">
            <span class="lbl">Newest</span>
            <span class="seg">
              <For each={ORDER_OPTIONS}>
                {(item) => (
                  <button
                    type="button"
                    aria-pressed={snap().settings.order === item.v ? 'true' : 'false'}
                    onClick={(e) => blurAnd(e, () => engine.setGridSetting('order', item.v))}
                  >
                    {item.label}
                  </button>
                )}
              </For>
            </span>
          </div>
        </section>
      </div>

      <div class="pb-notes">
        <section>
          <h2>Things to try</h2>
          <p class="pb-notes-lead">
            The guided tour walks through the same {TOUR_STEPS.length} steps.
          </p>
          <ol>
            <li>
              <strong>Grouped bursts:</strong> Press <kbd>▶</kbd> to step onto a burst, bracket, or
              interval stack, then press <kbd>▲</kbd> to open the bottom strip (<kbd>◀ ▶</kbd> stops
              cleanly at frame 1 / N) and <kbd>▲</kbd> again (or <kbd>REAR</kbd> left) for the full
              Burst Grid. <kbd>▼</kbd> or <kbd>DISP/BACK</kbd> steps cleanly back out.{' '}
              <kbd>AE-L</kbd> picks keepers; inside a group, <kbd>Fn</kbd> sets the cover key frame;
              outside, <kbd>Fn</kbd> toggles flat vs. stacked.
            </li>
            <li>
              <strong>Side-by-side compare:</strong> Press <kbd>AF-L</kbd> to compare frames
              side-by-side. Turn the rear dial (<kbd>[</kbd> / <kbd>]</kbd>) to zoom both frames up
              to 8×, drag or use arrows to pan in sync, turn the front dial (<kbd>,</kbd> /{' '}
              <kbd>.</kbd>) to swap frames, or press <kbd>AF-L</kbd> again to unlink.
            </li>
            <li>
              <strong>
                Playback actions (<kbd>MENU/OK</kbd>):
              </strong>{' '}
              Press <kbd>MENU/OK</kbd> on any photo or stack to raise <em>THIS FRAME</em> — pick,
              rate, protect, reject, save a photo&apos;s recipe to <kbd>C1–C7</kbd>, or open
              Playback Settings. The front dial (<kbd>,</kbd> / <kbd>.</kbd>) steps to the next shot
              with the drawer up, and <kbd>Fn</kbd> turns the tools to the whole burst.
            </li>
            <li>
              <strong>
                Custom Settings &amp; RAW (<kbd>Q</kbd>):
              </strong>{' '}
              Press <kbd>Q</kbd> on any RAW photo or burst (matching stock Fuji) to open the live
              Custom Settings &amp; Film Editor on that photo. Dial Film Simulations, Tone Curves,
              Color Mix, and Effects live, press <kbd>AF-L</kbd> / <kbd>Q</kbd> for A|B split
              compare, <kbd>AE-L</kbd> to peek at the full photo, <kbd>PUSH</kbd> to zoom 2×/4×, or{' '}
              <em>CREATE JPEG</em> to add the developed image back onto the card.
            </li>
            <li>
              <strong>Histogram &amp; recipe:</strong> Press <kbd>DISP/BACK</kbd> at top level to
              cycle Standard → Clean → Histogram/Info. In Histogram view, press <kbd>OK</kbd> (or
              tap the tabs) to inspect full <em>RECIPE</em>, <em>CAMERA</em>, and <em>FILE</em>{' '}
              details while <kbd>▲</kbd> still opens the burst strip.
            </li>
            <li>
              <strong>Library &amp; Calendar:</strong> Turn the rear dial left (<kbd>[</kbd>) for
              the zoom ladder (Burst Frame → Burst Grid → Library across 3 · 4 · 6 · 9 per row), or
              turn the front dial in single view to jump between sessions. In the Library, the front
              dial switches <em>All</em>, <em>Picks</em>, <em>Calendar</em>, and{' '}
              <em>Playback Menu</em>.
            </li>
            <li>
              <strong>Safe soft-rejects:</strong> Press <kbd>ERASE</kbd> to soft-reject a miss —
              nothing is deleted yet, and pressing again undoes. On a collapsed stack, the first
              press opens the stack so you never cull a hidden frame by mistake. Hold{' '}
              <kbd>ERASE</kbd> (or long-press a photo) for the erase menu, then choose{' '}
              <em>ERASE REJECTS</em> → <em>REVIEW REJECTS</em> to inspect every rejected frame and
              rescue any keepers before clearing them.
            </li>
            <li>
              <strong>Themes &amp; HUD:</strong> Switch between <em>Fuji dark</em>, <em>Focal</em>,
              and <em>Glass</em> under Display — the chosen theme styles both Playback and the
              Custom Settings Editor together.
            </li>
          </ol>
        </section>

        <section>
          <h2>Keyboard</h2>
          <table>
            <tbody>
              <tr>
                <td>Arrow keys</td>
                <td>Selector ▲ ▼ ◀ ▶</td>
              </tr>
              <tr>
                <td>Enter</td>
                <td>MENU/OK</td>
              </tr>
              <tr>
                <td>Esc or Backspace</td>
                <td>DISP/BACK</td>
              </tr>
              <tr>
                <td>[ and ] · R</td>
                <td>Rear dial left / right · push</td>
              </tr>
              <tr>
                <td>, and .</td>
                <td>Front dial left / right</td>
              </tr>
              <tr>
                <td>Q · F · A · S</td>
                <td>Q · Fn · AE-L (pick) · AF-L (compare)</td>
              </tr>
              <tr>
                <td>Delete or X · P</td>
                <td>ERASE · Playback</td>
              </tr>
              <tr>
                <td>Shift+X or hold X</td>
                <td>Hold ERASE: erase menu</td>
              </tr>
            </tbody>
          </table>

          <h2>Touch</h2>
          <table>
            <tbody>
              <tr>
                <td>Swipe ◀ ▶</td>
                <td>Next / previous photo</td>
              </tr>
              <tr>
                <td>Swipe ▲ ▼</td>
                <td>Open / close group strip · scroll lists</td>
              </tr>
              <tr>
                <td>Tap</td>
                <td>Toggle overlay · open item · dismiss panel</td>
              </tr>
              <tr>
                <td>Double tap</td>
                <td>Zoom to spot · back to fit</td>
              </tr>
              <tr>
                <td>Long press</td>
                <td>Erase menu</td>
              </tr>
              <tr>
                <td>Pinch</td>
                <td>Zoom in / out · pinch in for library &amp; grid size</td>
              </tr>
              <tr>
                <td>Drag (zoomed)</td>
                <td>Pan (linked in compare)</td>
              </tr>
            </tbody>
          </table>
        </section>
      </div>

      <button
        type="button"
        class="pb-reset"
        onClick={(e) =>
          blurAnd(e, () => {
            stopTourPlayback();
            closeEditor();
            customSlotRecipes = {};
            setDoneIds([]);
            setTourIdx(0);
            engine.reset();
            requestAnimationFrame(updateScale);
          })
        }
      >
        Reset demo
      </button>

      <p class="pb-legal">
        Single photos from Unsplash via Lorem Picsum (Unsplash license): Go Wild, Danka &amp; Peter,
        Romain Briaux, Radio Pink, Isaak Dury, Johnny Lam, Gozha Net, Paul Jarvis, Linh Nguyen,
        Margaret Barley, Kenneth Thewissen, müllermarc and Alexander Shustov. Bursts and the
        interval are real sequences from Flickr: “Pebble splash sequence” and “Saltdean Sunset
        sequence” by Elsie esq. (CC BY 2.0), “River otter dive sequence” by Yellowstone National
        Park (public domain), “Sammie ollie sequence” by milesgehm (CC BY 2.0) and “Buddy the
        Labrador goes dock diving” by pmarkham (CC BY-NC 2.0); cropped to 3:2. Brackets are one
        photo with exposure or film changes. Picks, rejects and cover frames would be kept in
        FUJIMOD/ on the card, never inside the image files.
      </p>
    </>
  );
}
