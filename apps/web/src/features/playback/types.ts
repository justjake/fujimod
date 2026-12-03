import type { Crop } from './editor/crop';
import type { Film, RecipeValues } from './editor/model';
import type { ThemeId } from '../../design/themes';

export type SceneKind = 'sunset' | 'sea' | 'street' | 'cafe' | 'forest' | 'night' | 'snow';

export type GroupKind = 'burst' | 'bkt' | 'interval' | 'edit';

export type GroupSettingKey = 'bursts' | 'brackets' | 'interval';

export type PhotoType = 'still' | 'movie';

export type FilmSim = 'CLASSIC CHROME' | 'PROVIA' | 'VELVIA' | 'ACROS';

export type KeyMode = 'FIRST PICK' | 'FIRST' | 'MIDDLE';

export type ThumbAspect = '3:2' | '1:1';

export type GridSpacing = 'WIDE' | 'TIGHT' | 'NONE';

export type ThumbInfoMode = 'ALL' | 'MARKS' | 'OFF';

export type GridHeadsMode = 'SESSION' | 'DAY' | 'OFF';

export type OrderMode = 'BOTTOM' | 'TOP';

export type LayoutMode = 'tabs' | 'rail' | 'film';

export type HudStyleMode = 'soft' | 'outline' | 'pills' | 'scrim';

export type HistOverlayMode = 'combined' | 'channels';

export type GroupEditMode = 'inplace' | 'promote' | 'ingroup';

export type ScreenSizeMode = 'fit' | 'native' | 'actual';

export type ViewName =
  | 'single'
  | 'lib'
  | 'picker'
  | 'stack'
  | 'actions'
  | 'compare'
  | 'zoom'
  | 'frame'
  | 'slotpick'
  | 'erase'
  | 'purge'
  | 'rejects';

export type KeyCode =
  | 'up'
  | 'down'
  | 'left'
  | 'right'
  | 'ok'
  | 'back'
  | 'rl'
  | 'rr'
  | 'rp'
  | 'fl'
  | 'fr'
  | 'q'
  | 'qLong'
  | 'fn'
  | 'ael'
  | 'afl'
  | 'erase'
  | 'eraseLong'
  | 'play';

export type HintSlotId =
  | 'lr'
  | 'ud'
  | 'ok'
  | 'disp'
  | 'rd'
  | 'rp'
  | 'fd'
  | 'q'
  | 'fn'
  | 'ael'
  | 'afl'
  | 'erase';

export type HintMap = Partial<Record<HintSlotId, string>>;

export const HINT_SLOTS: readonly (readonly [HintSlotId, string])[] = [
  ['lr', '◀ ▶'],
  ['ud', '▲ ▼'],
  ['ok', 'OK'],
  ['disp', 'DISP'],
  ['rd', 'REAR'],
  ['rp', 'PUSH'],
  ['fd', 'FRONT'],
  ['q', 'Q'],
  ['fn', 'Fn'],
  ['ael', 'AE-L'],
  ['afl', 'AF-L'],
  ['erase', 'ERASE'],
] as const;

export const CUSTOM_SLOTS = ['C1', 'C2', 'C3', 'C4', 'C5', 'C6', 'C7'] as const;
export type CustomSlot = (typeof CUSTOM_SLOTS)[number];

export interface OpenEditorRequest {
  photos: Photo[];
  activeIndex: number;
  group: PhotoGroup | null;
}

export interface PhotoEditVersion {
  id: string;
  label: string;
  filmId: string;
  film: Film;
  recipeName: string;
  slot: string;
  recipe: RecipeValues;
  filmOnly: boolean;
  /** Its crop; the whole frame when unset. */
  crop?: Crop;
  /** On ORIG only: the number the next new version takes; never lowered, so deleted numbers stay retired. */
  nextNumber?: number;
  developedUrl?: string;
  summary?: Record<string, string>;
}

export interface Photo {
  no: number;
  abs: number;
  scene: SceneKind;
  img?: string | number;
  developedUrl?: string;
  developedSummary?: Record<string, string>;
  /** Non-destructive edit versions: index 0 is immutable AS SHOT, 1..n are V1, V2, ... */
  versions?: PhotoEditVersion[];
  /** Index of the active version currently shown for this photo (0 = ORIG). */
  activeVersion?: number;
  /** Stable id of the active edit version (e.g. 'edit-1') for in-place updates when film label changes. */
  versionId?: string;
  /** Short badge label shown in Playback when an edit version is active (e.g. 'CC', 'ACROS'). */
  versionLabel?: string;
  /** Links a promoted gallery version back to its source RAW photo number. */
  sourcePhotoNo?: number;
  dx?: number;
  dy?: number;
  x: number;
  exp: number;
  person: boolean;
  fp?: [number, number];
  film: FilmSim;
  recipe: string;
  c: string;
  ss: string;
  f: string;
  iso: string;
  ev: string;
  mode: string;
  lens: string;
  fl: string;
  drive: string;
  type: PhotoType;
  group: PhotoGroup | null;
  picked: boolean;
  rejected: boolean;
  rating: number;
  protect: boolean;
  jpeg: boolean;
  raw: boolean;
  erased: boolean;
  dur: number;
}

