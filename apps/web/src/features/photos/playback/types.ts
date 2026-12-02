export type SceneKind = 'sunset' | 'sea' | 'street' | 'cafe' | 'forest' | 'night' | 'snow';

export type GroupKind = 'burst' | 'bkt' | 'interval';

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

export type ScreenSizeMode = 'fit' | 'native' | 'actual';

export type ViewName =
  | 'single'
  | 'lib'
  | 'picker'
  | 'stack'
  | 'actions'
  | 'compare'
  | 'zoom'
  | 'qpage'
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

/** One of a shot's JPEGs as playback shows it. */
export interface ShotVersion {
  /** AS SHOT, or V1, V2, ... */
  name: string;
  /** Its picture; the shot's own when unset. */
  image?: string;
}

/** A shot's versions, as the editor's library keeps them. */
export interface ShotVersions {
  list: (photo: Photo) => readonly ShotVersion[];
  /** The index of the version the library shows. */
  cover: (photo: Photo) => number;
  /** Every saved version of the shots, newest first. */
  recent: (photos: readonly Photo[]) => readonly { photo: Photo; index: number }[];
  /** How many versions have been saved. */
  saved: (photo: Photo) => number;
  /** Erases the saved versions, with the frame. */
  erase: (photo: Photo) => void;
}

/** A folder on the SD card: its number and its five-character name,
 * 100_FUJI. */
export interface Folder {
  no: number;
  name: string;
}

export interface Photo {
  no: number;
  /** The folder its files are in, by number. */
  folder: number;
  abs: number;
  scene: SceneKind;
  img?: string | number;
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
  /** One of the photo's versions, by index, in RECENT EDITS. */
  version?: number;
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
  layout: LayoutMode;
  railHide: boolean;
  header: boolean;
  vignette: boolean;
  hudStyle: HudStyleMode;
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
  /** Each place's scroll, in LIBRARY_TABS order. */
  scroll: number[];
  pcur: number;
  /** The focus in RECENT EDITS. */
  ecur: number;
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
}

export interface SlotPickState {
  recipe: string;
  cur: number;
  scroll: number;
  back: ViewName;
}

export interface MovieState {
  playing: boolean;
  t: number;
  vol: number;
  /** Playback speed, as a step of MOVIE_SPEEDS. */
  speed: number;
  /** Playing or paused, until ▲ stops it. */
  started: boolean;
  /** Paused by MENU/OK with the volume shown. */
  volume: boolean;
}

export interface PlaybackState {
  view: ViewName;
  disp: 0 | 1 | 2;
  infoPage: number;
  photo: Photo | null;
  inGroup: PhotoGroup | null;
  lib: LibState;
  stack: StackState;
  act: ActionsState;
  rej: RejectsState;
  cmp: CompareState | null;
  zoom: ZoomState | null;
  q: number;
  qScroll: number;
  qFrom: ViewName | null;
  qGroup: PhotoGroup | null;
  /** The drawer's RATING is open: ◀▶ set the stars. */
  qRate: boolean;
  /** DISP/BACK opened the drawer only to rate: putting the stars away
   * lowers it. */
  qRateOnly: boolean;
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
}