export interface PhotoGroup {
  kind: GroupKind;
  short: string;
  label: string;
  setting: GroupSettingKey;
  frames: Photo[];
  key: Photo | null;
  ungrouped: boolean;
}

export interface GridItem {
  photo?: Photo;
  stack?: PhotoGroup;
  unpicked?: boolean;
}

export interface Session {
  items: GridItem[];
  photos: Photo[];
  start: number;
  end: number;
  count: number;
}

export interface CardSettings {
  grouped: boolean;
  bursts: boolean;
  brackets: boolean;
  interval: boolean;
  gap: number;
  keyMode: KeyMode;
  cols: number;
  thumb: ThumbAspect;
  spacing: GridSpacing;
  info: ThumbInfoMode;
  heads: GridHeadsMode;
  order: OrderMode;
}

export type CardSettingKey = keyof CardSettings;

export interface DemoOptions {
  theme: ThemeId;
  layout: LayoutMode;
  railHide: boolean;
  header: boolean;
  vignette: boolean;
  hudStyle: HudStyleMode;
  histOverlayMode: HistOverlayMode;
  groupEditMode: GroupEditMode;
  recipeStyle: 'neutral' | 'colored';
  screenSize: ScreenSizeMode;
  cssPpi: number;
  groupToggle: 'fn' | 'qtop' | 'qview';
  qStack: 'drawer' | 'page';
  stackGuard: 'safe' | 'direct';
  menuNav: 'selector' | 'fuji' | 'inline';
  gridTiers: '4step' | '7step';
  daysView: 'calendar' | 'sessions';
  cmpFit: boolean;
  cullFlow: boolean;
  blinkies: boolean;
}

export interface LibState {
  tab: number;
  ptab: number;
  cur: number;
  rail: boolean;
  prail: boolean;
  cols: number;
  pcols: number | null;
  scroll: [number, number, number, number];
  pcur: number;
  dcur: number;
  scur: number;
  pickHeld: Photo[] | null;
}

export interface StackState {
  g: PhotoGroup | null;
  cur: number;
  scroll: number;
  from: ViewName;
}

export interface ActionsState {
  g: PhotoGroup | null;
  cur: number;
  scroll: number;
  from: ViewName;
  frame: Photo | null;
}

export interface RejectsState {
  cur: number;
  scroll: number;
  from: ViewName;
}

export interface CompareState {
  g: PhotoGroup | null;
  a: Photo;
  b: Photo;
  list: Photo[] | null;
  active: 0 | 1;
  z: number;
  c: [number, number];
  c2: [number, number];
  linked: boolean;
  from: ViewName;
}

export interface ZoomState {
  z: number;
  c: [number, number];
}

export interface EraseState {
  cur: number;
  from: ViewName;
  p: Photo | null;
  g: PhotoGroup | null;
}

export interface PickerState {
  k: CardSettingKey;
  cur: number;
  scroll: number;
}

export interface SlotPickState {
  recipe: string;
  cur: number;
  scroll: number;
  back: ViewName;
}

/** The drawer raised over a frame: THIS FRAME or THIS CLIP. */
export interface FrameState {
  /** The focused tool. */
  focus: number;
  /** RATING's stars stand in for the tools. */
  stars: boolean;
  /** The screen the drawer rose from, and returns to. */
  from: ViewName;
}

export interface MovieState {
  playing: boolean;
  t: number;
  vol: number;
}

export interface PlaybackState {
  view: ViewName;
  disp: 0 | 1 | 2;
  histOverlay: boolean;
  infoPage: number;
  photo: Photo | null;
  inGroup: PhotoGroup | null;
  lib: LibState;
  stack: StackState;
  act: ActionsState;
  rej: RejectsState;
  cmp: CompareState | null;
  zoom: ZoomState | null;
  frame: FrameState;
  pick: PickerState | null;
  slot: SlotPickState | null;
  menu: number;
  er: EraseState;
  purge: number;
  purgeFrom: ViewName | null;
  movie: MovieState;
}

export interface UiSnapshot {
  options: DemoOptions;
  settings: CardSettings;
  hints: HintMap;
  view: ViewName;
  inGroup: boolean;
  onGroup: boolean;
  disp: 0 | 1 | 2;
  libTab: number;
  rejectCount: number;
  compareZoom: number;
  editorOpen?: boolean;
  editorMode?: 'raw' | 'live' | null;
  editorCompare?: boolean;
  editorFilmExpanded?: boolean;
  /** The shot's crop is not the full frame. */
  editorCropped?: boolean;
  /** The editor's look is a custom setting other than the shot's original one. */
  editorSlotApplied?: boolean;
  editorCreated?: boolean;
}
