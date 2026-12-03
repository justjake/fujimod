import { histSvg, ICONS, LIBRARY_TABS, sceneHtml } from './icons';
import {
  buildSampleCard,
  dateOf,
  dayLabel,
  dayOf,
  defaultOptions,
  defaultSettings,
  fileKind,
  fmtDur,
  fno,
  hm,
  hms,
  mb,
  sessionHead,
} from './sample-card';
import {
  CUSTOM_SLOTS,
  type CardSettingKey,
  type CardSettings,
  type CustomSlot,
  type DemoOptions,
  type GridItem,
  type HintMap,
  type KeyCode,
  type Photo,
  type PhotoGroup,
  type PlaybackState,
  type Folder,
  type Session,
  type ShotVersion,
  type ShotVersions,
  type UiSnapshot,
  type ViewName,
} from './types';

/** The library's places, in LIBRARY_TABS order. */
const ALL = 0;
const PICKS = 1;
const EDITS = 2;
const DAYS = 3;
const TOOLS = 4;
/** Movie playback speeds, as stock steps them with ◀▶ while playing. */
const MOVIE_SPEEDS = [1, 2, 4, 8];
/** Frames a paused movie steps by with ◀▶. */
const MOVIE_FRAME = 1 / 30;

export interface ListRow {
  label: string;
  value?: string;
  cls?: string;
  dim?: boolean;
  noChev?: boolean;
  k?: CardSettingKey;
  a?: string;
  sec?: string;
}

interface SectionEntry {
  head: string;
  right: string;
  items: GridItem[];
  day?: number;
  count?: number;
}

interface GridMetrics {
  cols: number;
  gap: number;
  pad: number;
  cw: number;
  ch: number;
  layers: boolean;
  lift: number;
  pitch: number;
  small: boolean;
  tiny: boolean;
}

interface GridLayoutRow {
  head?: SectionEntry;
  items?: GridItem[];
  y: number;
  idx0?: number;
}

interface GridLayout {
  rows: GridLayoutRow[];
  height: number;
}

export interface SettingOption<T extends string | number = string | number> {
  v: T;
  label: string;
}

export interface SettingSpec {
  title: string;
  opts: SettingOption[];
}

interface RenderSnapshot {
  cols: number | null;
  view: ViewName;
  photo: Photo | null;
  inGroup: PhotoGroup | null;
  tab: number;
  disp: 0 | 1 | 2;
  infoPage: number;
  z: number | null;
  movie: boolean;
  ca: Photo | null;
  cb: Photo | null;
  rowKey: string;
}

interface GestureState {
  kind: 'tap' | 'swipe' | 'pan' | 'cpan' | 'scroll' | 'flick' | 'pinch' | 'done';
  x0: number;
  y0: number;
  dx: number;
  dy: number;
  vx: number;
  px: number;
  pt: number;
  target: EventTarget | null;
  lp?: ReturnType<typeof setTimeout>;
  prev?: HTMLDivElement;
  next?: HTMLDivElement;
  els?: HTMLElement[];
  sc?: HTMLElement;
  d0?: number;
  m0?: { x: number; y: number };
  r?: number;
  m?: { x: number; y: number };
  fired?: boolean;
  zs?: HTMLElement | null;
}

const MULTI_KEYS: readonly CardSettingKey[] = [
  'gap',
  'keyMode',
  'cols',
  'thumb',
  'spacing',
  'info',
  'heads',
  'order',
];

const EASE = 'transform .18s cubic-bezier(.2,.8,.2,1)';

const clampC = (v: number, z: number): number =>
  Math.min(1 - 1 / (2 * z), Math.max(1 / (2 * z), v));

export const KEYMAP: Readonly<Record<string, KeyCode>> = {
  ArrowUp: 'up',
  ArrowDown: 'down',
  ArrowLeft: 'left',
  ArrowRight: 'right',
  Enter: 'ok',
  Escape: 'back',
  Backspace: 'back',
  '[': 'rl',
  ']': 'rr',
  r: 'rp',
  R: 'rp',
  ',': 'fl',
  '.': 'fr',
  '<': 'fl',
  '>': 'fr',
  q: 'q',
  Q: 'q',
  f: 'fn',
  F: 'fn',
  a: 'ael',
  A: 'ael',
  s: 'afl',
  S: 'afl',
  Delete: 'erase',
  x: 'erase',
  X: 'erase',
  p: 'play',
  P: 'play',
};

export class PlaybackEngine {
  photos: Photo[] = [];
  groups: PhotoGroup[] = [];
  liveSlots: Record<CustomSlot, string> = {
    C1: '',
    C2: '',
    C3: '',
    C4: '',
    C5: '',
    C6: '',
    C7: '',
  };
  S: CardSettings = defaultSettings();
  OPT: DemoOptions = defaultOptions();
  st!: PlaybackState;
  M: Session[] = [];

  private screenEl: HTMLDivElement | null = null;
  private viewEl: HTMLDivElement | null = null;
  private toastEl: HTMLDivElement | null = null;
  private onChange: ((snap: UiSnapshot) => void) | null = null;

  private toastTimer: ReturnType<typeof setTimeout> | undefined;
  private toastSeq = 0;
  private rowBarAnim = false;
  private badgePopPhoto: Photo | null = null;
  private scrollCarry = 0;
  private rollPrev: Record<string, { ctx: unknown; i: number }> = {};
  private ringPrev: Record<string, { ctx: unknown; x: number; y: number }> = {};
  private rollSkip = false;
  private rollFreeze = false;
  private groupFlip: {
    focusScreenY: number;
    byPhoto: Map<Photo, { x: number; y: number }>;
    byGroup: Map<PhotoGroup, { x: number; y: number }>;
    heads: number[];
    expanding: boolean;
  } | null = null;
  private lastRej: { p: Photo; rejected: boolean; picked: boolean } | null = null;
  private seenTips = new Set<string>();
  private movieTimer: ReturnType<typeof setInterval> | undefined;
  private olds: HTMLDivElement[] = [];
  private oldTimers: ReturnType<typeof setTimeout>[] = [];
  private preloaded: HTMLImageElement[] = [];
  private preloadTimer: ReturnType<typeof setTimeout> | undefined;

  // Pointer/gesture state
  private ptrs = new Map<number, { x: number; y: number }>();
  private G: GestureState | null = null;
  private busy = false;
  private lastTap: { t: number; x: number; y: number } | null = null;
  private tapTimer: ReturnType<typeof setTimeout> | undefined;
  private cleanups: (() => void)[] = [];

  /** Shows a Notice in the kit instead of the engine's own toast. */
  onNotice: ((text: string) => void) | null = null;
  /** EDIT on a frame opens the editor on it. */
  onEdit: ((photo: Photo) => void) | null = null;
  /** The SD card's folders. */
  folders: Folder[] = [];

  /** Shows a frame in single view, as a choice from beside the screen. */
  showPhoto(p: Photo): void {
    this.act(() => {
      this.stopMovie();
      this.st.photo = p;
      this.st.inGroup = null;
      this.st.view = 'single';
      this.st.disp = 0;
    });
  }

  /** Draws again after a change made from beside the screen: marks,
   * folders, erasing. */
  changed(): void {
    this.refresh();
    if (this.st.photo?.erased) {
      const live = this.live();
      this.st.photo = live.at(-1) ?? null;
    }
    this.render();
  }

  /** Erases frames chosen beside the screen, as ERASE on each would:
   * protected frames stay, and a frame's saved versions stay unless
   * `withVersions`. Returns how many were erased. */
  eraseFrames(ps: readonly Photo[], withVersions: boolean): number {
    let n = 0;
    for (const p of ps) {
      if (p.protect || p.erased) continue;
      if (!withVersions && this.versions?.saved(p)) {
        p.raw = false;
        p.jpeg = false;
      } else {
        if (withVersions) this.versions?.erase(p);
        this.removePhoto(p);
      }
      n++;
    }
    this.changed();
    return n;
  }

  /** A shot's cover picture, filling its box. */
  picture(p: Photo, version?: number): string {
    return this.scene(p, 'position:absolute;inset:0;overflow:hidden', false, version);
  }

  /** VERSIONS on a frame opens its versions view. */
  onVersions: ((photo: Photo) => void) | null = null;
  /** The front dial on THIS FRAME, toward VERSION: the version shown. */
  onVersionScope: ((photo: Photo, index: number) => void) | null = null;
  /** A shot's versions, when it has been edited. */
  versions: ShotVersions | null = null;

  /** Whether Q on the frame has a VERSION scope: it has versions besides
   * the one shown. */
  hasVersionScope(p: Photo): boolean {
    return p.type !== 'movie' && this.versionList(p).length > 1 && Boolean(this.onVersionScope);
  }
  /** The version single view shows of each shot, until the front dial moves
   * it; the cover otherwise. */
  private shownVersion = new Map<Photo, number>();

  private versionList(p: Photo): readonly ShotVersion[] {
    return this.versions?.list(p) ?? [];
  }

  /** The index of the version single view shows. */
  shownVersionOf(p: Photo): number {
    const list = this.versionList(p);
    const at = this.shownVersion.get(p) ?? this.versions?.cover(p) ?? 0;
    return Math.max(0, Math.min(list.length - 1, at));
  }

  /** Shows a version of the shot in single view. */
  showVersion(p: Photo, index: number): void {
    this.shownVersion.set(p, index);
    this.redraw();
  }

  /** Draws the view again, for a change from outside: a version's picture
   * is ready, or a shot's versions changed. */
  redraw(): void {
    this.render();
  }

  /** The shot's picture: the cover version, or in single view (`whole`) the
   * version shown, the whole of it on the screen; or the version given. */
  private scene(p: Photo, style: string, whole = false, version?: number): string {
    const list = this.versionList(p);
    const at = version ?? (whole ? this.shownVersionOf(p) : (this.versions?.cover(p) ?? 0));
    return sceneHtml(p, style, list[at]?.image, whole);
  }

  /** The version single view shows, after the file number: · V3 OF 8. */
  versionTitle(p: Photo): string {
    const list = this.versionList(p);
    return list.length > 1 ? ` · ${list[this.shownVersionOf(p)].name} OF ${list.length}` : '';
  }

  /** The number of versions, drawn over a thumbnail; or the version's
   * name, where a thumbnail is one version. */
  private versionBadge(p: Photo, version?: number): string {
    const list = this.versionList(p);
    if (version !== undefined)
      return `<div class="badge" style="position:absolute;right:4px;bottom:4px">${ICONS.versions('#fff', 15)}<span>${list[version]?.name ?? ''}</span></div>`;
    const n = list.length;
    return n > 1
      ? `<div class="badge" style="position:absolute;right:4px;bottom:4px">${ICONS.versions('#fff', 15)}<span>${n}</span></div>`
      : '';
  }

  constructor(initialPpi = 96, onChange?: (snap: UiSnapshot) => void) {
    this.OPT = defaultOptions(initialPpi);
    this.onChange = onChange ?? null;
    this.build();
  }

  build(): void {
    this.stopMovie();
    const data = buildSampleCard();
    this.photos = data.photos;
    this.groups = data.groups;
    this.liveSlots = data.liveSlots;
    this.folders = data.folders;
    this.S = defaultSettings();
    this.st = {
      view: 'single',
      disp: 0,
      infoPage: 0,
      photo: null,
      inGroup: null,
      lib: {
        tab: 0,
        ptab: 0,
        cur: 0,
        rail: false,
        prail: false,
        cols: 4,
        pcols: null,
        scroll: [0, 0, 0, 0, 0],
        pcur: 0,
        ecur: 0,
        dcur: 0,
        scur: 0,
        pickHeld: null,
      },
      stack: { g: null, cur: 0, scroll: 0, from: 'single' },
      act: { g: null, cur: 0, scroll: 0, from: 'single', frame: null },
      rej: { cur: 0, scroll: 0, from: 'lib' },
      cmp: null,
      zoom: null,
      q: 0,
      qScroll: 0,
      qFrom: null,
      qGroup: null,
      qRate: false,
      qRateOnly: false,
      pick: null,
      slot: null,
      menu: 0,
      er: { cur: 0, from: 'single', p: null, g: null },
      purge: 0,
      purgeFrom: null,
      movie: { playing: false, t: 0, vol: 6, speed: 0, started: false, volume: false },
    };
    this.rollPrev = {};
    this.ringPrev = {};
    this.groupFlip = null;
    this.lastRej = null;
    this.seenTips.clear();
    this.refresh();
    const last = this.chrono().at(-1);
    const intro = this.live().find((p) => p.img === 16);
    this.st.photo = intro ?? (last ? this.itemPhoto(last) : null);
    this.st.lib.pcur = Math.max(0, this.live().filter((p) => p.picked).length - 1);
  }

  /** Render initial view HTML string (usable during SSR before mount). */
  initialHtml(): string {
    return this.renderViewHtml(this.st.view);
  }

  snapshot(): UiSnapshot {
    const p = this.st.photo;
    return {
      options: { ...this.OPT },
      settings: { ...this.S },
      hints: this.currentHints(),
      view: this.st.view,
      inGroup: Boolean(this.st.inGroup),
      onGroup: Boolean(p?.group && this.gOn(p.group)),
      disp: this.st.disp,
      libTab: this.st.lib.tab,
      rejectCount: this.rejects().length,
      compareZoom: this.st.cmp?.z ?? 1,
    };
  }

  /** Jump back to a specific photo in single view (used by guided tour cleanup). */
  focusPhoto(p: Photo | null): void {
    this.stopMovie();
    this.st.view = 'single';
    this.st.disp = 0;
    this.st.inGroup = null;
    if (p && !p.erased) {
      this.st.photo = p.group && this.gOn(p.group) ? this.keyOf(p.group) : p;
    } else {
      this.focusPrimaryBurst();
      return;
    }
    this.render('a-fade');
  }

  /** Return signed ▶ (+)/◀ (-) step count from current photo to target photo in navList(). */
  stepsToPhoto(target: Photo | null): number {
    if (!target || target.erased || !this.st.photo) return 0;
    const list = this.navList();
    const fromIdx = this.itemIndexOf(this.st.photo, list);
    const toIdx = this.itemIndexOf(target, list);
    if (fromIdx < 0 || toIdx < 0) return 0;
    return toIdx - fromIdx;
  }

  /** Return signed ▶ (+)/◀ (-) step count from current photo to a scene prefix in navList(). */
  stepsToScene(prefix: string): number {
    const match = this.live().find((p) => String(p.img ?? '').startsWith(prefix));
    return this.stepsToPhoto(match ?? null);
  }

  /** Jump to a sample scene/group by image prefix (e.g. 'ot', 'pb', 'iv', 'ol', 'dg'). */
  focusScene(prefix: string): void {
    this.stopMovie();
    const match = this.live().find((p) => String(p.img ?? '').startsWith(prefix));
    if (!match) {
      this.focusPrimaryBurst();
      return;
    }
    this.st.view = 'single';
    this.st.disp = 0;
    this.st.inGroup = null;
    this.st.photo = match.group && this.gOn(match.group) ? this.keyOf(match.group) : match;
    this.render('a-fade');
  }

  /** Jump back to the primary burst in single view (used by guided tour actions). */
  focusPrimaryBurst(): void {
    this.stopMovie();
    const rev = [...this.groups].reverse();
    const burst =
      rev.find((g) => this.gOn(g) && g.kind === 'burst') ?? rev.find((g) => this.gOn(g));
    this.st.view = 'single';
    this.st.disp = 0;
    this.st.inGroup = null;
    if (burst) {
      this.st.photo = this.keyOf(burst);
    }
    this.render('a-fade');
  }

  private tipOnce(id: string, msg: string): void {
    if (this.seenTips.has(id)) return;
    this.seenTips.add(id);
    this.toast(msg, 2800);
  }

  private emit(): void {
    this.onChange?.(this.snapshot());
  }

  /** Draws into `drawEl` and answers touches anywhere in `screenEl`, which
   * holds it and the kit's drawings over it. */
  mount(screenEl: HTMLDivElement, drawEl: HTMLDivElement = screenEl): void {
    this.unmount();
    this.screenEl = screenEl;
    drawEl.innerHTML = '<div class="view"></div><div class="toast" role="status"></div>';
    this.viewEl = drawEl.firstElementChild as HTMLDivElement;
    this.toastEl = drawEl.lastElementChild as HTMLDivElement;

    const onDown = (e: PointerEvent) => {
      if (this.busy || (e.pointerType === 'mouse' && e.button !== 0)) return;
      try {
        screenEl.setPointerCapture(e.pointerId);
      } catch {
        /* synthetic events */
      }
      const p = this.loc(e);
      this.ptrs.set(e.pointerId, p);
      if (this.ptrs.size === 1) {
        const g: GestureState = {
          kind: 'tap',
          x0: p.x,
          y0: p.y,
          dx: 0,
          dy: 0,
          vx: 0,
          px: p.x,
          pt: performance.now(),
          target: e.target,
        };
        this.G = g;
        g.lp = setTimeout(() => {
          if (this.G === g && g.kind === 'tap' && this.ptrs.size === 1) {
            g.kind = 'done';
            this.longPress(g.target);
          }
        }, 550);
      } else if (this.ptrs.size === 2) {
        if (this.G?.lp) clearTimeout(this.G.lp);
        this.startPinch();
      }
    };

    const onMove = (e: PointerEvent) => {
      if (!this.ptrs.has(e.pointerId) || !this.G) return;
      const p = this.loc(e);
      this.ptrs.set(e.pointerId, p);
      if (this.G.kind === 'pinch') {
        this.movePinch();
        return;
      }
      if (this.G.kind === 'done' || this.ptrs.size > 1) return;
      const now = performance.now();
      if (now > this.G.pt) {
        this.G.vx = (p.x - this.G.px) / (now - this.G.pt);
        this.G.px = p.x;
        this.G.pt = now;
      }
      this.G.dx = p.x - this.G.x0;
      this.G.dy = p.y - this.G.y0;
      if (this.G.kind === 'tap' && Math.hypot(this.G.dx, this.G.dy) > 10) {
        if (this.G.lp) clearTimeout(this.G.lp);
        this.startDrag();
      }
      if (this.G.kind !== 'tap') this.moveDrag();
    };

    const onEnd = (e: PointerEvent) => {
      if (!this.ptrs.has(e.pointerId)) return;
      this.ptrs.delete(e.pointerId);
      if (!this.G) return;
      const g = this.G;
      if (g.lp) clearTimeout(g.lp);
      if (g.kind === 'pinch') {
        this.endPinch();
        this.G = this.ptrs.size
          ? { kind: 'done', x0: 0, y0: 0, dx: 0, dy: 0, vx: 0, px: 0, pt: 0, target: null }
          : null;
        return;
      }
      if (g.kind === 'done') {
        if (!this.ptrs.size) this.G = null;
        return;
      }
      this.G = null;
      if (e.type === 'pointercancel') {
        if (g.kind === 'swipe') {
          g.prev?.remove();
          g.next?.remove();
        }
        this.render('');
        return;
      }
      if (g.kind === 'tap') this.onTap(g.x0, g.y0, g.target);
      else {
        this.G = g;
        this.endDrag();
        this.G = null;
      }
    };

    const prevent = (e: Event) => e.preventDefault();
    screenEl.addEventListener('pointerdown', onDown);
    screenEl.addEventListener('pointermove', onMove);
    screenEl.addEventListener('pointerup', onEnd);
    screenEl.addEventListener('pointercancel', onEnd);
    screenEl.addEventListener('dragstart', prevent);
    screenEl.addEventListener('contextmenu', prevent);

    this.cleanups = [
      () => screenEl.removeEventListener('pointerdown', onDown),
      () => screenEl.removeEventListener('pointermove', onMove),
      () => screenEl.removeEventListener('pointerup', onEnd),
      () => screenEl.removeEventListener('pointercancel', onEnd),
      () => screenEl.removeEventListener('dragstart', prevent),
      () => screenEl.removeEventListener('contextmenu', prevent),
    ];

    this.render('');
    this.preloadImages();
  }

  private preloadImages(): void {
    if (typeof Image === 'undefined') return;
    if (this.preloadTimer) clearTimeout(this.preloadTimer);
    this.preloaded = [];

    const seen = new Set<string>();
    const wave1: string[] = [];
    const wave2: string[] = [];

    const addUrl = (p: Photo | null | undefined, out: string[]) => {
      if (!p || p.img === undefined) return;
      const url = `/features/playback/img/${p.img}.webp`;
      if (seen.has(url)) return;
      seen.add(url);
      out.push(url);
    };

    // Prioritize cover frames radiating outward from the landing photo so scrolling feels instant
    const items = this.navList();
    const curIdx = this.st.photo ? Math.max(0, this.itemIndexOf(this.st.photo, items)) : 0;
    for (let d = 0; d < items.length; d++) {
      if (curIdx + d < items.length) addUrl(this.itemPhoto(items[curIdx + d]), wave1);
      if (d > 0 && curIdx - d >= 0) addUrl(this.itemPhoto(items[curIdx - d]), wave1);
    }
    // Then warm all remaining burst / interval sibling frames in the background
    for (const p of this.photos) addUrl(p, wave2);

    const warm = (urls: readonly string[]) => {
      for (const url of urls) {
        const img = new Image();
        img.decoding = 'async';
        img.src = url;
        if (typeof img.decode === 'function') {
          void img.decode().catch(() => {
            /* ignore decode errors in jsdom or cancelled loads */
          });
        }
        this.preloaded.push(img);
      }
    };

    warm(wave1);
    this.preloadTimer = setTimeout(() => {
      this.preloadTimer = undefined;
      warm(wave2);
    }, 250);
  }

  unmount(): void {
    this.stopMovie();
    this.clearToast();
    this.dropOld();
    if (this.preloadTimer) {
      clearTimeout(this.preloadTimer);
      this.preloadTimer = undefined;
    }
    this.preloaded = [];
    if (this.tapTimer) clearTimeout(this.tapTimer);
    if (this.G?.lp) clearTimeout(this.G.lp);
    this.cleanups.forEach((fn) => fn());
    this.cleanups = [];
    this.ptrs.clear();
    this.G = null;
    this.screenEl = null;
    this.viewEl = null;
    this.toastEl = null;
  }

  /* ---------- public controls API ---------- */

  press(k: KeyCode): void {
    this.act(() => this.handleKey(this.st.view, k));
  }

  setOption<K extends keyof DemoOptions>(k: K, val: DemoOptions[K]): void {
    this.OPT[k] = val;
    this.OPT.vignette = this.OPT.hudStyle === 'scrim';
    if (k === 'layout') {
      this.st.lib.rail = false;
      this.applyOpts(true);
    } else if (k === 'railHide') {
      this.applyOpts(true);
    } else if (k === 'hudStyle') {
      this.applyOpts('single');
    } else if (k === 'screenSize' || k === 'cssPpi') {
      this.emit();
    } else {
      this.applyOpts(false);
    }
  }

  setGridSetting<K extends CardSettingKey>(k: K, val: CardSettings[K]): void {
    this.setSetting(k, val);
    this.applyOpts(true, this.st.view === 'lib' && this.st.lib.tab <= 1 ? null : 0);
  }

  reset(): void {
    this.stopMovie();
    this.OPT.layout = 'tabs';
    this.OPT.railHide = false;
    this.OPT.hudStyle = 'soft';
    this.OPT.vignette = false;
    this.OPT.screenSize = 'fit';
    this.build();
    this.render('a-fade');
  }

  private applyOpts(toLib: boolean | 'single', tab?: number | null): void {
    this.snapCols();
    if (tab != null) {
      this.stopMovie();
      this.openLib(tab);
    } else if (toLib === 'single') {
      this.st.view = 'single';
      this.st.disp = 0;
    } else if (toLib && this.st.view !== 'lib') {
      this.stopMovie();
      this.openLib(0);
    }
    this.render('a-fade');
  }

  /* ---------- model helpers ---------- */

  live(): Photo[] {
    return this.photos.filter((p) => !p.erased);
  }

  gFrames(g: PhotoGroup): Photo[] {
    return g.frames.filter((p) => !p.erased);
  }

  gOn(g: PhotoGroup): boolean {
    return this.S.grouped && !g.ungrouped && this.S[g.setting] && this.gFrames(g).length > 1;
  }

  liveSlotOf(recipe: string): CustomSlot | '' {
    if (!recipe) return '';
    return CUSTOM_SLOTS.find((k) => this.liveSlots[k] === recipe) ?? '';
  }

  keyOf(g: PhotoGroup): Photo {
    const fr = this.gFrames(g);
    if (g.key && !g.key.erased) return g.key;
    if (this.S.keyMode === 'FIRST PICK') {
      const pk = fr.find((p) => p.picked);
      if (pk) return pk;
    }
    if (this.S.keyMode === 'MIDDLE') return fr[Math.floor(fr.length / 2)];
    return fr[0];
  }

  refresh(): void {
    const ps = this.live();
    const sessions: Session[] = [];
    let cur: Session | null = null;
    let last = -1e12;
    for (const p of ps) {
      if (p.abs - last > this.S.gap * 60 || !cur) {
        cur = { items: [], photos: [], start: 0, end: 0, count: 0 };
        sessions.push(cur);
      }
      cur.photos.push(p);
      last = p.abs;
    }
    const seen = new Set<PhotoGroup>();
    for (const s of sessions) {
      for (const p of s.photos) {
        if (p.group && this.gOn(p.group)) {
          if (seen.has(p.group)) continue;
          seen.add(p.group);
          s.items.push({ stack: p.group });
        } else {
          s.items.push({ photo: p });
        }
      }
      s.start = s.photos[0].abs;
      s.end = s.photos[s.photos.length - 1].abs;
      s.count = s.photos.length;
    }
    this.M = sessions;
  }

  chrono(): GridItem[] {
    return this.M.flatMap((s) => s.items);
  }

  navList(): GridItem[] {
    return this.S.order === 'TOP' ? [...this.chrono()].reverse() : this.chrono();
  }

  itemPhoto(it: GridItem): Photo {
    if (it.stack) return this.keyOf(it.stack);
    if (it.photo) return it.photo;
    throw new Error('Empty GridItem');
  }

  itemIndexOf(p: Photo | null, list: readonly GridItem[]): number {
    if (!p) return -1;
    return list.findIndex(
      (it) => it.photo === p || (it.stack !== undefined && it.stack === p.group),
    );
  }

  rejects(): Photo[] {
    return this.live().filter((p) => p.rejected && !p.protect);
  }

  /* ---------- toast ---------- */

  toast(text: string, ms = 1350): void {
    this.toastSeq++;
    if (this.onNotice) {
      this.onNotice(text);
      return;
    }
    if (!this.toastEl) return;
    this.toastEl.textContent = text;
    this.toastEl.classList.add('show');
    if (this.toastTimer) clearTimeout(this.toastTimer);
    this.toastTimer = setTimeout(() => {
      this.toastEl?.classList.remove('show');
    }, ms);
  }

  clearToast(): void {
    if (this.toastTimer) clearTimeout(this.toastTimer);
    this.toastEl?.classList.remove('show');
  }

  /* ---------- shared HTML render helpers ---------- */

  private titleHtml(t: string, right = ''): string {
    return `<div class="title"><div class="t">${t}</div>${right}</div>`;
  }

  private pgHtml(a: number, b: number): string {
    return `<div class="pg"><b>${a}</b><i>/${b}</i></div>`;
  }

  private fCls(on: boolean): string {
    return on ? (this.rowBarAnim ? ' f bmv' : ' f') : '';
  }

  private rowsHtml(list: readonly ListRow[], cur: number, size?: number): string {
    return list
      .map(
        (r, i) =>
          `<div data-i="${i}" class="row${this.fCls(i === cur)}${r.dim ? ' dim' : ''}" style="${size ? `font-size:${size}px` : ''}"><span>${r.label}</span><span class="val"><span class="${r.cls ?? ''}">${r.value ?? ''}</span>${r.noChev ? '' : ICONS.chev}</span></div>`,
      )
      .join('');
  }

  private barHtml(items: readonly (readonly [string, string])[]): string {
    return `<div class="bar">${items
      .map(
        ([k, t], i) =>
          `<div class="${i === items.length - 1 && items.length > 2 ? 'end' : ''}"><span class="k">${k}</span>${t}</div>`,
      )
      .join('')}</div>`;
  }

  private marksHtml(p: Photo): string {
    const pop = p === this.badgePopPhoto ? ' bpop' : '';
    if (p.rejected) return `<span class="rej${pop}" aria-label="Reject">${ICONS.x()}</span>`;
    if (p.picked) return `<span class="pick${pop}" aria-label="Picked">${ICONS.check()}</span>`;
    return '';
  }

  private starsHtml(n: number): string {
    let h = '';
    for (let i = 1; i <= 5; i++) h += ICONS.star(i <= n);
    return `<span style="display:inline-flex;gap:3px" aria-label="Rated ${n} of 5">${h}</span>`;
  }

  private scrolledAttr(oldTop: number, newTop: number): string {
    const dy = newTop - oldTop + this.scrollCarry;
    this.scrollCarry = 0;
    return dy ? ` sc scrolly" style="--dy:${dy}px;` : ' sc" style="';
  }

  private rollStrip(
    key: string,
    ctx: unknown,
    xs: readonly number[],
    i: number,
    cx: number,
    inner: string,
  ): string {
    const pr = this.rollPrev[key];
    let d = 0;
    if (!this.rollFreeze) {
      if (!this.rollSkip && pr && pr.ctx === ctx && pr.i !== i && xs[pr.i] !== undefined) {
        d = (xs[i] ?? 0) - xs[pr.i];
      }
      this.rollPrev[key] = { ctx, i };
    }
    return `<div style="position:absolute;left:0;top:0;transform:translateX(${cx - (xs[i] ?? 0)}px)"><div class="${d ? 'rollmv' : ''}" style="position:relative;--rx:${d}px">${inner}</div></div>`;
  }

  private ringAt(key: string, ctx: unknown, x: number, y: number, w: number, h: number): string {
    const pr = this.ringPrev[key];
    let dx = 0;
    let dy = 0;
    if (!this.rollFreeze) {
      if (!this.rollSkip && pr && pr.ctx === ctx && (pr.x !== x || pr.y !== y)) {
        dx = pr.x - x;
        dy = pr.y - y;
      }
      this.ringPrev[key] = { ctx, x, y };
    }
    return `<div class="ring${dx || dy ? ' rmv' : ''}" style="left:${x - 5}px;top:${y - 5}px;right:auto;bottom:auto;width:${w + 10}px;height:${h + 10}px;--fx:${dx}px;--fy:${dy}px;z-index:3"></div>`;
  }

  private groupRoll(
    fr: readonly Photo[],
    i: number,
    key: Photo,
    top: number,
    W: number,
    H: number,
    P: number,
  ): string {
    const xs = fr.map((_, j) => j * P);
    const inner = fr
      .map(
        (f, j) =>
          `<div data-j="${j}" class="rth${j === i ? ' cur' : ''}" style="left:${xs[j]}px;width:${W}px;height:${H}px">${this.scene(f, 'inset:0')}${f.picked ? '<div style="position:absolute;right:2px;top:2px;width:7px;height:7px;border-radius:50%;background:#26ba7b;box-shadow:0 0 0 1px rgba(0,0,0,.65)"></div>' : ''}${f.rejected ? '<div style="position:absolute;right:2px;top:2px;width:7px;height:7px;border-radius:50%;background:#e0444e;box-shadow:0 0 0 1px rgba(0,0,0,.65)"></div>' : ''}${f === key ? `<div style="position:absolute;left:2px;top:1px;filter:drop-shadow(0 1px 2px rgba(0,0,0,.85))">${ICONS.key(11)}</div>` : ''}</div>`,
      )
      .join('');
    return `<div class="abs strip rollbox" style="left:0;top:${top}px;width:720px;height:${H + 16}px">${this.rollStrip('group', this.st.inGroup, xs, i, 360 - W / 2, inner)}</div>`;
  }

  private canvasBg(): string {
    return '<div class="abs bgcanvas" style="inset:0;background:var(--k-page)"></div>';
  }

  private dotHtml(c: string): string {
    return `<span style="display:inline-block;width:9px;height:9px;border-radius:50%;background:${c};box-shadow:0 1px 2px rgba(0,0,0,.65),inset 0 0 0 1px rgba(255,255,255,.22)"></span>`;
  }

  private scrollFor(y: number, h: number, scroll: number, view: number): number {
    if (y - 10 < scroll) return Math.max(0, y - 46);
    if (y + h + 12 > scroll + view) return y + h + 12 - view;
    return scroll;
  }

  /* ---------- settings & grid helpers ---------- */

  private levels(): number[] {
    return this.OPT.gridTiers === '4step' ? [3, 4, 6, 9] : [3, 4, 5, 6, 8, 10, 12];
  }

  private colChoices(): number[] {
    return this.OPT.gridTiers === '4step' ? [3, 4, 6] : [3, 4, 5, 6];
  }

  private snapCols(): void {
    const lv = this.levels();
    const cc = this.colChoices();
    if (!cc.includes(this.S.cols)) {
      this.S.cols = cc.reduce((a, b) =>
        Math.abs(b - this.S.cols) < Math.abs(a - this.S.cols) ? b : a,
      );
    }
    if (!lv.includes(this.st.lib.cols)) {
      this.st.lib.cols = lv.reduce((a, b) =>
        Math.abs(b - this.st.lib.cols) < Math.abs(a - this.st.lib.cols) ? b : a,
      );
    }
    if (this.st.lib.cols < this.S.cols) this.st.lib.cols = this.S.cols;
  }

  private hideTabs(): boolean {
    return this.OPT.railHide && this.st.lib.tab !== TOOLS;
  }

  private filmOn(tab: number): boolean {
    return this.OPT.layout === 'film' && (tab === 0 || tab === 1);
  }

  private geo(): { x: number; w: number; top: number; h: number; title: boolean } {
    if (this.OPT.layout === 'tabs') {
      const top = this.hideTabs() ? 0 : 48;
      return { x: 0, w: 720, top, h: 480 - top, title: false };
    }
    const x = this.hideTabs() ? 0 : 76;
    const top = this.OPT.header ? 48 : 0;
    return { x, w: 720 - x, top, h: 480 - top, title: this.OPT.header };
  }

  private gm(w: number, cols: number): GridMetrics {
    const sp = this.S.spacing;
    const gap = sp === 'WIDE' ? 12 : sp === 'TIGHT' ? 4 : 1;
    const pad = sp === 'WIDE' ? 16 : sp === 'TIGHT' ? 4 : 0;
    const cw = (w - 2 * pad - gap * (cols - 1)) / cols;
    const ch = this.S.thumb === '1:1' ? cw : cw / 1.5;
    const layers = sp === 'WIDE' && cw >= 90;
    return {
      cols,
      gap,
      pad,
      cw,
      ch,
      layers,
      lift: layers ? 6 : 0,
      pitch: ch + gap + (layers ? 6 : 0),
      small: cw < 100,
      tiny: cw < 64,
    };
  }

  private gridLayout(sections: readonly SectionEntry[], g: GridMetrics): GridLayout {
    const div = this.S.heads !== 'OFF';
    const out: GridLayoutRow[] = [];
    let y = div ? 0 : g.pad;
    let idx = 0;
    const secs: readonly SectionEntry[] = div
      ? sections
      : [{ head: '', right: '', items: sections.flatMap((s) => s.items) }];
    for (const s of secs) {
      if (div) {
        out.push({ head: s, y });
        y += 40;
      }
      for (let i = 0; i < s.items.length; i += g.cols) {
        out.push({ items: s.items.slice(i, i + g.cols), y, idx0: idx });
        idx += Math.min(g.cols, s.items.length - i);
        y += g.pitch;
      }
    }
    return { rows: out, height: y };
  }

  private gridPos(
    layout: GridLayout,
    cur: number,
  ): { r: number; c: number; rows: GridLayoutRow[] } {
    const rs = layout.rows.filter((row) => row.items !== undefined);
    for (let r = 0; r < rs.length; r++) {
      const idx0 = rs[r].idx0 ?? 0;
      const len = rs[r].items?.length ?? 0;
      if (cur < idx0 + len) return { r, c: cur - idx0, rows: rs };
    }
    return { r: 0, c: 0, rows: rs };
  }

  private gridMove(layout: GridLayout, cur: number, k: KeyCode): number {
    const { r, c, rows: rs } = this.gridPos(layout, cur);
    const lastRow = rs.at(-1);
    const total = lastRow ? (lastRow.idx0 ?? 0) + (lastRow.items?.length ?? 0) : 0;
    if (k === 'right') return Math.min(total - 1, cur + 1);
    if (k === 'left') return Math.max(0, cur - 1);
    if (k === 'down' && r < rs.length - 1) {
      const next = rs[r + 1];
      return (next.idx0 ?? 0) + Math.min(c, (next.items?.length ?? 1) - 1);
    }
    if (k === 'up' && r > 0) {
      const prev = rs[r - 1];
      return (prev.idx0 ?? 0) + Math.min(c, (prev.items?.length ?? 1) - 1);
    }
    return cur;
  }

  private libSections(): SectionEntry[] {
    const top = this.S.order === 'TOP';
    const base = top ? [...this.M].reverse() : this.M;
    const ss: SectionEntry[] = base.map((s) => ({
      head: sessionHead(s),
      right: `${s.count}`,
      items: top ? [...s.items].reverse() : s.items,
      day: dayOf(s.start),
      count: s.count,
    }));
    const byDay =
      this.S.heads === 'DAY' ||
      (this.OPT.gridTiers === '4step' && this.st.lib.cols >= 9 && this.S.heads === 'SESSION');
    if (!byDay) return ss;
    const out: SectionEntry[] = [];
    for (const s of ss) {
      const l = out.at(-1);
      if (l && l.day === s.day) {
        l.items = l.items.concat(s.items);
        l.count = (l.count ?? 0) + (s.count ?? 0);
        l.right = `${l.count}`;
      } else {
        out.push({ ...s, head: dayLabel(s.day ?? 28) });
      }
    }
    return out;
  }

  libFlat(): GridItem[] {
    return this.libSections().flatMap((s) => s.items);
  }

  /** Whether a place of the library is a grid of frames. */
  private gridTab(tab: number): boolean {
    return tab === ALL || tab === PICKS || tab === EDITS;
  }

  private gridSections(tab: number): SectionEntry[] {
    return tab === ALL
      ? this.libSections()
      : tab === PICKS
        ? this.picksSections()
        : this.editsSections();
  }

  private gridCur(tab: number): number {
    const L = this.st.lib;
    return tab === ALL ? L.cur : tab === PICKS ? L.pcur : L.ecur;
  }

  private setGridCur(tab: number, v: number): void {
    const L = this.st.lib;
    if (tab === ALL) L.cur = v;
    else if (tab === PICKS) L.pcur = v;
    else L.ecur = v;
  }

  /** RECENT EDITS: every saved version, newest first. */
  private editsSections(): SectionEntry[] {
    const recent = this.versions?.recent(this.live()) ?? [];
    return [
      {
        head: 'SAVED VERSIONS, NEWEST FIRST',
        right: `${recent.length}`,
        items: recent.map((r) => ({ photo: r.photo, version: r.index })),
      },
    ];
  }

  private picksSections(): SectionEntry[] {
    const pickedLive = this.live().filter((p) => p.picked);
    const curPicks = this.S.order === 'TOP' ? [...pickedLive].reverse() : pickedLive;
    let ps = curPicks;
    if (this.OPT.cullFlow && this.st.view === 'lib' && this.st.lib.tab === 1) {
      if (!this.st.lib.pickHeld) this.st.lib.pickHeld = curPicks.slice();
      const kept = this.st.lib.pickHeld.filter((p) => !p.erased);
      curPicks.forEach((p) => {
        if (!kept.includes(p)) kept.unshift(p);
      });
      this.st.lib.pickHeld = kept;
      ps = kept;
    }
    const np = ps.filter((p) => p.picked).length;
    const sub =
      ps.length > np
        ? `PICKED · ${ps.length - np} UNPICKED HELD UNTIL EXIT`
        : this.S.order === 'TOP'
          ? 'PICKED, NEWEST FIRST'
          : 'PICKED, NEWEST AT BOTTOM';
    return [
      { head: sub, right: `${np}`, items: ps.map((p) => ({ photo: p, unpicked: !p.picked })) },
    ];
  }

  private groupRows(): PhotoGroup[] {
    return this.groups
      .filter((g) => this.gFrames(g).length > 0)
      .sort((a, b) => b.frames[0].abs - a.frames[0].abs);
  }

  private daysWithPhotos(): number[] {
    return [...new Set(this.live().map((p) => dayOf(p.abs)))].sort((a, b) => a - b);
  }

  private sessionRows(): Session[] {
    return [...this.M].reverse();
  }

  /** Zooms out of the grid to the calendar, on the day of `p`. */
  private toCalendar(p: Photo): void {
    const L = this.st.lib;
    L.tab = DAYS;
    L.rail = false;
    L.pickHeld = null;
    L.dcur =
      this.OPT.daysView === 'sessions'
        ? Math.max(
            0,
            this.sessionRows().findIndex((s) => s.photos.includes(p)),
          )
        : Math.max(0, this.daysWithPhotos().indexOf(dayOf(p.abs)));
  }

  settingSpec(k: CardSettingKey): SettingSpec | null {
    if (k === 'cols')
      return {
        title: 'GRID SIZE',
        opts: this.colChoices().map((v) => ({ v, label: `${v} PER ROW` })),
      };
    if (k === 'thumb')
      return {
        title: 'THUMBNAILS',
        opts: [
          { v: '3:2', label: '3:2 FULL' },
          { v: '1:1', label: 'SQUARE' },
        ],
      };
    if (k === 'spacing')
      return {
        title: 'SPACING',
        opts: [
          { v: 'WIDE', label: 'WIDE' },
          { v: 'TIGHT', label: 'TIGHT' },
          { v: 'NONE', label: 'NONE' },
        ],
      };
    if (k === 'info')
      return {
        title: 'THUMBNAIL INFO',
        opts: [
          { v: 'ALL', label: 'ALL' },
          { v: 'MARKS', label: 'MARKS ONLY' },
          { v: 'OFF', label: 'OFF' },
        ],
      };
    if (k === 'heads')
      return {
        title: 'DIVIDE GRID',
        opts: [
          { v: 'SESSION', label: 'BY SESSION' },
          { v: 'DAY', label: 'BY DAY' },
          { v: 'OFF', label: 'OFF' },
        ],
      };
    if (k === 'order')
      return {
        title: 'NEWEST PHOTOS',
        opts: [
          { v: 'BOTTOM', label: 'AT BOTTOM' },
          { v: 'TOP', label: 'AT TOP' },
        ],
      };
    if (k === 'gap')
      return {
        title: 'SESSION BREAK',
        opts: [15, 30, 60, 120, 240].map((v) => ({ v, label: `${v} MIN` })),
      };
    if (k === 'keyMode')
      return {
        title: 'KEY FRAME',
        opts: [
          { v: 'FIRST PICK', label: 'FIRST PICK' },
          { v: 'FIRST', label: 'FIRST' },
          { v: 'MIDDLE', label: 'MIDDLE' },
        ],
      };
    return null;
  }

  private setSetting<K extends CardSettingKey>(k: K, val: CardSettings[K]): void {
    const before = this.st.photo;
    this.S[k] = val;
    if (k === 'cols') {
      this.st.lib.cols = this.S.cols;
      this.emit();
      return;
    }
    if (k === 'order') {
      if (before) {
        const i = this.itemIndexOf(before, this.libFlat());
        if (i >= 0) this.st.lib.cur = i;
      }
      this.st.lib.pcur =
        this.S.order === 'TOP' ? 0 : Math.max(0, this.live().filter((p) => p.picked).length - 1);
      this.st.lib.pcols = null;
      this.emit();
      return;
    }
    if (k === 'thumb' || k === 'spacing' || k === 'info' || k === 'heads') {
      this.emit();
      return;
    }
    if (k === 'keyMode') this.groups.forEach((g) => (g.key = null));
    this.refresh();
    this.st.photo = before;
    this.emit();
    const n = this.chrono().length;
    this.toast(`${n} ITEMS IN ${this.M.length} SESSIONS`);
  }

  private changeSetting(k: CardSettingKey, d = 1): void {
    const sp = this.settingSpec(k);
    if (sp) {
      const vals = sp.opts.map((o) => o.v);
      const cur = this.S[k] as string | number;
      const next = vals[(vals.indexOf(cur) + d + vals.length) % vals.length];
      this.setSetting(k, next as CardSettings[typeof k]);
      return;
    }
    const curBool = this.S[k];
    if (typeof curBool === 'boolean') {
      this.setSetting(k, !curBool as CardSettings[typeof k]);
    }
  }

  private toggleGrouped(focusPhoto: Photo | null): void {
    const fp = focusPhoto ?? this.st.photo;
    this.groupFlip = null;
    if (this.st.view === 'lib' && this.st.lib.tab === 0 && !this.filmOn(0)) {
      const A = this.geo();
      const g = this.gm(A.w, this.st.lib.cols);
      const oldL = this.gridLayout(this.libSections(), g);
      const oldSc = this.st.lib.scroll[0];
      const { r: oldR, rows: oldRs } = this.gridPos(oldL, this.st.lib.cur);
      const focusScreenY = (oldRs[oldR] ? oldRs[oldR].y + g.lift : 0) - oldSc;
      const byPhoto = new Map<Photo, { x: number; y: number }>();
      const byGroup = new Map<PhotoGroup, { x: number; y: number }>();
      const heads: number[] = [];
      for (const row of oldL.rows) {
        if (row.head) {
          heads.push(row.y - oldSc);
        } else if (row.items) {
          row.items.forEach((it, j) => {
            const sx = j * (g.cw + g.gap);
            const sy = row.y + g.lift - oldSc;
            const p = this.itemPhoto(it);
            byPhoto.set(p, { x: sx, y: sy });
            if (it.stack) byGroup.set(it.stack, { x: sx, y: sy });
            else if (p.group && !byGroup.has(p.group)) byGroup.set(p.group, { x: sx, y: sy });
          });
        }
      }
      this.groupFlip = {
        focusScreenY,
        byPhoto,
        byGroup,
        heads,
        expanding: this.S.grouped,
      };
    }
    this.st.inGroup = null;
    this.S.grouped = !this.S.grouped;
    this.refresh();
    if (fp) this.st.photo = fp;
    if (this.st.view === 'lib' && this.st.lib.tab === 0 && fp) {
      const i = this.itemIndexOf(fp, this.libFlat());
      if (i >= 0) this.st.lib.cur = i;
    }
    this.toast(
      this.S.grouped
        ? `GROUPED VIEW · ${this.chrono().length} items`
        : `FLAT VIEW · ${this.live().length} frames`,
    );
  }

  private openLib(tab?: number | null, focus?: Photo | null): void {
    this.st.view = 'lib';
    this.st.lib.rail = false;
    this.st.inGroup = null;
    this.snapCols();
    this.st.lib.cols = this.S.cols;
    if (tab != null) this.st.lib.tab = tab;
    if (this.st.lib.tab !== 1) this.st.lib.pickHeld = null;
    const fp = focus ?? this.st.photo;
    if (this.st.lib.tab === 0 && fp) {
      const flat = this.libFlat();
      const i = this.itemIndexOf(fp, flat);
      this.st.lib.cur = Math.max(0, i);
    }
    this.st.lib.ptab = this.st.lib.tab;
    this.tipOnce('lib', 'REAR DIAL RESIZES GRID · Fn STACKED / FLAT');
  }

  private openPicker(k: CardSettingKey): void {
    const sp = this.settingSpec(k);
    if (!sp) return;
    const curVal = this.S[k] as string | number;
    const i = Math.max(
      0,
      sp.opts.findIndex((o) => o.v === curVal),
    );
    this.st.pick = { k, cur: i };
    this.st.view = 'picker';
  }

  private openStack(g: PhotoGroup, from: ViewName, cur = 0): void {
    this.st.stack = { g, cur: Math.max(0, cur), scroll: 0, from };
    this.st.view = 'stack';
  }

  /** The open burst's grid, on the shown frame; it steps back out to the
   * strip. */
  private openBurstGrid(g: PhotoGroup): void {
    const p = this.st.photo;
    this.openStack(g, 'single', p ? this.gFrames(g).indexOf(p) : 0);
  }

  private openActions(g: PhotoGroup, from: ViewName, frame: Photo | null = null): void {
    this.st.act = { g, cur: 0, scroll: 0, from, frame };
    this.st.view = 'actions';
    if (frame || (from === 'single' && this.st.inGroup)) {
      this.tipOnce('q-scope', 'TURN FRONT DIAL TO SWITCH FRAME / GROUP');
    }
  }

  private focusPoint(p: Photo): [number, number] {
    return p.fp ? [p.fp[0], p.fp[1]] : p.person ? [(p.x + 3.2) / 100, 0.38] : [0.5, 0.5];
  }

  private openCompare(
    g: PhotoGroup | null,
    a: Photo,
    b: Photo,
    from: ViewName,
    list: Photo[] | null = null,
  ): void {
    const [cx, cy] = this.focusPoint(a);
    this.st.cmp = {
      g,
      a,
      b,
      list,
      active: 1,
      z: this.OPT.cmpFit ? 1 : 4,
      c: [cx, cy],
      c2: [cx, cy],
      linked: true,
      from,
    };
    this.st.view = 'compare';
  }

  private compareNext(p: Photo, from: ViewName): void {
    if (p.type === 'movie') {
      this.toast('Compare works on stills');
      return;
    }
    const stills = this.chrono()
      .map((it) => this.itemPhoto(it))
      .filter((x) => x.type !== 'movie');
    if (stills.length < 2) {
      this.toast('Nothing to compare with');
      return;
    }
    this.openCompare(null, p, stills[(stills.indexOf(p) + 1) % stills.length], from, stills);
  }

  private openZoom(z: number): void {
    const p = this.st.photo;
    if (!p) return;
    this.st.zoom = { z, c: this.focusPoint(p) };
    this.st.view = 'zoom';
  }

  private openSlotPick(recipe: string, backView: ViewName): void {
    const curSlot = this.liveSlotOf(recipe);
    const emptyIdx = CUSTOM_SLOTS.findIndex((k) => !this.liveSlots[k]);
    const cur = curSlot ? CUSTOM_SLOTS.indexOf(curSlot) : emptyIdx >= 0 ? emptyIdx : 0;
    this.st.slot = { recipe, cur, scroll: 0, back: backView };
    this.st.view = 'slotpick';
  }

  private openErase(p: Photo | null, from: ViewName, g: PhotoGroup | null = null): void {
    const grp = g ?? (p?.group && this.gOn(p.group) ? p.group : null);
    const er = { p, g: grp, cur: 0, from };
    er.cur = this.eraseRows(er).length - 1;
    this.st.er = er;
    this.st.view = 'erase';
  }

  private togglePick(p: Photo): void {
    if (p.rejected) {
      p.rejected = false;
      p.picked = true;
    } else {
      p.picked = !p.picked;
    }
    this.badgePopPhoto = p;
  }

  private toggleReject(p: Photo | null): void {
    if (!p) return;
    this.lastRej = { p, rejected: p.rejected, picked: p.picked };
    p.rejected = !p.rejected;
    if (p.rejected) p.picked = false;
    this.badgePopPhoto = p;
    if (p.rejected && p.protect) this.toast('Protected · skipped by Erase Rejects');
    else if (p.rejected) {
      this.tipOnce('soft-reject', 'SOFT-REJECTED (NOT DELETED) · HOLD ERASE TO REVIEW');
    }
  }

  undoLastReject(): void {
    if (this.lastRej) {
      this.lastRej.p.rejected = this.lastRej.rejected;
      this.lastRej.p.picked = this.lastRej.picked;
      this.lastRej = null;
    }
  }

  private removePhoto(p: Photo): void {
    const wasGroup = this.st.inGroup;
    const list = wasGroup ? this.gFrames(wasGroup) : this.chrono().map((it) => this.itemPhoto(it));
    const i = list.indexOf(p);
    p.erased = true;
    this.refresh();
    if (this.st.photo === p) {
      if (wasGroup && this.gFrames(wasGroup).length) {
        const fr = this.gFrames(wasGroup);
        this.st.photo = fr[Math.min(i, fr.length - 1)];
        if (!this.gOn(wasGroup)) this.st.inGroup = null;
      } else {
        this.st.inGroup = null;
        const l = this.chrono();
        this.st.photo = l.length ? this.itemPhoto(l[Math.min(Math.max(i, 0), l.length - 1)]) : null;
      }
    }
  }

  private safeView(v: ViewName): ViewName {
    if (v === 'stack' && !(this.st.stack.g && this.gFrames(this.st.stack.g).length)) return 'lib';
    if (v === 'actions' && !(this.st.act.g && this.gFrames(this.st.act.g).length)) return 'lib';
    if (v === 'compare' && this.st.cmp && (this.st.cmp.a.erased || this.st.cmp.b.erased)) {
      return this.safeView(this.st.cmp.from);
    }
    if (v === 'zoom' && (!this.st.photo || this.st.photo.type === 'movie')) return 'single';
    if (v === 'rejects' && !this.rejects().length) return 'lib';
    return v;
  }

  private toggleMovie(): void {
    const m = this.st.movie;
    const p = this.st.photo;
    if (!p) return;
    m.playing = !m.playing;
    if (this.movieTimer) clearInterval(this.movieTimer);
    if (m.playing) {
      m.started = true;
      if (m.t >= p.dur) m.t = 0;
      this.movieTimer = setInterval(() => {
        if (!this.st.photo || this.st.photo.type !== 'movie') {
          this.stopMovie();
          return;
        }
        m.t += 0.2 * MOVIE_SPEEDS[m.speed];
        if (m.t >= this.st.photo.dur) {
          m.t = this.st.photo.dur;
          this.stopMovie();
        }
        if (this.st.view === 'single') this.render('');
      }, 200);
    }
  }

  private stopMovie(): void {
    if (this.st) Object.assign(this.st.movie, { playing: false, started: false, volume: false });
    if (this.movieTimer) {
      clearInterval(this.movieTimer);
      this.movieTimer = undefined;
    }
  }

  /* ---------- menu / action row builders ---------- */

  private settingsRows(): ListRow[] {
    const onoff = (v: boolean) => (v ? 'ON' : 'OFF');
    const nc = this.OPT.menuNav !== 'inline';
    return [
      { label: 'GROUPED VIEW', value: onoff(this.S.grouped), k: 'grouped', noChev: nc },
      {
        label: 'STACK BURSTS',
        value: onoff(this.S.bursts),
        k: 'bursts',
        dim: !this.S.grouped,
        noChev: nc,
      },
      {
        label: 'STACK BRACKETS',
        value: onoff(this.S.brackets),
        k: 'brackets',
        dim: !this.S.grouped,
        noChev: nc,
      },
      {
        label: 'STACK INTERVAL / ASTRO',
        value: onoff(this.S.interval),
        k: 'interval',
        dim: !this.S.grouped,
        noChev: nc,
      },
      { label: 'SESSION BREAK', value: `${this.S.gap} MIN`, k: 'gap' },
      { label: 'KEY FRAME', value: this.S.keyMode, k: 'keyMode' },
    ];
  }

  private gridRows(): ListRow[] {
    const infoLabels = { ALL: 'ALL', MARKS: 'MARKS ONLY', OFF: 'OFF' } as const;
    const headLabels = { SESSION: 'BY SESSION', DAY: 'BY DAY', OFF: 'OFF' } as const;
    return [
      { label: 'GRID SIZE', value: `${this.S.cols} PER ROW`, k: 'cols' },
      { label: 'THUMBNAILS', value: this.S.thumb === '1:1' ? 'SQUARE' : '3:2 FULL', k: 'thumb' },
      { label: 'SPACING', value: this.S.spacing, k: 'spacing' },
      { label: 'THUMBNAIL INFO', value: infoLabels[this.S.info], k: 'info' },
      { label: 'DIVIDE GRID', value: headLabels[this.S.heads], k: 'heads' },
      {
        label: 'NEWEST PHOTOS',
        value: this.S.order === 'TOP' ? 'AT TOP' : 'AT BOTTOM',
        k: 'order',
      },
    ];
  }

  menuItems(): ListRow[] {
    const r = this.rejects();
    return [
      { label: '', sec: 'CARD' },
      {
        label: 'ERASE REJECTS',
        value: r.length ? `${r.length} · ${mb(r)} MB` : 'NONE',
        cls: r.length ? 'danger' : 'muted',
        a: 'purge',
        dim: !r.length,
        noChev: this.OPT.menuNav !== 'inline' && !r.length,
      },
      { label: 'SLIDE SHOW', value: '', a: 'stock' },
      { label: 'IMAGE TRANSFER ORDER', value: '', a: 'stock' },
      { label: '', sec: 'GRID' },
      ...this.gridRows(),
      { label: '', sec: 'GROUPING' },
      ...this.settingsRows(),
    ];
  }

  private qScopeHeader(active: 'frame' | 'group', hasSwitch: boolean, label: string): string {
    const qBadge =
      '<span style="width:28px;height:28px;border-radius:4px;border:1.5px solid #ddd;display:inline-flex;align-items:center;justify-content:center;font-size:17px;font-weight:700;letter-spacing:0">Q</span>';
    if (!hasSwitch) {
      return `<span style="display:inline-flex;align-items:center;gap:12px">${qBadge}${label}</span>`;
    }
    const pill = (id: 'frame' | 'group', txt: string) =>
      `<span data-qscope="${id}" style="padding:3px 10px;border-radius:4px;font-size:16px;letter-spacing:1.4px;cursor:pointer;${active === id ? 'background:#e6e6e6;color:#111;font-weight:600' : 'color:#aaa;border:1px solid #3c3c3c'}">${txt}</span>`;
    return `<span style="display:inline-flex;align-items:center;gap:8px">${qBadge}${pill('frame', 'FRAME')}${pill('group', 'GROUP')}</span>`;
  }

  actionItems(g: PhotoGroup): ListRow[] {
    const fr = this.gFrames(g);
    const keep = fr.filter((f) => !f.rejected);
    const others = fr.filter((f) => !f.picked && !f.rejected && !f.protect);
    const prot = fr.every((f) => f.protect);
    const key = this.keyOf(g);
    const nc = this.OPT.menuNav !== 'inline';
    const rates = [...new Set(keep.map((f) => f.rating))];
    const rateVal =
      rates.length === 1
        ? rates[0]
          ? '★'.repeat(rates[0]) + '☆'.repeat(5 - rates[0])
          : 'NONE'
        : 'MIXED';
    const gRow: ListRow = {
      label: 'GROUPED VIEW',
      value: this.S.grouped ? 'ON' : 'OFF',
      a: 'grouped',
      noChev: nc,
    };
    const keySlot = this.liveSlotOf(key.recipe);
    if (this.OPT.qStack === 'drawer') {
      return [
        ...(this.OPT.groupToggle === 'qtop' ? [gRow] : []),
        { label: 'RATING', value: rateVal, cls: rates.length > 1 ? 'muted' : '', a: 'rate' },
        { label: 'PROTECT', value: prot ? 'ON' : 'OFF', a: 'protect', noChev: nc },
        { label: 'EDIT', value: key.recipe, a: 'edit' },
        {
          label: 'LOAD RECIPE TO SHOOT',
          value: key.c ? (keySlot ? `IN ${keySlot}` : 'CHOOSE SLOT') : '',
          cls: key.c && !keySlot ? 'muted' : '',
          a: 'load',
          dim: !key.c,
        },
        { label: '', sec: 'GROUP' },
        { label: 'SET KEY FRAME', value: String(key.no).padStart(4, '0'), a: 'key' },
        { label: 'COMPARE PICKS', value: String(fr.filter((f) => f.picked).length), a: 'cmp' },
        {
          label: 'MARK OTHERS REJECT',
          value: `${others.length} FRAMES`,
          cls: others.length ? 'danger' : 'muted',
          a: 'reject',
          dim: !others.length,
          noChev: true,
        },
        { label: this.gOn(g) ? 'UNGROUP THIS' : 'STACK AGAIN', value: '', a: 'ungroup' },
        ...(this.OPT.groupToggle === 'qview' ? [{ label: '', sec: 'VIEW' }, gRow] : []),
      ];
    }
    return [
      { label: 'SET KEY FRAME', value: String(key.no).padStart(4, '0'), a: 'key' },
      { label: 'RATE GROUP', value: rateVal, cls: rates.length > 1 ? 'muted' : '', a: 'rate' },
      { label: 'PROTECT GROUP', value: prot ? 'ON' : 'OFF', a: 'protect', noChev: nc },
      { label: 'EDIT KEY FRAME', value: key.recipe, a: 'edit' },
      { label: 'COMPARE PICKS', value: String(fr.filter((f) => f.picked).length), a: 'cmp' },
      { label: this.gOn(g) ? 'UNGROUP THIS' : 'STACK AGAIN', value: '', a: 'ungroup' },
      ...(this.OPT.groupToggle === 'fn' ? [] : [gRow]),
      {
        label: 'MARK OTHERS REJECT',
        value: `${others.length} FRAMES`,
        cls: others.length ? 'danger' : 'muted',
        a: 'reject',
        dim: !others.length,
        noChev: true,
      },
    ];
  }

  actionRows(g: PhotoGroup): ListRow[] {
    return this.actionItems(g).filter((x) => !x.sec);
  }

  qItems(p: Photo): ListRow[] {
    const nc = this.OPT.menuNav !== 'inline';
    const gRow: ListRow = {
      label: 'GROUPED VIEW',
      value: this.S.grouped ? 'ON' : 'OFF',
      a: 'grouped',
      noChev: nc,
    };
    const base: ListRow[] = [
      ...(this.OPT.groupToggle === 'qtop' ? [gRow] : []),
      { label: 'PICK', value: p.picked ? 'ON' : 'OFF', a: 'pick', noChev: nc },
      {
        label: 'RATING',
        value: p.rating ? '★'.repeat(p.rating) + '☆'.repeat(5 - p.rating) : 'NONE',
        a: 'rate',
      },
      { label: 'PROTECT', value: p.protect ? 'ON' : 'OFF', a: 'protect', noChev: nc },
      { label: 'MARK REJECT', value: p.rejected ? 'ON' : 'OFF', a: 'reject', noChev: nc },
    ];
    const slotNow = this.liveSlotOf(p.recipe);
    const tail: ListRow[] =
      p.type === 'movie'
        ? [
            { label: 'SAVE STILL', value: '', a: 'stock' },
            { label: 'MOVIE TRIM', value: fmtDur(p.dur), a: 'stock' },
            { label: 'SEND TO PHONE', value: '', a: 'send' },
          ]
        : [
            { label: 'EDIT', value: p.recipe, a: 'edit' },
            ...(this.versionList(p).length > 1
              ? [{ label: 'VERSIONS', value: String(this.versionList(p).length), a: 'versions' }]
              : []),
            { label: 'RESIZE', value: '', a: 'stock' },
            {
              label: 'LOAD RECIPE TO SHOOT',
              value: p.c ? (slotNow ? `IN ${slotNow}` : 'CHOOSE SLOT') : '',
              cls: p.c && !slotNow ? 'muted' : '',
              a: 'load',
              dim: !p.c,
            },
            { label: 'SEND TO PHONE', value: '', a: 'send' },
          ];
    const viewSec: ListRow[] =
      this.OPT.groupToggle === 'qview' ? [{ label: '', sec: 'VIEW' }, gRow] : [];
    /* The playback menu, last, for the settings MENU/OK used to open. */
    const menu: ListRow = { label: 'MENU', value: '', a: 'menu' };
    return [...base, ...tail, ...viewSec, menu];
  }

  /** The burst THIS FRAME's GROUP scope acts on: the open burst, or the
   * burst shown as one shot. */
  drawerGroup(): PhotoGroup | null {
    if (this.OPT.qStack !== 'drawer') return null;
    if (this.st.qGroup) return this.st.qGroup;
    if (this.st.qFrom === 'lib') return null;
    if (this.st.inGroup) return this.st.inGroup;
    const g = this.st.photo?.group;
    return g && this.gOn(g) ? g : null;
  }

  /** The frame's actions: single view's MENU/OK, a library frame's Q. */
  private openFrameMenu(from: ViewName): void {
    this.stopMovie();
    this.st.view = 'qpage';
    this.st.q = 0;
    this.st.qScroll = 0;
    this.st.qFrom = from;
    this.st.qRate = false;
    this.st.qRateOnly = false;
  }

  /** DISP/BACK on the photo: the drawer, open on RATING's stars, as stock
   * DISP/BACK rates. */
  private openRating(): void {
    const p = this.st.photo;
    if (!p) return;
    this.openFrameMenu('single');
    this.st.q = Math.max(
      0,
      this.qRows(p).findIndex((r) => r.a === 'rate'),
    );
    this.st.qRate = true;
    this.st.qRateOnly = true;
  }

  /** Shows the next (1) or previous (-1) picture: within the open burst's
   * frames, stopping at its first and last, otherwise in the library's
   * order. */
  private stepFrame(d: 1 | -1): void {
    const p = this.st.photo;
    if (!p) return;
    if (this.st.inGroup) {
      const fr = this.gFrames(this.st.inGroup);
      this.st.photo = fr[Math.max(0, Math.min(fr.length - 1, fr.indexOf(p) + d))];
      return;
    }
    const list = this.navList();
    const idx = this.itemIndexOf(p, list);
    this.st.photo = this.itemPhoto(list[(idx + d + list.length) % list.length]);
  }

  /** A tap on one of the drawer's stars. */
  rateShown(stars: number): void {
    const p = this.st.photo;
    if (!p || this.st.view !== 'qpage') return;
    this.act(() => {
      p.rating = p.rating === stars ? 0 : stars;
      this.st.qRate = false;
    });
  }

  qRows(p: Photo): ListRow[] {
    return this.qItems(p).filter((x) => !x.sec);
  }

  eraseRows(e: { p: Photo | null; g: PhotoGroup | null }): ListRow[] {
    const p = e.p;
    const g = e.g;
    const r = this.rejects();
    const out: ListRow[] = [];
    if (p) {
      const saved = this.versions?.saved(p) ?? 0;
      out.push({
        label: 'ERASE THIS FRAME',
        value: p.protect
          ? 'PROTECTED'
          : saved
            ? `KEEP ${saved} VERSION${saved > 1 ? 'S' : ''}`
            : `${fileKind(p)} · NO UNDO`,
        cls: 'danger',
        a: 'all',
        noChev: true,
        dim: p.protect,
      });
      if (saved) {
        out.push({
          label: 'ERASE WITH VERSIONS',
          value: `${saved} SAVED · NO UNDO`,
          cls: 'danger',
          a: 'with-versions',
          noChev: true,
          dim: p.protect,
        });
      }
      if (p.jpeg && p.raw) {
        out.push({
          label: 'ERASE JPEG ONLY',
          value: 'KEEP RAW',
          cls: 'muted',
          a: 'jpeg',
          noChev: true,
          dim: p.protect,
        });
      }
    }
    if (g) {
      const o = this.gFrames(g).filter((f) => !f.picked && !f.rejected && !f.protect);
      out.push({
        label: 'REJECT ALL UNPICKED',
        value: `${o.length} IN ${g.short}`,
        cls: o.length ? '' : 'muted',
        a: 'others',
        noChev: true,
        dim: !o.length,
      });
    }
    out.push({
      label: 'ERASE REJECTS',
      value: r.length ? `${r.length} · ${mb(r)} MB` : 'NONE',
      cls: r.length ? 'danger' : 'muted',
      a: 'purge',
      dim: !r.length,
      noChev: !r.length,
    });
    out.push({ label: 'CANCEL', value: '', a: 'cancel', noChev: true });
    return out;
  }

  purgeRows(r: readonly Photo[]): ListRow[] {
    const out: ListRow[] = [{ label: 'CANCEL', value: '', a: 'cancel', noChev: true }];
    if (this.OPT.cullFlow) {
      out.push({ label: 'REVIEW REJECTS', value: `${r.length} FRAMES`, a: 'review' });
    }
    out.push({
      label: `ERASE ${r.length} FRAMES`,
      value: 'CANNOT UNDO',
      cls: 'danger',
      a: 'do',
      noChev: true,
    });
    return out;
  }

  /* ---------- view renderers ---------- */

  private renderViewHtml(view: ViewName): string {
    switch (view) {
      case 'single':
        return this.renderSingle();
      case 'lib':
        return this.renderLib();
      case 'picker':
        return this.renderPicker();
      case 'stack':
        return this.renderStack();
      case 'actions':
        return this.renderActions();
      case 'compare':
        return this.renderCompare();
      case 'zoom':
        return this.renderZoom();
      case 'qpage':
        return this.renderQPage();
      case 'slotpick':
        return this.renderSlotPick();
      case 'erase':
        return this.renderErase();
      case 'purge':
        return this.renderPurge();
      case 'rejects':
        return this.renderRejects();
    }
  }

  private renderSingle(): string {
    const p = this.st.photo;
    if (!p) {
      return '<div class="abs" style="inset:0;display:flex;align-items:center;justify-content:center;font-size:26px;color:#ccc;background:#111">NO IMAGE</div>';
    }
    if (this.st.disp === 2) return this.renderInfo(p);
    let h = `<div class="photo">${this.scene(p, 'left:0;top:0;width:720px;height:480px', true)}</div>`;
    if (p.rejected) h += '<div class="abs" style="inset:0;background:rgba(0,0,0,.35)"></div>';
    if (this.st.disp === 1) {
      if (p.type === 'movie' && !this.st.movie.playing) {
        h += `<div class="abs mbtn" style="left:315px;top:195px;width:90px;height:90px;border-radius:50%;background:rgba(0,0,0,.55);display:flex;align-items:center;justify-content:center">${ICONS.play()}</div>`;
      }
      return h + (this.st.inGroup && p.type !== 'movie' ? this.renderSingleStrip(p, false) : '');
    }
    /* The facts over the photo are the kit's Picture. */
    if (p.type === 'movie') h += this.renderSingleMovie(p);
    if (this.st.inGroup && p.type !== 'movie') h += this.renderSingleStrip(p, true);
    return h;
  }

  private renderSingleStrip(p: Photo, label: boolean): string {
    const g = this.st.inGroup;
    if (!g) return '';
    const fr = this.gFrames(g);
    const i = fr.indexOf(p);
    const key = this.keyOf(g);
    const hdr = label
      ? `<div class="abs strip" style="left:20px;top:314px;width:680px;display:flex;justify-content:space-between;align-items:center;font-size:16.5px;letter-spacing:.4px"><span class="stripcap">${g.label} · ${hms(fr[0].abs)}</span><span class="stripcap">${fr.filter((x) => x.picked).length} PICKED · ▼ CLOSE</span></div>`
      : '';
    return hdr + this.groupRoll(fr, i, key, 344, 60, 40, 66);
  }

  private renderSingleMovie(p: Photo): string {
    const m = this.st.movie;
    const pct = (m.t / p.dur) * 100;
    return `<div class="abs mbtn" style="left:315px;top:195px;width:90px;height:90px;border-radius:50%;background:rgba(0,0,0,.58);display:flex;align-items:center;justify-content:center">${m.playing ? ICONS.pause() : ICONS.play()}</div>
      <div class="abs ov" style="left:20px;top:416px;width:680px;display:flex;align-items:center;gap:14px;font-size:20px">
        <span>${fmtDur(m.t)}</span><div style="position:relative;flex:1;height:6px;border-radius:3px;background:rgba(255,255,255,.35)"><div style="position:absolute;left:0;top:0;height:6px;width:${pct}%;border-radius:3px;background:#fff"></div><div style="position:absolute;left:calc(${pct}% - 8px);top:-5px;width:16px;height:16px;border-radius:50%;background:#fff"></div></div><span style="color:#eee">${fmtDur(p.dur)}</span>${m.speed ? `<span style="color:#ddd;font-size:17px">×${MOVIE_SPEEDS[m.speed]}</span>` : ''}<span style="font-size:17px;${m.volume ? 'color:#111;background:#e6e6e6;padding:1px 6px;border-radius:3px' : 'color:#ddd'}">VOL ${m.vol}</span></div>`;
  }

  private renderInfo(p: Photo): string {
    const page = this.st.infoPage || 0;
    const [expMode, meter] = (p.mode || 'A · MULTI').split(' · ');
    const flNum = parseInt(p.fl, 10) || 35;
    const flEq = Math.round(flNum * 1.5);
    const hasOis = /55-200|100-400/.test(p.lens);
    const isLong = p.ss.includes('"');
    const gAll = p.group ? this.gFrames(p.group) : null;
    const pages: readonly { name: string; rows: readonly (readonly [string, string])[] }[] = [
      {
        name: 'RECIPE',
        rows: [
          ['FILM', p.film],
          ['GRAIN', p.c ? 'WEAK' : 'OFF'],
          ['DR', 'DR200'],
          ['WB', 'AUTO'],
          ['WB SHIFT', p.c ? 'R+2 B-5' : '0'],
          ['COLOR', p.c ? '+2' : '0'],
          ['HIGHLIGHT', p.c ? '+1' : '0'],
          ['SHADOW', p.c ? '+1' : '0'],
          ['SHARP', p.c ? '+1' : '0'],
          ['NR', p.c ? '-4' : '0'],
          ['CHROME FX', p.c ? 'STRONG' : 'OFF'],
          ['CLARITY', p.c ? '+1' : '0'],
        ],
      },
      {
        name: 'CAMERA',
        rows: [
          ['EXP MODE', expMode || 'A'],
          ['METERING', meter || 'MULTI'],
          ['SHUTTER', 'MS'],
          ['FOCUS', p.drive.startsWith('C') ? 'AF-C' : 'AF-S'],
          ['OIS', hasOis ? 'ON' : 'OFF'],
          ['FLASH', 'OFF'],
          ['FOCAL', `${flNum}mm (${flEq})`],
          ['LMO', 'ON'],
          ['COLOR SP', 'sRGB'],
          ['DR PRI', 'OFF'],
          ['LONG NR', isLong ? 'ON' : 'OFF'],
          ['DRIVE', p.drive],
        ],
      },
      {
        name: 'FILE',
        rows: [
          ['FILE', `DSCF${String(p.no).padStart(4, '0')}`],
          ['FOLDER', '100_FUJI'],
          ['SIZE', '6000×4000'],
          ['ASPECT', '3:2 L'],
          ['QUALITY', `${p.jpeg ? 'F' : ''}${p.jpeg && p.raw ? '+' : ''}${p.raw ? 'RAW' : ''}`],
          ['RAW BITS', p.raw ? '14-BIT' : '—'],
          ['JPEG', p.jpeg ? '13.2 MB' : '—'],
          ['RAW', p.raw ? '24.8 MB' : '—'],
          ['PROTECT', p.protect ? 'ON' : 'OFF'],
          ['PICK', p.picked ? 'YES' : 'NO'],
          [
            'GROUP',
            gAll && p.group ? `${p.group.short} ${gAll.indexOf(p) + 1}/${gAll.length}` : 'SINGLE',
          ],
          ['DATE', `${dayOf(p.abs)}.11.2026`],
        ],
      },
    ];
    const defaults = new Set(['0', 'OFF', 'AUTO', 'DR100', 'PROVIA', 'NO', '—', 'SINGLE']);
    const valColor = (v: string) => (defaults.has(v) ? '#888' : '#eee');
    const t = dateOf(p);
    const G = this.st.inGroup && p.type !== 'movie' ? this.st.inGroup : null;
    const gk = p.group && this.gOn(p.group) ? p.group : null;
    const gfr = G ? this.gFrames(G) : null;
    const chip =
      G && gfr
        ? `<span class="chip" data-t="chip" style="font-size:17px;padding:0 8px;margin-left:14px;letter-spacing:1px">${ICONS.stack('#fff', 16)}<span>${G.short} ${gfr.indexOf(p) + 1}/${gfr.length}</span></span>`
        : gk
          ? `<span class="chip" data-t="chip" style="font-size:17px;padding:0 8px;margin-left:14px;letter-spacing:1px">${ICONS.stack('#fff', 16)}<span>${gk.short} · ${this.gFrames(gk).length}</span></span>`
          : '';
    const tw = G ? 252 : 330;
    const th = G ? 168 : 220;
    const rx = G ? 288 : 370;
    const rw = 700 - rx;
    const hh = G ? 74 : 104;
    const showAf = this.OPT.blinkies ? Boolean(p.fp || p.person) : p.person;
    const hiClip = this.OPT.blinkies && p.exp > 1.05;
    let afBox = '';
    if (showAf) {
      const [fx, fy] = this.focusPoint(p);
      const sz = G ? 32 : 40;
      afBox = `<div class="abs" style="left:${fx * tw - sz / 2}px;top:${fy * th - sz / 2}px;width:${sz}px;height:${sz}px;border:2px solid #4cd964;box-shadow:0 0 0 1px rgba(0,0,0,.6)"></div>`;
    }
    const slotNow = this.liveSlotOf(p.recipe);
    const slotTag =
      page === 0 && slotNow
        ? `<span style="padding:0 6px;border-radius:3px;border:1px solid #4a4a4a;color:#bbb;font-size:13.5px;letter-spacing:.5px">IN ${slotNow}</span>`
        : '';
    const hdrRight = `<span style="display:inline-flex;align-items:center;gap:12px">${p.protect ? ICONS.lock() : ''}${this.marksHtml(p)}<span style="font-size:18px;color:#aaa">${t}</span></span>`;
    const subTabs = pages
      .map(
        (pgObj, idx) =>
          `<span data-infopage="${idx}" style="cursor:pointer;padding:1px 7px;border-radius:3px;font-size:15px;letter-spacing:.8px;${idx === page ? 'background:#e6e6e6;color:#111;font-weight:600' : 'color:#999'}">${pgObj.name}</span>`,
      )
      .join('');
    const pageMeta =
      page === 0
        ? `<span style="font-size:18px;color:#f0f0f0;margin-left:4px">${p.recipe}</span>${slotTag}`
        : '';
    return (
      this.canvasBg() +
      this.titleHtml(
        `<span style="display:inline-flex;align-items:center;letter-spacing:1px">${fno(p)}${chip}</span>`,
        hdrRight,
      ) +
      (G && gfr ? this.groupRoll(gfr, gfr.indexOf(p), this.keyOf(G), 232, 54, 36, 60) : '') +
      `<div class="abs info-thumb" style="left:20px;top:58px;width:${tw}px;height:${th}px;overflow:hidden">${this.scene(p, 'inset:0')}${hiClip ? '<div class="blink"></div><div class="badge" style="position:absolute;left:6px;top:6px;background:rgba(195,28,36,.88);font-size:13px">HI CLIP</div>' : ''}${afBox}</div>
    <div class="abs" style="left:${rx}px;top:58px;width:${rw}px;display:flex;flex-direction:column;gap:${G ? 6 : 10}px">
      ${histSvg(p, rw, hh)}
      <div style="display:flex;gap:14px;font-size:${G ? 22 : 24}px;white-space:nowrap"><span>${p.ss}</span><span>${p.f}</span><span>${p.iso}</span><span>${p.ev}</span></div>
      <div style="display:flex;align-items:baseline;justify-content:space-between;gap:10px;font-size:17.5px;color:#bbb"><span style="white-space:nowrap;overflow:hidden;text-overflow:ellipsis">${p.lens} · <span style="color:#ddd">${p.fl}</span></span><span style="font-size:15px;color:#999;letter-spacing:.4px;white-space:nowrap">${p.mode}</span></div>
      <div style="display:flex;align-items:center;justify-content:space-between;gap:10px;font-size:17px;color:#bbb;white-space:nowrap"><span style="overflow:hidden;text-overflow:ellipsis">3:2 L · ${p.jpeg ? 'F' : ''}${p.jpeg && p.raw ? '+' : ''}${p.raw ? 'RAW' : ''} · ${p.drive}</span><span>${p.rating ? this.starsHtml(p.rating) : ''}</span></div>
    </div>
    <div class="abs info-sec" style="left:20px;top:${G ? 290 : 294}px;width:680px;border-top:1px solid #2c2c2c;padding-top:8px">
      <div style="display:flex;align-items:center;gap:8px">${subTabs}${pageMeta}<span style="margin-left:auto;font-size:15px;color:#999;letter-spacing:.5px">▲ ${page + 1}/3</span></div>
      <div class="info-grid" style="display:grid;grid-template-columns:repeat(3,minmax(0,1fr));column-gap:22px;row-gap:6px;margin-top:8px">${pages[
        page
      ].rows
        .map(
          ([k, v]) =>
            `<div style="display:flex;justify-content:space-between;font-size:17.5px;border-bottom:1px solid #262626;padding-bottom:3px"><span style="color:#9a9a9a">${k}</span><span style="color:${valColor(v)}">${v}</span></div>`,
        )
        .join('')}</div>
    </div>`
    );
  }

  private renderCell(
    it: GridItem,
    focus: boolean,
    w: number,
    h: number,
    g: { layers: boolean; small: boolean; tiny: boolean },
  ): string {
    const p = this.itemPhoto(it);
    const info = this.S.info;
    const softUnpicked = Boolean(it.unpicked);
    let s = `<div style="position:relative;width:${w}px;height:${h}px">`;
    if (it.stack && g.layers) {
      s += `<div style="position:absolute;left:10px;top:-8px;width:${w - 20}px;height:${h}px;background:#3b3b3b"></div><div style="position:absolute;left:5px;top:-4px;width:${w - 10}px;height:${h}px;background:#5a5a5a"></div>`;
    }
    s += `<div style="position:absolute;inset:0;overflow:hidden">${this.scene(p, 'inset:0', false, it.version)}${(p.rejected && !it.stack) || softUnpicked ? '<div style="position:absolute;inset:0;background:rgba(0,0,0,.52)"></div>' : ''}${it.stack ? '' : this.versionBadge(p, it.version)}</div>`;
    if (it.stack && !g.layers) {
      const t = g.tiny ? 10 : 14;
      s += `<div style="position:absolute;right:0;top:0;border-style:solid;border-width:0 ${t}px ${t}px 0;border-color:transparent #fff transparent transparent;filter:drop-shadow(0 0 1px #000)"></div>`;
    }
    if (info !== 'OFF' && !g.tiny) {
      if (it.stack) {
        const fr = this.gFrames(it.stack);
        const np = fr.filter((f) => f.picked).length;
        s += `<div style="position:absolute;left:5px;bottom:5px" class="badge">${ICONS.stack('#fff', 13)}<span>${info === 'ALL' && !g.small ? `${it.stack.short} ` : ''}${fr.length}</span></div>`;
        if (np) {
          s +=
            info === 'ALL' && !g.small
              ? `<div style="position:absolute;right:5px;top:5px" class="badge" aria-label="${np} picked">${ICONS.check('#38d18f', 12)}<span>${np}</span></div>`
              : `<div style="position:absolute;right:${g.layers ? 6 : 18}px;top:5px">${this.dotHtml('#26ba7b')}</div>`;
        }
      } else {
        if (p.type === 'movie') {
          s += `<div style="position:absolute;left:5px;bottom:5px" class="badge">${g.small ? 'MOV' : `MOV ${fmtDur(p.dur)}`}</div>`;
        }
        if (softUnpicked && !g.small) {
          s += '<div style="position:absolute;left:5px;bottom:5px" class="badge">UNPICKED</div>';
        }
        if (g.small || info === 'MARKS') {
          if (p.rejected) {
            s += `<div style="position:absolute;right:5px;top:5px">${this.dotHtml('#e0444e')}</div>`;
          } else if (p.picked) {
            s += `<div style="position:absolute;right:5px;top:5px">${this.dotHtml('#26ba7b')}</div>`;
          }
        } else {
          const m = this.marksHtml(p);
          if (m) s += `<div style="position:absolute;right:5px;top:5px">${m}</div>`;
          else if (softUnpicked)
            s += '<div style="position:absolute;right:5px;top:5px"><div class="open"></div></div>';
        }
        if (p.rating && info === 'ALL' && !g.small) {
          s += `<div style="position:absolute;left:5px;top:5px" class="badge">★${p.rating}</div>`;
        }
      }
    } else if (g.tiny && info !== 'OFF' && !it.stack && (p.picked || p.rejected)) {
      s += `<div style="position:absolute;right:3px;top:3px;transform:scale(.8)">${this.dotHtml(p.rejected ? '#e0444e' : '#26ba7b')}</div>`;
    }
    if (focus) s += '<div class="ring"></div>';
    return `${s}</div>`;
  }

  private renderGrid(
    sections: readonly SectionEntry[],
    cur: number,
    scrollKey: number,
    A: { w: number; h: number },
    g: GridMetrics,
  ): { html: string; layout: GridLayout } {
    const L = this.gridLayout(sections, g);
    const { r, rows: rs } = this.gridPos(L, cur);
    const fy = rs[r] ? rs[r].y : 0;
    const old = this.st.lib.scroll[scrollKey];
    const pc = this.st.lib.pcols;
    const zoom = Boolean(pc && pc !== g.cols && !this.rollFreeze);
    const gf = scrollKey === 0 && !zoom && !this.rollFreeze ? this.groupFlip : null;
    const fx = rs[r] ? (cur - (rs[r].idx0 ?? 0)) * (g.cw + g.gap) : 0;
    const fyy = fy + g.lift;

    if (gf) {
      const maxSc = Math.max(0, L.height - A.h);
      this.st.lib.scroll[scrollKey] = Math.max(
        0,
        Math.min(maxSc, Math.round(fyy - gf.focusScreenY)),
      );
    } else {
      this.st.lib.scroll[scrollKey] = this.scrollFor(fyy, g.ch, old, A.h);
    }
    const sc = this.st.lib.scroll[scrollKey];
    const iw = A.w - 2 * g.pad;

    let from: Record<number, { x: number; y: number; s: number; cls?: string }> | null = null;
    let heads: number[] | null = null;
    let headCls = 'flip';
    if (zoom && pc) {
      const og = this.gm(A.w, pc);
      const oL = this.gridLayout(sections, og);
      const sh = sc - old;
      from = {};
      heads = [];
      for (const row of oL.rows) {
        if (row.head) heads.push(row.y + sh);
        else if (row.items) {
          const idx0 = row.idx0 ?? 0;
          row.items.forEach((_, j) => {
            if (from) {
              from[idx0 + j] = {
                x: j * (og.cw + og.gap),
                y: row.y + og.lift + sh,
                s: og.cw / g.cw,
              };
            }
          });
        }
      }
    } else if (gf) {
      from = {};
      heads = gf.heads.map((sy) => sy + sc);
      headCls = 'flip-grp';
      for (const row of L.rows) {
        if (!row.items) continue;
        const idx0 = row.idx0 ?? 0;
        row.items.forEach((it, j) => {
          const p = this.itemPhoto(it);
          const exact = gf.byPhoto.get(p);
          const fallback = it.stack
            ? gf.byGroup.get(it.stack)
            : p.group
              ? gf.byGroup.get(p.group)
              : undefined;
          const prev = exact ?? fallback;
          if (prev && from) {
            const isFan = !exact && gf.expanding;
            from[idx0 + j] = {
              x: prev.x,
              y: prev.y + sc,
              s: isFan ? 0.88 : 1,
              cls: isFan ? 'flip-fan' : 'flip-grp',
            };
          }
        });
      }
    }

    const flip = (i: number, x: number, y: number): string => {
      const f = from?.[i];
      if (!f) return ' style="';
      const dx = f.x - x;
      const dy = f.y - y;
      if (f.cls === 'flip-grp' && Math.abs(dx) < 1 && Math.abs(dy) < 1) return ' style="';
      return ` class="${f.cls ?? 'flip'}" style="--fx:${dx}px;--fy:${dy}px;--fs:${f.s};`;
    };

    let out = `<div class="${this.scrolledAttr(zoom || gf || !pc ? sc : old, sc)}position:absolute;left:${g.pad}px;top:${-sc}px;width:${iw}px">`;
    let hi = 0;
    for (const row of L.rows) {
      if (row.head) {
        const hy = heads && heads[hi] !== undefined ? heads[hi] - row.y : 0;
        hi++;
        out += `<div${Math.abs(hy) >= 1 ? ` class="${headCls}" style="--fx:0px;--fy:${hy}px;--fs:1;` : ' style="'}position:absolute;left:${g.pad ? 0 : 12}px;top:${row.y}px;width:${iw - (g.pad ? 0 : 24)}px;height:40px;display:flex;align-items:center;justify-content:space-between;font-size:17px;color:#a0a0a0;letter-spacing:.5px"><span>${row.head.head}</span><span>${row.head.right}</span></div>`;
      } else if (row.items) {
        const idx0 = row.idx0 ?? 0;
        row.items.forEach((it, j) => {
          const i = idx0 + j;
          const x = j * (g.cw + g.gap);
          const y = row.y + g.lift;
          out += `<div data-i="${i}"${flip(i, x, y)}position:absolute;left:${x}px;top:${y}px">${this.renderCell(it, false, g.cw, g.ch, g)}</div>`;
        });
      }
    }
    if (!this.st.lib.rail && rs.length) {
      let ring = this.ringAt(
        `grid${scrollKey}`,
        [scrollKey, g.cols, this.S.spacing, this.S.thumb, this.S.heads, A.w].join('|'),
        fx,
        fyy,
        g.cw,
        g.ch,
      );
      const f = from?.[cur];
      if (f) {
        const ringCls = f.cls === 'flip-grp' || f.cls === 'flip-fan' ? 'flip-grp' : 'flip';
        ring = ring
          .replace('class="ring', `class="ring ${ringCls}`)
          .replace(
            /--fx:[^;]*;--fy:[^;]*;/,
            `transform-origin:5px 5px;--fx:${f.x - fx}px;--fy:${f.y - fyy}px;--fs:${f.s};`,
          );
      }
      out += ring;
    }
    return { html: `${out}</div>`, layout: L };
  }

  private renderFilm(
    secs: readonly SectionEntry[],
    cur: number,
    A: { w: number; h: number },
    tab: number,
  ): string {
    const flat = secs.flatMap((s) => s.items);
    const it = flat[cur];
    const p = this.itemPhoto(it);
    const W = 84;
    const H = 56;
    const P = 90;
    const xs: number[] = [];
    const sIdx: number[] = [];
    let x = 0;
    secs.forEach((s, si) => {
      if (si) x += 22;
      s.items.forEach(() => {
        xs.push(x);
        sIdx.push(si);
        x += P;
      });
    });
    const stripTop = A.h - H - 22;
    const labelTop = stripTop - 32;
    const ph = Math.round(Math.min(labelTop - 26, (A.w - 60 - 200) / 1.5));
    const pw = Math.round(ph * 1.5);
    const sec = secs[sIdx[cur]] ?? secs[0];
    let h = `<div style="position:absolute;left:20px;top:16px;width:${pw}px;height:${ph}px">${this.renderCell(it, false, pw, ph, { layers: Boolean(it.stack), small: false, tiny: false })}</div>`;
    const g = it.stack;
    const fr = g ? this.gFrames(g) : null;
    h += `<div class="info" style="position:absolute;left:${pw + 40}px;top:14px;width:${A.w - pw - 60}px;display:flex;flex-direction:column;gap:8px;font-size:19px">
      <div style="font-size:24px">${fno(p)}</div>
      <div class="muted">${dayLabel(dayOf(p.abs))} · ${hm(p.abs)}</div>
      ${
        g && fr
          ? `<div style="display:flex;align-items:center;gap:8px">${ICONS.stack('#fff', 18)}<span>${g.short} · ${fr.length}</span></div><div class="muted">${fr.filter((f) => f.picked).length} PICKED</div>`
          : p.type === 'movie'
            ? `<div>MOVIE · ${fmtDur(p.dur)}</div>`
            : `<div>${p.ss} · ${p.f}</div><div>${p.iso}</div>`
      }
      <div class="muted" style="font-size:18px">${p.recipe}</div>
      ${p.rating ? this.starsHtml(p.rating) : ''}</div>`;
    h += `<div style="position:absolute;left:20px;top:${labelTop}px;width:${A.w - 40}px;display:flex;justify-content:space-between;font-size:17px;color:#a0a0a0;letter-spacing:.5px"><span>${sec.head}</span><span>${cur + 1} / ${flat.length}</span></div>`;
    const thumbs = flat
      .map((t, j) => {
        const q = this.itemPhoto(t);
        return `<div data-i="${j}" class="rth${j === cur && !this.st.lib.rail ? ' cur' : ''}" style="left:${xs[j]}px;width:${W}px;height:${H}px">${this.scene(q, 'inset:0')}${t.stack ? '<div style="position:absolute;left:0;top:0;right:0;height:3px;background:#fff;opacity:.85"></div>' : ''}${!t.stack && q.picked ? `<div style="position:absolute;right:3px;top:6px">${this.dotHtml('#26ba7b')}</div>` : ''}${!t.stack && q.rejected ? `<div style="position:absolute;right:3px;top:6px">${this.dotHtml('#e0444e')}</div>` : ''}</div>`;
      })
      .join('');
    h += `<div class="rollbox" style="left:0;top:${stripTop - 10}px;width:${A.w}px;height:${H + 16}px">${this.rollStrip(`film${tab}`, `${tab}|${flat.length}|${this.S.grouped}`, xs, cur, A.w / 2 - W / 2, thumbs)}</div>`;
    return h;
  }

  /** What the library's place shows at its head: its title, a count, and
   * in ALL whether frames are stacked in their groups. */
  placeHead(tab: number): { title: string; count: string; grouped?: boolean } {
    if (tab === ALL)
      return {
        title: 'PLAYBACK · ALL',
        count: `${this.libFlat().length} ITEMS · ${this.live().length} FRAMES`,
        grouped: this.OPT.groupToggle === 'fn' ? this.S.grouped : undefined,
      };
    if (tab === PICKS)
      return { title: 'PICKS', count: `${this.live().filter((p) => p.picked).length} FRAMES` };
    if (tab === EDITS)
      return { title: 'RECENT EDITS', count: `${this.editsSections()[0].items.length} VERSIONS` };
    if (tab === DAYS)
      return this.OPT.daysView === 'sessions'
        ? {
            title: 'SESSIONS & DAYS',
            count: `${this.M.length} SESSIONS · ${this.daysWithPhotos().length} DAYS`,
          }
        : { title: 'NOVEMBER 2026', count: `${this.daysWithPhotos().length} DAYS` };
    const n = this.menuItems().filter((x) => !x.sec).length;
    return { title: 'PLAYBACK MENU', count: `${Math.min(this.st.lib.scur, n - 1) + 1}/${n}` };
  }

  /** Where the theme puts the library's places; the view stays. */
  setPlacesForm(form: 'tabs' | 'rail'): void {
    if (this.OPT.layout === form) return;
    this.OPT.layout = form;
    this.render();
  }

  /** A tap on one of the library's places. */
  choosePlace(tab: number): void {
    this.act(() => {
      const L = this.st.lib;
      if (L.tab !== tab && L.tab === PICKS) L.pickHeld = null;
      L.tab = tab;
      L.rail = false;
    });
  }

  private calMove(days: readonly number[], cur: number, k: KeyCode): number {
    const posOf = (d: number) => ({ r: Math.floor((d + 5) / 7), c: (d + 5) % 7 });
    if (k === 'left') return Math.max(0, cur - 1);
    if (k === 'right') return Math.min(days.length - 1, cur + 1);
    const me = posOf(days[cur]);
    const want = k === 'up' ? -1 : 1;
    let best = cur;
    let bestScore = 1e9;
    days.forEach((d, i) => {
      const p = posOf(d);
      const dr = (p.r - me.r) * want;
      if (dr > 0) {
        const sc = dr * 10 + Math.abs(p.c - me.c);
        if (sc < bestScore) {
          bestScore = sc;
          best = i;
        }
      }
    });
    return best;
  }

  private renderLib(): string {
    const L = this.st.lib;
    const tab = L.tab;
    const A = this.geo();
    let h = `<div class="main" style="left:${A.x}px;width:${A.w}px"><div class="tabbody">`;
    /* The places and the title are the kit's. */
    const area = (inner: string) =>
      `<div style="position:absolute;left:0;top:${A.top}px;width:${A.w}px;height:${A.h}px;overflow:hidden">${inner}</div>`;

    if (this.gridTab(tab)) {
      const secs = this.gridSections(tab);
      const flat = secs.flatMap((s) => s.items);
      this.setGridCur(tab, Math.max(0, Math.min(this.gridCur(tab), flat.length - 1)));
      const cur = this.gridCur(tab);
      if (!flat.length) {
        h += `<div style="position:absolute;left:40px;top:${A.top + 130}px;width:${A.w - 80}px;text-align:center;font-size:22px;color:#bbb;line-height:1.4">${tab === PICKS ? 'No picks yet.<br>Press AE-L on a frame to pick it.' : tab === EDITS ? 'No saved versions yet.<br>EDIT a frame and SAVE a JPEG.' : 'No images on the card.'}</div>`;
      } else if (this.filmOn(tab)) {
        h += area(this.renderFilm(secs, cur, A, tab));
      } else {
        h += area(this.renderGrid(secs, cur, tab, A, this.gm(A.w, L.cols)).html);
      }
    } else if (tab === DAYS) {
      if (this.OPT.daysView === 'sessions') {
        const ss = this.sessionRows();
        L.dcur = Math.max(0, Math.min(L.dcur, Math.max(0, ss.length - 1)));
        let y = 0;
        let out = '';
        let fy = 0;
        let lastDay: number | null = null;
        ss.forEach((s, i) => {
          const d = dayOf(s.start);
          if (d !== lastDay) {
            out += `<div class="sec" style="position:absolute;top:${y}px;width:${A.w}px">${d >= 27 ? `${dayLabel(d)} · NOV ${d}, 2026` : `NOV ${d}, 2026`}</div>`;
            y += 34;
            lastDay = d;
          }
          if (i === L.dcur) fy = y;
          const np = s.photos.filter((f) => f.picked).length;
          const thumbs = s.items
            .slice(0, 3)
            .map(
              (it) =>
                `<div style="position:relative;width:48px;height:32px;overflow:hidden;background:#111;flex-shrink:0">${this.scene(this.itemPhoto(it), 'inset:0')}</div>`,
            )
            .join('');
          out += `<div data-i="${i}" class="row${this.fCls(i === L.dcur && !L.rail)}" style="position:absolute;top:${y}px;width:${A.w}px;gap:14px;padding-left:18px;height:62px">
            <div style="display:flex;gap:4px;width:152px;flex-shrink:0">${thumbs}</div>
            <span style="flex:1;min-width:0;font-size:22px">${hm(s.start)}${hm(s.end) !== hm(s.start) ? ` – ${hm(s.end)}` : ''}</span>
            <span style="font-size:18px;color:#a0a0a0">${s.count} FR${np ? ` · <span style="color:#3ec7b5">${np} PICK</span>` : ''}</span>${ICONS.chev}</div>`;
          y += 62;
        });
        const old = L.scroll[DAYS];
        L.scroll[DAYS] = this.scrollFor(fy, 62, old, A.h);
        h += area(
          `<div class="${this.scrolledAttr(old, L.scroll[DAYS])}position:absolute;left:0;top:${-L.scroll[DAYS]}px;width:${A.w}px">${out}</div>`,
        );
      } else {
        const days = this.daysWithPhotos();
        L.dcur = Math.max(0, Math.min(L.dcur, days.length - 1));
        const counts: Record<number, number> = {};
        this.live().forEach((p) => {
          const d = dayOf(p.abs);
          counts[d] = (counts[d] ?? 0) + 1;
        });
        const cw = A.w - 24;
        const t0 = A.top + 8;
        h += `<div style="position:absolute;left:12px;top:${t0}px;width:${cw}px;display:grid;grid-template-columns:repeat(7,minmax(0,1fr));gap:4px;font-size:15px;color:#9a9a9a;text-align:center;letter-spacing:1px">${['MO', 'TU', 'WE', 'TH', 'FR', 'SA', 'SU'].map((d) => `<div>${d}</div>`).join('')}</div>`;
        h += `<div style="position:absolute;left:12px;top:${t0 + 24}px;width:${cw}px;display:grid;grid-template-columns:repeat(7,minmax(0,1fr));gap:4px">`;
        const ch = Math.min(64, Math.floor((A.h - 40 - 5 * 4) / 6));
        for (let i = 0; i < 42; i++) {
          const d = i - 5;
          const inM = d >= 1 && d <= 30;
          const has = counts[d] ?? 0;
          const rep = has
            ? (this.live()
                .filter((p) => dayOf(p.abs) === d)
                .at(-1) ?? null)
            : null;
          const foc = Boolean(has && days[L.dcur] === d && !L.rail);
          h += `<div${has ? ` data-day="${days.indexOf(d)}"` : ''} style="position:relative;height:${ch}px;overflow:hidden;background:${inM ? '#242424' : 'transparent'}">${rep ? this.scene(rep, 'inset:0') : ''}${inM ? `<div class="daynum ${has ? 'has' : 'empty'}">${d}</div>` : ''}${has ? `<div style="position:absolute;right:4px;bottom:4px" class="badge">${has}</div>` : ''}${foc ? '<div class="ring" style="left:0;top:0;right:0;bottom:0"></div>' : ''}</div>`;
        }
        h += '</div>';
      }
    } else {
      const items = this.menuItems();
      const sel = items.filter((x) => !x.sec);
      L.scur = Math.min(L.scur, sel.length - 1);
      let y = 0;
      let fy = 0;
      let si = 0;
      let out = '';
      items.forEach((it) => {
        if (it.sec) {
          out += `<div class="sec" style="position:absolute;top:${y}px;width:${A.w}px">${it.sec}</div>`;
          y += 34;
          return;
        }
        const f = si === L.scur && !L.rail;
        if (f) fy = y;
        si++;
        out += `<div data-i="${si - 1}" class="row${this.fCls(f)}${it.dim ? ' dim' : ''}" style="position:absolute;top:${y}px;width:${A.w}px;font-size:25px"><span>${it.label}</span><span class="val"><span class="${it.cls ?? ''}">${it.value ?? ''}</span>${it.noChev ? '' : ICONS.chev}</span></div>`;
        y += 57;
      });
      const old = L.scroll[TOOLS];
      L.scroll[TOOLS] = this.scrollFor(fy, 57, old, A.h);
      h += area(
        `<div class="${this.scrolledAttr(old, L.scroll[TOOLS])}position:absolute;left:0;top:${-L.scroll[TOOLS]}px;width:${A.w}px">${out}</div>`,
      );
    }
    return `${h}</div></div>`;
  }

  private libBg(): string {
    const c = this.scrollCarry;
    const fz = this.rollFreeze;
    this.scrollCarry = 0;
    this.rollFreeze = true;
    let h = '';
    try {
      h = this.renderLib();
    } finally {
      this.scrollCarry = c;
      this.rollFreeze = fz;
    }
    return `<div class="still" style="position:absolute;inset:0">${h}</div>`;
  }

  private stackBg(): string {
    const c = this.scrollCarry;
    const fz = this.rollFreeze;
    this.scrollCarry = 0;
    this.rollFreeze = true;
    let h = '';
    try {
      h = this.renderStack();
    } finally {
      this.scrollCarry = c;
      this.rollFreeze = fz;
    }
    return `<div class="still" style="position:absolute;inset:0">${h}</div>`;
  }

  private singleBg(p: Photo | null): string {
    if (this.st.disp === 2 && (p ?? this.st.photo)) {
      const fz = this.rollFreeze;
      this.rollFreeze = true;
      let h = '';
      try {
        h = this.renderInfo((p ?? this.st.photo)!);
      } finally {
        this.rollFreeze = fz;
      }
      return `<div class="still" style="position:absolute;inset:0">${h}</div>`;
    }
    return p ? this.scene(p, 'left:0;top:0;width:720px;height:480px', true) : this.canvasBg();
  }

  private renderSecList(
    items: readonly ListRow[],
    cur: number,
    scrollOld: number,
    width: number,
    size: number,
  ): { sc: number; html: string } {
    let y = 0;
    let fy = 0;
    let si = 0;
    let out = '';
    items.forEach((it) => {
      if (it.sec) {
        out += `<div class="sec" style="position:absolute;top:${y}px;width:${width}px">${it.sec}</div>`;
        y += 34;
        return;
      }
      const f = si === cur;
      if (f) fy = y;
      out += `<div data-i="${si}" class="row${this.fCls(f)}${it.dim ? ' dim' : ''}" style="position:absolute;top:${y}px;width:${width}px;font-size:${size}px"><span>${it.label}</span><span class="val"><span class="${it.cls ?? ''}">${it.value ?? ''}</span>${it.noChev ? '' : ICONS.chev}</span></div>`;
      si++;
      y += 57;
    });
    const sc = this.scrollFor(fy, 57, scrollOld, 432);
    return {
      sc,
      html: `<div style="position:absolute;left:0;top:48px;width:${width}px;height:432px;overflow:hidden"><div class="${this.scrolledAttr(scrollOld, sc)}position:absolute;left:0;top:${-sc}px;width:${width}px">${out}</div></div>`,
    };
  }

  /* The menu views draw only what is under them; the kit draws the menu. */
  private renderPicker(): string {
    return this.libBg();
  }

  private renderStack(): string {
    const s = this.st.stack;
    const g = s.g;
    if (!g) return this.canvasBg();
    const fr = this.gFrames(g);
    s.cur = Math.min(s.cur, Math.max(0, fr.length - 1));
    const key = this.keyOf(g);
    let h =
      this.canvasBg() +
      this.titleHtml(
        `<span style="display:inline-flex;align-items:center;gap:10px">${ICONS.stack('#ddd', 22)}${g.label} · ${hm(fr[0].abs)}</span>`,
        this.pgHtml(s.cur + 1, fr.length),
      );
    const r = Math.floor(s.cur / 4);
    const y = r * 119;
    const oldS = s.scroll;
    s.scroll = this.scrollFor(y, 107, oldS, 374);
    h += `<div style="position:absolute;left:0;top:48px;width:720px;height:388px;overflow:hidden"><div class="${this.scrolledAttr(oldS, s.scroll)}position:absolute;left:20px;top:${14 - s.scroll}px;width:680px">`;
    fr.forEach((f, i) => {
      const x = (i % 4) * 173;
      const yy = Math.floor(i / 4) * 119;
      h += `<div data-i="${i}" style="position:absolute;left:${x}px;top:${yy}px;width:161px;height:107px"><div style="position:absolute;inset:0;overflow:hidden">${this.scene(f, 'inset:0')}${f.rejected ? '<div style="position:absolute;inset:0;background:rgba(0,0,0,.45)"></div>' : ''}${this.versionBadge(f)}</div>
        <div class="fnum">${String(f.no).padStart(4, '0')}${f.ev !== '±0' && g.kind === 'bkt' ? ` · ${f.ev}` : ''}${g.kind === 'bkt' && f.film !== 'CLASSIC CHROME' ? ` · ${f.film}` : ''}</div>
        ${f === key ? `<div style="position:absolute;left:6px;top:6px" class="badge">${ICONS.key()}<span>KEY</span></div>` : ''}
        <div style="position:absolute;right:6px;top:6px">${f.rejected ? `<span class="rej">${ICONS.x()}</span>` : f.picked ? `<span class="pick">${ICONS.check()}</span>` : '<div class="open"></div>'}</div>
        </div>`;
    });
    if (fr.length) {
      h += this.ringAt('stack', g, (s.cur % 4) * 173, Math.floor(s.cur / 4) * 119, 161, 107);
    }
    h += '</div></div>';
    return (
      h +
      this.barHtml([
        ['OK', 'OPEN'],
        ['AE-L', 'PICK'],
        ['Fn', 'SET KEY'],
        ['Q', 'GROUP'],
        ['AF-L', 'COMPARE'],
      ])
    );
  }

  private renderActions(): string {
    const a = this.st.act;
    const g = a.g;
    if (!g) return this.canvasBg();
    const fr = this.gFrames(g);
    const key = this.keyOf(g);
    const items = this.actionItems(g);
    const rs = items.filter((x) => !x.sec);
    a.cur = Math.max(0, Math.min(a.cur, rs.length - 1));
    const np = fr.filter((f) => f.picked).length;
    const nr = fr.filter((f) => f.rejected).length;
    if (this.OPT.qStack === 'drawer') {
      return this.menuBg(a.from, this.st.inGroup ? this.st.photo : key);
    }
    const old = a.scroll || 0;
    a.scroll = this.scrollFor(a.cur * 57, 57, old, 432);
    let h = this.canvasBg() + this.titleHtml('GROUP ACTIONS', this.pgHtml(a.cur + 1, rs.length));
    h += `<div class="abs info-side" style="left:0;top:48px;width:260px;height:432px;border-right:1px solid #2c2c2c;padding:18px 18px 0 20px;box-sizing:border-box;display:flex;flex-direction:column;gap:14px">
      <div style="position:relative;width:222px;height:148px"><div style="position:absolute;left:8px;top:-8px;width:206px;height:148px;background:#3b3b3b"></div><div style="position:absolute;left:4px;top:-4px;width:214px;height:148px;background:#5a5a5a"></div>
      <div style="position:absolute;inset:0;overflow:hidden">${this.scene(key, 'inset:0')}</div><div style="position:absolute;left:6px;top:6px" class="badge">${ICONS.key()}<span>KEY ${String(key.no).padStart(4, '0')}</span></div></div>
      <div style="display:flex;flex-direction:column;gap:6px;font-size:19px"><div>${g.label}</div><div class="muted">${fr.length} FRAMES · ${hms(fr[0].abs)}</div>
      <div style="display:flex;align-items:center;gap:8px;margin-top:6px"><span class="pick">${ICONS.check()}</span><span>${np} PICKED</span></div>
      <div style="display:flex;align-items:center;gap:8px"><span class="rej">${ICONS.x()}</span><span>${nr} REJECTS</span></div></div></div>`;
    h += `<div class="abs" style="left:260px;top:48px;width:460px;height:432px;overflow:hidden"><div class="${this.scrolledAttr(old, a.scroll)}position:absolute;left:0;top:${-a.scroll}px;width:460px">${this.rowsHtml(rs, a.cur, 24)}</div></div>`;
    return h;
  }

  private zoomedHtml(
    p: Photo,
    W: number,
    H: number,
    z: number,
    c: readonly [number, number],
  ): string {
    const cx = clampC(c[0], z);
    const cy = clampC(c[1], z);
    const w = W * z;
    const h = w / 1.5;
    return `<div class="zs">${this.scene(p, `left:${W / 2 - cx * w}px;top:${H / 2 - cy * h}px;width:${w}px;height:${h}px`, true)}</div>`;
  }

  private renderCompare(): string {
    const c = this.st.cmp;
    if (!c) return this.canvasBg();
    if (!this.OPT.cmpFit && c.z < 2) c.z = 2;
    const same = c.a === c.b;
    const pane = (p: Photo, side: 0 | 1) => {
      const center = side === 1 && !c.linked ? c.c2 : c.c;
      return `<div class="cpane" data-side="${side}" style="position:relative;flex:1 1 0;overflow:hidden;background:#000">${this.zoomedHtml(p, 358, 392, c.z, center)}
        <div class="badge" style="position:absolute;left:12px;top:12px;font-size:17px">${c.g && p === this.keyOf(c.g) ? `${ICONS.key()} ` : ''}${String(p.no).padStart(4, '0')} · ${p.ss} · ${p.iso}${p.ev !== '±0' ? ` · ${p.ev}` : ''}${same && side === 1 ? ' · SAME' : ''}</div>
        <div style="position:absolute;right:12px;top:12px">${this.marksHtml(p) || '<div class="open"></div>'}</div>
        ${c.active === side ? '<div style="position:absolute;inset:0;border:3px solid #fff;pointer-events:none"></div>' : ''}</div>`;
    };
    const zLbl = c.z === 1 ? 'FIT (×1)' : `×${c.z}`;
    return (
      `<div class="abs" style="inset:0;background:#000"></div>
      <div class="title" style="height:44px"><div class="t">COMPARE</div><div style="display:flex;align-items:center;gap:8px;font-size:18px;color:#ccc">${ICONS.zoom}<span>${zLbl} · ${c.linked ? 'LINKED' : 'UNLINKED'}</span></div></div>
      <div style="position:absolute;left:0;top:44px;width:720px;height:392px;display:flex;gap:4px">${pane(c.a, 0)}${pane(c.b, 1)}</div>` +
      this.barHtml([
        [c.z === 1 ? '◀ ▶' : '▲▼◀▶', c.z === 1 ? 'FRAME' : 'PAN'],
        ['OK', 'SIDE'],
        ['REAR', 'ZOOM'],
        ['AE-L', 'PICK'],
        ['AF-L', c.linked ? 'UNLINK' : 'LINK'],
      ])
    );
  }

  private renderZoom(): string {
    const z = this.st.zoom;
    const p = this.st.photo;
    if (!z || !p) return this.canvasBg();
    const cx = clampC(z.c[0], z.z);
    const cy = clampC(z.c[1], z.z);
    return (
      this.zoomedHtml(p, 720, 480, z.z, z.c) +
      `<div class="scrimT" style="height:70px"></div>
      <div class="abs ov" style="left:20px;top:14px;width:680px;display:flex;justify-content:space-between;align-items:center"><div style="display:flex;align-items:center;gap:10px;font-size:22px">${ICONS.zoom}<span>×${z.z}</span><span class="ov-md" style="color:#e6e6e6;font-size:18px">${z.z >= 8 ? '· 100 %' : ''}</span></div><div class="ov-md" style="display:flex;align-items:center;gap:10px;font-size:20px">${this.marksHtml(p)}<span>${fno(p)}</span></div></div>
      <div class="abs" style="right:20px;bottom:60px;width:120px;height:80px;border:1.5px solid rgba(255,255,255,.85);overflow:hidden">${this.scene(p, 'inset:0;opacity:.75')}<div style="position:absolute;left:${(cx - 1 / (2 * z.z)) * 120}px;top:${(cy - 1 / (2 * z.z)) * 80}px;width:${120 / z.z}px;height:${80 / z.z}px;border:1.5px solid #fff;background:rgba(255,255,255,.25);box-sizing:border-box"></div></div>` +
      this.barHtml([
        ['REAR', 'ZOOM · FIT'],
        ['▲▼◀▶', 'PAN'],
        ['FRONT', 'NEXT'],
        ['AE-L', 'PICK'],
      ])
    );
  }

  private renderQPage(): string {
    const p = this.st.photo;
    if (!p) return this.canvasBg();
    return this.menuBg(this.st.qFrom ?? 'single', p);
  }

  /** The view a menu was opened from, under it. */
  private menuBg(from: ViewName, p: Photo | null): string {
    return from === 'lib' ? this.libBg() : from === 'stack' ? this.stackBg() : this.singleBg(p);
  }

  private renderSlotPick(): string {
    const s = this.st.slot;
    if (!s) return this.canvasBg();
    return this.menuBg(
      s.back === 'actions' ? this.st.act.from : (this.st.qFrom ?? 'single'),
      this.st.photo,
    );
  }

  private renderErase(): string {
    const e = this.st.er;
    return this.menuBg(e.from, e.p ?? (e.g ? this.keyOf(e.g) : null));
  }

  private renderPurge(): string {
    return this.canvasBg();
  }

  private renderRejects(): string {
    const s = this.st.rej;
    const rs = this.rejects();
    if (!rs.length) {
      return (
        this.canvasBg() +
        this.titleHtml('REJECTS', this.pgHtml(0, 0)) +
        '<div class="abs" style="left:40px;top:190px;width:640px;text-align:center;font-size:22px;color:#bbb">No rejects left.<br>Press DISP/BACK to return.</div>' +
        this.barHtml([['BACK', 'CLOSE']])
      );
    }
    s.cur = Math.min(s.cur, rs.length - 1);
    const r = Math.floor(s.cur / 4);
    const y = r * 119;
    const oldS = s.scroll;
    s.scroll = this.scrollFor(y, 107, oldS, 374);
    let h =
      this.canvasBg() + this.titleHtml(`REJECTS · ${mb(rs)} MB`, this.pgHtml(s.cur + 1, rs.length));
    h += `<div style="position:absolute;left:0;top:48px;width:720px;height:388px;overflow:hidden"><div class="${this.scrolledAttr(oldS, s.scroll)}position:absolute;left:20px;top:${14 - s.scroll}px;width:680px">`;
    rs.forEach((f, i) => {
      const x = (i % 4) * 173;
      const yy = Math.floor(i / 4) * 119;
      h += `<div data-i="${i}" style="position:absolute;left:${x}px;top:${yy}px;width:161px;height:107px"><div style="position:absolute;inset:0;overflow:hidden">${this.scene(f, 'inset:0')}<div style="position:absolute;inset:0;background:rgba(0,0,0,.35)"></div></div>
        <div class="fnum">${String(f.no).padStart(4, '0')}</div>
        <div style="position:absolute;right:6px;top:6px"><span class="rej">${ICONS.x()}</span></div></div>`;
    });
    h += this.ringAt(
      'rejects',
      rs.length,
      (s.cur % 4) * 173,
      Math.floor(s.cur / 4) * 119,
      161,
      107,
    );
    h += '</div></div>';
    return (
      h +
      this.barHtml([
        ['OK', 'INSPECT'],
        ['ERASE', 'UN-REJECT'],
        ['AE-L', 'PICK'],
        ['Q', 'ERASE ALL'],
      ])
    );
  }

  /* ---------- key handlers ---------- */

  private handleKey(view: ViewName, k: KeyCode): void {
    switch (view) {
      case 'single':
        this.keySingle(k);
        return;
      case 'lib':
        this.keyLib(k);
        return;
      case 'picker':
        this.keyPicker(k);
        return;
      case 'stack':
        this.keyStack(k);
        return;
      case 'actions':
        this.keyActions(k);
        return;
      case 'compare':
        this.keyCompare(k);
        return;
      case 'zoom':
        this.keyZoom(k);
        return;
      case 'qpage':
        this.keyQPage(k);
        return;
      case 'slotpick':
        this.keySlotPick(k);
        return;
      case 'erase':
        this.keyErase(k);
        return;
      case 'purge':
        this.keyPurge(k);
        return;
      case 'rejects':
        this.keyRejects(k);
        return;
    }
  }

  private keySingle(k: KeyCode): void {
    const p = this.st.photo;
    if (k === 'play') {
      const c = this.chrono();
      this.st.inGroup = null;
      this.st.disp = 0;
      const last = c.at(-1);
      this.st.photo = last ? this.itemPhoto(last) : null;
      return;
    }
    if (k === 'eraseLong') {
      this.stopMovie();
      if (!p) return;
      const g = p.group && this.gOn(p.group) ? p.group : null;
      if (!this.st.inGroup && g && this.OPT.stackGuard === 'safe')
        this.openErase(null, 'single', g);
      else this.openErase(p, 'single');
      return;
    }
    if (!p) {
      if (k === 'rl') this.openLib(0);
      return;
    }
    const isMovie = p.type === 'movie';
    const g = p.group && this.gOn(p.group) ? p.group : null;

    const m = this.st.movie;
    /* Movies take stock's keys: ▼ plays and pauses, ▲ stops, ◀▶ change
       the speed while playing and step frames while paused, MENU/OK
       pauses with the volume shown. */
    if (isMovie && m.volume) {
      if (k === 'up' || k === 'down') {
        m.vol = Math.max(0, Math.min(10, m.vol + (k === 'up' ? 1 : -1)));
        return;
      }
      if (k === 'ok') {
        m.volume = false;
        this.toggleMovie();
        return;
      }
      m.volume = false;
    }
    if (isMovie && m.started) {
      if (k === 'down') {
        this.toggleMovie();
        return;
      }
      if (k === 'up') {
        this.stopMovie();
        m.t = 0;
        m.speed = 0;
        m.started = false;
        return;
      }
      if ((k === 'left' || k === 'right') && m.playing) {
        m.speed = Math.max(
          0,
          Math.min(MOVIE_SPEEDS.length - 1, m.speed + (k === 'right' ? 1 : -1)),
        );
        return;
      }
      if (k === 'left' || k === 'right') {
        m.t = Math.max(0, Math.min(p.dur, m.t + (k === 'right' ? MOVIE_FRAME : -MOVIE_FRAME)));
        return;
      }
      if (k === 'ok' && m.playing) {
        this.toggleMovie();
        m.volume = true;
        return;
      }
    }
    if (isMovie && k === 'down') {
      this.toggleMovie();
      return;
    }

    /* ◀▶ and, as on stock, the front dial or control ring show the next
       picture: within a burst's frames while they are open. */
    if (k === 'left' || k === 'right' || k === 'fl' || k === 'fr') {
      this.stopMovie();
      m.t = 0;
      m.speed = 0;
      this.stepFrame(k === 'right' || k === 'fr' ? 1 : -1);
      return;
    }
    /* On the info pages ▲▼ turn them. Otherwise ▲ goes into a burst: its
       strip, then its grid; ▼ comes back out. */
    if (k === 'up') {
      if (this.st.disp === 2) this.st.infoPage = Math.min(2, this.st.infoPage + 1);
      else if (this.st.inGroup) this.openBurstGrid(this.st.inGroup);
      else if (g) this.st.inGroup = g;
      return;
    }
    if (k === 'down') {
      if (this.st.disp === 2) this.st.infoPage = Math.max(0, this.st.infoPage - 1);
      else if (this.st.inGroup) this.st.inGroup = null;
      return;
    }
    if (k === 'ok') {
      /* MENU/OK always raises THIS FRAME (THIS CLIP on a movie). */
      this.openFrameMenu('single');
      return;
    }
    if (k === 'back') {
      /* DISP/BACK leaves an open burst first. On the photo it cycles as
         stock: the photo, the clean photo, the info pages, then the
         rating, which returns to the photo. */
      if (this.st.inGroup) this.st.inGroup = null;
      else if (this.st.disp === 0) this.st.disp = 1;
      else if (this.st.disp === 1) {
        this.st.disp = 2;
        this.st.infoPage = 0;
      } else {
        this.st.disp = 0;
        this.openRating();
      }
      return;
    }
    if (k === 'rl') {
      /* Zooming out: a burst's grid comes before the library. */
      this.stopMovie();
      if (this.st.inGroup) this.openBurstGrid(this.st.inGroup);
      else this.openLib(0);
      return;
    }
    if (k === 'rr' || k === 'rp') {
      if (isMovie) return;
      this.openZoom(k === 'rp' ? 8 : 2);
      return;
    }
    if (k === 'ael') {
      if (!this.st.inGroup && g && this.OPT.stackGuard === 'safe') {
        this.st.inGroup = g;
        this.toast('Group opened · press again');
        return;
      }
      this.togglePick(p);
      return;
    }
    if (k === 'fn') {
      if (this.st.inGroup) {
        this.st.inGroup.key = p;
      } else if (this.OPT.groupToggle === 'fn') {
        this.toggleGrouped(p);
      } else {
        this.toast('Fn sets the key frame inside a group');
      }
      return;
    }
    if (k === 'afl') {
      const gg = this.st.inGroup ?? g;
      if (!gg) {
        this.compareNext(p, 'single');
        return;
      }
      const key = this.keyOf(gg);
      const fr = this.gFrames(gg);
      this.openCompare(gg, key, p === key ? fr[(fr.indexOf(p) + 1) % fr.length] : p, 'single');
      return;
    }
    if (k === 'q') {
      /* Q edits, as stock Q opens RAW CONVERSION; a movie's edits are in
         its actions. */
      if (isMovie) this.openFrameMenu('single');
      else this.onEdit?.(p);
      return;
    }
    if (k === 'erase') {
      if (!this.st.inGroup && g && this.OPT.stackGuard === 'safe') {
        this.st.inGroup = g;
        this.toast('Group opened · press again');
        return;
      }
      this.toggleReject(p);
    }
  }

  private keyLib(k: KeyCode): void {
    const L = this.st.lib;
    const tabs = this.OPT.layout === 'tabs';
    const setTab = (t: number) => {
      if (L.tab !== t && L.tab === 1) L.pickHeld = null;
      L.tab = t;
    };
    const tabName = () => {
      if (this.hideTabs() || (!tabs && !this.OPT.header)) this.toast(LIBRARY_TABS[L.tab].name);
    };
    if (k === 'fl' || k === 'fr') {
      setTab((L.tab + (k === 'fr' ? 1 : -1) + LIBRARY_TABS.length) % LIBRARY_TABS.length);
      tabName();
      return;
    }
    if (k === 'play') {
      L.pickHeld = null;
      this.st.view = 'single';
      return;
    }
    if (k === 'eraseLong') {
      let p: Photo | null = null;
      let g: PhotoGroup | null = null;
      if (this.gridTab(L.tab) && !L.rail) {
        const flat = this.gridSections(L.tab).flatMap((x) => x.items);
        const it = flat[this.gridCur(L.tab)];
        if (it) {
          if (it.stack) g = it.stack;
          else p = it.photo ?? null;
        }
      }
      this.openErase(p, 'lib', g);
      return;
    }
    if (L.rail) {
      const prevK = tabs ? 'left' : 'up';
      const nextK = tabs ? 'right' : 'down';
      const inK = tabs ? 'down' : 'right';
      if (k === prevK || k === nextK) {
        setTab((L.tab + (k === nextK ? 1 : -1) + LIBRARY_TABS.length) % LIBRARY_TABS.length);
        return;
      }
      if (k === inK || k === 'ok') {
        L.rail = false;
        return;
      }
      if (k === 'back' || k === 'rr') {
        L.pickHeld = null;
        this.st.view = 'single';
      }
      return;
    }
    const toRail = () => {
      L.rail = true;
    };

    if (this.gridTab(L.tab)) {
      const secs = this.gridSections(L.tab);
      const flat = secs.flatMap((s) => s.items);
      const getCur = () => this.gridCur(L.tab);
      const setCur = (v: number) => this.setGridCur(L.tab, v);
      if (!flat.length) {
        if (k === 'left' || k === 'up') toRail();
        if (k === 'back' || k === 'rr') {
          L.pickHeld = null;
          this.st.view = 'single';
        }
        return;
      }
      const it = flat[getCur()];
      if (this.filmOn(L.tab)) {
        const starts: number[] = [];
        let n = 0;
        secs.forEach((s) => {
          starts.push(n);
          n += s.items.length;
        });
        const si = starts.filter((x) => x <= getCur()).length - 1;
        if (k === 'left') {
          if (getCur() === 0) toRail();
          else setCur(getCur() - 1);
          return;
        }
        if (k === 'right') {
          setCur(Math.min(flat.length - 1, getCur() + 1));
          return;
        }
        if (k === 'up') {
          if (tabs && si === 0) toRail();
          else setCur(getCur() > starts[si] ? starts[si] : starts[Math.max(0, si - 1)]);
          return;
        }
        if (k === 'down') {
          if (si < starts.length - 1) setCur(starts[si + 1]);
          return;
        }
        if (k === 'rl') {
          this.toast('Filmstrip shows one row · switch the layout on the page for the grid');
          return;
        }
      } else {
        const lay = this.gridLayout(secs, this.gm(this.geo().w, L.cols));
        const pos = this.gridPos(lay, getCur());
        if (k === 'left' && pos.c === 0 && !tabs) {
          toRail();
          return;
        }
        if (k === 'up' && pos.r === 0 && tabs) {
          toRail();
          return;
        }
        if (k === 'left' || k === 'right' || k === 'up' || k === 'down') {
          setCur(this.gridMove(lay, getCur(), k));
          return;
        }
        const lv = this.levels();
        if (k === 'rl') {
          const i = lv.indexOf(L.cols);
          if (i < lv.length - 1) L.cols = lv[i + 1];
          else this.toCalendar(this.itemPhoto(it));
          return;
        }
        if (k === 'rr' && L.cols > this.S.cols) {
          L.cols = lv[Math.max(0, lv.indexOf(L.cols) - 1)];
          return;
        }
      }
      const p = this.itemPhoto(it);
      if (k === 'ok') {
        if (it.stack) this.openStack(it.stack, 'lib', 0);
        else {
          this.st.photo = p;
          if (it.version !== undefined) this.shownVersion.set(p, it.version);
          this.st.inGroup = null;
          L.pickHeld = null;
          this.st.view = 'single';
          this.st.disp = 0;
        }
        return;
      }
      if (k === 'rr' || k === 'back') {
        this.st.photo = p;
        this.st.inGroup = null;
        L.pickHeld = null;
        this.st.view = 'single';
        return;
      }
      if (k === 'q') {
        if (it.stack) this.openActions(it.stack, 'lib');
        else if (p.type === 'movie') {
          this.st.photo = p;
          this.openFrameMenu('lib');
        } else this.onEdit?.(p);
        return;
      }
      if (k === 'ael') {
        if (it.stack) this.toast('Open group first');
        else this.togglePick(p);
        return;
      }
      if (k === 'erase') {
        if (it.stack) this.toast('Open group first');
        else this.toggleReject(p);
        return;
      }
      if (k === 'fn') {
        if (L.tab === 0 && this.OPT.groupToggle === 'fn') {
          this.toggleGrouped(p);
          return;
        }
        if (it.stack) {
          this.toast('Open group first');
          return;
        }
      }
      if (k === 'afl') {
        if (it.stack) {
          const fr = this.gFrames(it.stack);
          const key = this.keyOf(it.stack);
          const other = fr.find((f) => f !== key) ?? key;
          this.openCompare(it.stack, key, other, 'lib');
        } else {
          this.st.photo = p;
          this.compareNext(p, 'lib');
        }
      }
      return;
    }

    if (L.tab === DAYS) {
      if (this.OPT.daysView === 'sessions') {
        const ss = this.sessionRows();
        if (k === 'left' && !tabs) {
          toRail();
          return;
        }
        if (k === 'up' && tabs && L.dcur === 0) {
          toRail();
          return;
        }
        if (k === 'up' || k === 'down') {
          L.dcur = Math.max(0, Math.min(ss.length - 1, L.dcur + (k === 'down' ? 1 : -1)));
          return;
        }
        if (k === 'ok' || k === 'right' || k === 'rr') {
          const s = ss[L.dcur];
          if (!s || !s.items.length) return;
          const flat = this.libFlat();
          const i = this.itemIndexOf(this.itemPhoto(s.items[0]), flat);
          L.tab = 0;
          L.cur = Math.max(0, i);
          return;
        }
        if (k === 'back') this.st.view = 'single';
        return;
      }
      const days = this.daysWithPhotos();
      if (
        (k === 'left' && !tabs && L.dcur === 0) ||
        (k === 'up' && tabs && this.calMove(days, L.dcur, 'up') === L.dcur)
      ) {
        toRail();
        return;
      }
      if (k === 'left' || k === 'right' || k === 'up' || k === 'down') {
        L.dcur = this.calMove(days, L.dcur, k);
        return;
      }
      if (k === 'ok' || k === 'rr') {
        const d = days[L.dcur];
        const flat = this.libFlat();
        const i = flat.findIndex((it) => dayOf(this.itemPhoto(it).abs) === d);
        L.tab = 0;
        L.cur = Math.max(0, i);
        return;
      }
      if (k === 'back') this.st.view = 'single';
      return;
    }

    const rs = this.menuItems().filter((x) => !x.sec);
    const it = rs[L.scur];
    if (k === 'up' && tabs && L.scur === 0) {
      toRail();
      return;
    }
    if (k === 'up' || k === 'down') {
      L.scur = Math.max(0, Math.min(rs.length - 1, L.scur + (k === 'down' ? 1 : -1)));
      return;
    }
    if (k === 'back') {
      this.st.view = 'single';
      return;
    }
    if (this.OPT.menuNav === 'selector') {
      if (k === 'left' && !tabs) {
        toRail();
        return;
      }
      if (it.k && MULTI_KEYS.includes(it.k)) {
        if (k === 'ok' || k === 'right') {
          this.openPicker(it.k);
          return;
        }
        if (k === 'rr' || k === 'rl') {
          this.changeSetting(it.k, k === 'rl' ? -1 : 1);
          return;
        }
      } else if (it.k && (k === 'ok' || k === 'right' || k === 'rr' || k === 'rl')) {
        this.changeSetting(it.k, 1);
        return;
      }
      if (k === 'rr') {
        this.st.view = 'single';
        return;
      }
    } else if (this.OPT.menuNav === 'fuji') {
      if (k === 'left' && !tabs) {
        toRail();
        return;
      }
      if (it.k && (k === 'ok' || k === 'right' || k === 'rr' || k === 'rl')) {
        this.changeSetting(it.k, k === 'rl' ? -1 : 1);
        return;
      }
      if (k === 'rr') {
        this.st.view = 'single';
        return;
      }
    } else {
      if (k === 'rr') {
        this.st.view = 'single';
        return;
      }
      if (k === 'left' && (!it.k || !MULTI_KEYS.includes(it.k)) && !tabs) {
        toRail();
        return;
      }
      if (it.k) {
        if (k === 'ok' || k === 'right' || (k === 'left' && MULTI_KEYS.includes(it.k))) {
          this.changeSetting(it.k, k === 'left' ? -1 : 1);
        }
        return;
      }
    }
    if (k !== 'ok' && k !== 'right') return;
    if (it.a === 'stock') this.toast(`Stock ${it.label} screen`);
    else if (it.a === 'purge') {
      if (!this.rejects().length) this.toast('No rejects on the card');
      else {
        this.st.purgeFrom = null;
        this.st.view = 'purge';
        this.st.purge = 0;
      }
    } else if (it.a === 'erase' && this.st.photo) {
      this.openErase(this.st.photo, 'lib');
    }
  }

  private keyPicker(k: KeyCode): void {
    const pk = this.st.pick;
    if (!pk) return;
    const sp = this.settingSpec(pk.k);
    if (!sp) return;
    const opts = sp.opts;
    if (k === 'up' || k === 'down') {
      pk.cur = Math.max(0, Math.min(opts.length - 1, pk.cur + (k === 'down' ? 1 : -1)));
      return;
    }
    if (k === 'back' || k === 'left') {
      this.st.view = 'lib';
      return;
    }
    if (k === 'ok' || k === 'right') {
      this.setSetting(pk.k, opts[pk.cur].v as CardSettings[typeof pk.k]);
      this.st.view = 'lib';
    }
  }

  private keyStack(k: KeyCode): void {
    const s = this.st.stack;
    if (!s.g) {
      this.st.view = s.from;
      return;
    }
    const fr = this.gFrames(s.g);
    const f = fr[s.cur];
    if (!f) {
      this.st.view = s.from;
      return;
    }
    /* A burst's grid opened from its strip steps back out to the strip
       on the focused frame: DISP/BACK, or ▼ from the last row. */
    const g = s.g;
    const toStrip = () => {
      this.st.photo = f;
      this.st.inGroup = this.gOn(g) ? g : null;
      this.st.view = 'single';
    };
    const fromStrip = s.from === 'single';
    const lastRow = Math.floor(s.cur / 4) === Math.floor((fr.length - 1) / 4);
    if (k === 'left') s.cur = Math.max(0, s.cur - 1);
    else if (k === 'right') s.cur = Math.min(fr.length - 1, s.cur + 1);
    else if (k === 'up') s.cur = Math.max(0, s.cur - 4);
    else if (k === 'down' && fromStrip && lastRow) toStrip();
    else if (k === 'down') s.cur = Math.min(fr.length - 1, s.cur + 4);
    else if (k === 'back' && fromStrip) toStrip();
    else if (k === 'fl' || k === 'fr') {
      const gs = this.groupRows();
      const gi = gs.indexOf(s.g);
      if (gs.length > 1 && gi >= 0) {
        s.g = gs[(gi + (k === 'fr' ? 1 : -1) + gs.length) % gs.length];
        s.cur = 0;
        s.scroll = 0;
      }
    } else if (k === 'ok' || k === 'rr' || k === 'rp') {
      this.st.photo = f;
      this.st.inGroup = this.gOn(s.g) ? s.g : null;
      this.st.view = 'single';
      this.st.disp = 0;
      if (k === 'rp') this.openZoom(8);
    } else if (k === 'ael') this.togglePick(f);
    else if (k === 'fn') s.g.key = f;
    else if (k === 'q') this.openActions(s.g, 'stack', f);
    else if (k === 'afl') {
      const key = this.keyOf(s.g);
      this.openCompare(s.g, key, f === key ? fr[(s.cur + 1) % fr.length] : f, 'stack');
    } else if (k === 'erase') this.toggleReject(f);
    else if (k === 'eraseLong') this.openErase(f, 'stack', s.g);
    else if (k === 'back' || k === 'play') this.st.view = s.from === 'stack' ? 'single' : s.from;
    else if (k === 'rl') this.openLib(0, this.keyOf(s.g));
  }

  private keyActions(k: KeyCode): void {
    const a = this.st.act;
    const g = a.g;
    if (!g) {
      this.st.view = a.from;
      return;
    }
    const rs = this.actionRows(g);
    const fr = this.gFrames(g);
    if (k === 'up' || k === 'down') {
      a.cur = Math.max(0, Math.min(rs.length - 1, a.cur + (k === 'down' ? 1 : -1)));
      return;
    }
    if (k === 'back' || k === 'q') {
      this.st.view = a.from;
      return;
    }
    const frameTarget = a.frame ?? (a.from === 'single' && this.st.inGroup ? this.st.photo : null);
    /* Fn turns the tools back to the frame. */
    if (this.OPT.qStack === 'drawer' && frameTarget && k === 'fn') {
      this.st.photo = frameTarget;
      this.st.q = 0;
      this.st.qScroll = 0;
      this.st.qFrom = a.from;
      this.st.qGroup = g;
      this.st.view = 'qpage';
      return;
    }
    const r = rs[a.cur];
    if (r.a === 'rate' && (k === 'left' || k === 'right' || k === 'ok')) {
      const keep = fr.filter((f) => !f.rejected);
      const cur = keep.length ? Math.max(0, ...keep.map((f) => f.rating)) : 0;
      const n =
        k === 'ok' && cur === 5 ? 0 : Math.max(0, Math.min(5, cur + (k === 'left' ? -1 : 1)));
      keep.forEach((f) => {
        f.rating = n;
      });
      this.toast(
        n
          ? `RATED ${keep.length} NON-REJECTED FRAMES · ${n}★`
          : `CLEARED RATINGS ON ${keep.length} FRAMES`,
      );
      return;
    }
    if (k !== 'ok' && k !== 'right') return;
    if (r.a === 'key') {
      this.openStack(g, a.from, fr.indexOf(this.keyOf(g)));
      this.toast('Choose a frame, then press Fn');
    } else if (r.a === 'protect') {
      const on = !fr.every((f) => f.protect);
      fr.forEach((f) => {
        f.protect = on;
      });
      this.toast(on ? 'GROUP PROTECTED' : 'PROTECTION OFF');
    } else if (r.a === 'edit') {
      /* Leaving the editor comes back to the view the actions were opened
         from. */
      this.st.view = a.from;
      this.onEdit?.(this.keyOf(g));
    } else if (r.a === 'load') {
      const key = this.keyOf(g);
      if (!key.c) this.toast('No recipe stored with this group');
      else this.openSlotPick(key.recipe, 'actions');
    } else if (r.a === 'cmp') {
      const ps = fr.filter((f) => f.picked);
      if (ps.length < 2) this.toast('Pick at least two frames first');
      else this.openCompare(g, ps[0], ps[1], 'actions');
    } else if (r.a === 'ungroup') {
      g.ungrouped = !g.ungrouped;
      this.refresh();
      this.toast(g.ungrouped ? `${fr.length} FRAMES SHOWN ONE BY ONE` : 'STACKED AGAIN');
      if (g.ungrouped) {
        this.st.inGroup = null;
        this.st.view = a.from === 'stack' ? 'lib' : a.from;
      }
    } else if (r.a === 'grouped') {
      this.st.inGroup = null;
      this.changeSetting('grouped');
      this.st.view = a.from === 'stack' ? 'single' : a.from;
      if (this.st.view === 'single') this.st.photo = this.keyOf(g);
    } else if (r.a === 'reject') {
      const others = fr.filter((f) => !f.picked && !f.rejected && !f.protect);
      if (!others.length) {
        this.toast('Nothing to mark');
        return;
      }
      others.forEach((f) => {
        f.rejected = true;
      });
      this.toast(`${others.length} FRAMES MARKED REJECT`);
    }
  }

  private keyCompare(k: KeyCode): void {
    const c = this.st.cmp;
    if (!c) return;
    const fr = c.g ? this.gFrames(c.g) : (c.list ?? []).filter((x) => !x.erased);
    const minZ = this.OPT.cmpFit ? 1 : 2;
    const stepFrame = (d: number) => {
      if (!fr.length) return;
      const side = c.active ? 'b' : 'a';
      const other = c.active ? 'a' : 'b';
      let i = fr.indexOf(c[side]);
      for (let t = 0; t < fr.length; t++) {
        i = (i + d + fr.length) % fr.length;
        if (fr.length <= 2 || fr[i] !== c[other]) break;
      }
      c[side] = fr[i];
    };
    const step = (0.06 / Math.max(1, c.z)) * 4;
    const mv = (dx: number, dy: number) => {
      const t = c.linked || c.active === 0 ? c.c : c.c2;
      t[0] = Math.min(1, Math.max(0, t[0] + dx));
      t[1] = Math.min(1, Math.max(0, t[1] + dy));
    };
    if (c.z === 1 && (k === 'left' || k === 'right')) stepFrame(k === 'right' ? 1 : -1);
    else if (k === 'left') mv(-step, 0);
    else if (k === 'right') mv(step, 0);
    else if (k === 'up') mv(0, -step);
    else if (k === 'down') mv(0, step);
    else if (k === 'ok') c.active = c.active === 0 ? 1 : 0;
    else if (k === 'fl' || k === 'fr') stepFrame(k === 'fr' ? 1 : -1);
    else if (k === 'ael') this.togglePick(c.active ? c.b : c.a);
    else if (k === 'fn') {
      const p = c.active ? c.b : c.a;
      if (c.g) {
        c.g.key = p;
        this.toast(`KEY FRAME ${String(p.no).padStart(4, '0')}`);
      } else this.toast('Fn sets the key frame inside a group');
    } else if (k === 'afl') {
      c.linked = !c.linked;
      c.c2 = [c.c[0], c.c[1]];
    } else if (k === 'rr') c.z = Math.min(8, c.z * 2);
    else if (k === 'rl') c.z = Math.max(minZ, c.z / 2);
    else if (k === 'rp') c.z = c.z === 8 ? minZ : 8;
    else if (k === 'erase') this.toggleReject(c.active ? c.b : c.a);
    else if (k === 'eraseLong') this.openErase(c.active ? c.b : c.a, 'compare', c.g);
    else if (k === 'back') this.st.view = c.from;
  }

  private keyZoom(k: KeyCode): void {
    const z = this.st.zoom;
    const p = this.st.photo;
    if (!z || !p) {
      this.st.view = 'single';
      return;
    }
    const step = 0.25 / z.z;
    if (k === 'left') z.c[0] = Math.max(0, z.c[0] - step);
    else if (k === 'right') z.c[0] = Math.min(1, z.c[0] + step);
    else if (k === 'up') z.c[1] = Math.max(0, z.c[1] - step);
    else if (k === 'down') z.c[1] = Math.min(1, z.c[1] + step);
    else if (k === 'rr') z.z = Math.min(8, z.z * 2);
    else if (k === 'rl') {
      if (z.z <= 2) this.st.view = 'single';
      else z.z /= 2;
    } else if (k === 'rp' || k === 'ok' || k === 'back') {
      this.st.view = 'single';
    } else if (k === 'fl' || k === 'fr') {
      const d = k === 'fr' ? 1 : -1;
      if (this.st.inGroup) {
        const fr = this.gFrames(this.st.inGroup);
        this.st.photo = fr[(fr.indexOf(p) + d + fr.length) % fr.length];
      } else {
        const l = this.navList();
        const i = this.itemIndexOf(p, l);
        this.st.photo = this.itemPhoto(l[(i + d + l.length) % l.length]);
      }
      if (this.st.photo?.type === 'movie') this.st.view = 'single';
    } else if (k === 'ael') this.togglePick(p);
    else if (k === 'fn') {
      if (this.st.inGroup) {
        this.st.inGroup.key = p;
        this.toast(`KEY FRAME ${String(p.no).padStart(4, '0')}`);
      }
    } else if (k === 'erase') this.toggleReject(p);
    else if (k === 'eraseLong') this.openErase(p, 'zoom');
  }

  private keyQPage(k: KeyCode): void {
    const p = this.st.photo;
    if (!p) return;
    const rs = this.qRows(p);
    const r = rs[this.st.q];
    const from = this.st.qFrom ?? 'single';
    const close = () => {
      this.st.view = from;
      this.st.qFrom = null;
      this.st.qGroup = null;
      this.st.qRate = false;
      this.st.qRateOnly = false;
    };
    /* RATING open in the drawer: ◀▶ or ▲▼ set the stars, as stock's
       rating does; OK or BACK put them away, and lower the drawer when
       DISP/BACK opened it to rate. */
    if (this.st.qRate) {
      if (k === 'left' || k === 'right' || k === 'up' || k === 'down')
        p.rating = Math.max(0, Math.min(5, p.rating + (k === 'right' || k === 'up' ? 1 : -1)));
      else if (k === 'ok' || k === 'back') {
        if (this.st.qRateOnly) close();
        else this.st.qRate = false;
      }
      return;
    }
    /* The front dial or control ring shows the next picture with the
       drawer still up, so a shoot is sorted by turning and pressing. */
    if (k === 'fl' || k === 'fr') {
      if (from === 'single') this.stepFrame(k === 'fr' ? 1 : -1);
      return;
    }
    /* The drawer at the bottom of single view's stack: ◀▶ move along its
       tools, ▲ lowers it. */
    if (k === 'left' || k === 'right') {
      this.st.q = Math.max(0, Math.min(rs.length - 1, this.st.q + (k === 'right' ? 1 : -1)));
      return;
    }
    if (k === 'down') return;
    if (k === 'up' || k === 'back' || k === 'q') {
      close();
      return;
    }
    const grp = this.drawerGroup();
    /* Fn, the one alternate, turns what the tools act on: the shown
       version or the whole burst instead of the frame. */
    if (k === 'fn' && this.hasVersionScope(p)) {
      this.onVersionScope?.(p, this.shownVersionOf(p));
      return;
    }
    if (k === 'fn' && grp) {
      this.openActions(grp, from, p);
      this.st.qFrom = null;
      this.st.qGroup = null;
      return;
    }
    if (k === 'ael') {
      this.togglePick(p);
      return;
    }
    if (k !== 'ok') return;
    if (r.a === 'rate') this.st.qRate = true;
    else if (r.a === 'pick') this.togglePick(p);
    else if (r.a === 'grouped') {
      this.st.inGroup = null;
      this.changeSetting('grouped');
    } else if (r.a === 'protect') p.protect = !p.protect;
    else if (r.a === 'reject') {
      p.rejected = !p.rejected;
      if (p.rejected) p.picked = false;
      this.badgePopPhoto = p;
    } else if (r.a === 'edit' || r.a === 'versions') {
      /* Leaving for another screen comes back to the photo, not the
         actions' level of the stack. */
      this.st.view = this.st.qFrom ?? 'single';
      this.st.qFrom = null;
      this.st.qGroup = null;
      this.st.disp = 0;
      if (r.a === 'edit') this.onEdit?.(p);
      else this.onVersions?.(p);
    } else if (r.a === 'stock') this.toast(`Stock ${r.label} screen for ${fno(p)}`);
    else if (r.a === 'load') {
      if (!p.c) this.toast('No recipe stored with this frame');
      else this.openSlotPick(p.recipe, 'qpage');
    } else if (r.a === 'send') this.toast('Stock image transfer');
    else if (r.a === 'menu') {
      close();
      this.openLib(TOOLS);
      this.st.lib.scur = 0;
    }
  }

  private keySlotPick(k: KeyCode): void {
    const s = this.st.slot;
    if (!s) return;
    if (k === 'up' || k === 'down') {
      s.cur = Math.max(0, Math.min(CUSTOM_SLOTS.length - 1, s.cur + (k === 'down' ? 1 : -1)));
      return;
    }
    if (k === 'back' || k === 'left') {
      this.st.view = s.back;
      return;
    }
    if (k === 'ok' || k === 'right') {
      const slot = CUSTOM_SLOTS[s.cur];
      this.liveSlots[slot] = s.recipe;
      this.toast(`${slot} SET TO ${s.recipe}`);
      this.st.view = s.back;
    }
  }

  private keyErase(k: KeyCode): void {
    const e = this.st.er;
    const rs = this.eraseRows(e);
    const back = () => {
      this.st.view = this.safeView(e.from);
    };
    if (k === 'up' || k === 'down') {
      e.cur = Math.max(0, Math.min(rs.length - 1, e.cur + (k === 'down' ? 1 : -1)));
      return;
    }
    if (k === 'back' || k === 'erase' || k === 'eraseLong') {
      back();
      return;
    }
    if (k !== 'ok') return;
    const a = rs[e.cur].a;
    const p = e.p;
    if (a === 'all' && p) {
      if (p.protect) {
        this.toast('Frame is protected');
        return;
      }
      if (this.versions?.saved(p)) {
        /* The saved versions stay, as JPEGs of their own. */
        p.raw = false;
        p.jpeg = false;
        this.toast('RAW AND CAMERA JPEG ERASED · VERSIONS KEPT');
      } else {
        this.removePhoto(p);
        this.toast('ERASED');
      }
      back();
    } else if (a === 'with-versions' && p) {
      if (p.protect) {
        this.toast('Frame is protected');
        return;
      }
      this.versions?.erase(p);
      this.removePhoto(p);
      this.toast('ERASED WITH ITS VERSIONS');
      back();
    } else if (a === 'jpeg' && p) {
      if (p.protect) {
        this.toast('Frame is protected');
        return;
      }
      p.jpeg = false;
      this.toast('JPEG ERASED · RAW KEPT');
      back();
    } else if (a === 'others' && e.g) {
      const o = this.gFrames(e.g).filter((f) => !f.picked && !f.rejected && !f.protect);
      if (!o.length) {
        this.toast('Nothing to mark');
        return;
      }
      o.forEach((f) => {
        f.rejected = true;
      });
      this.toast(`${o.length} FRAMES MARKED REJECT`);
      back();
    } else if (a === 'purge') {
      if (!this.rejects().length) {
        this.toast('No rejects on the card');
        return;
      }
      this.st.purgeFrom = e.from;
      this.st.purge = 0;
      this.st.view = 'purge';
    } else back();
  }

  private keyPurge(k: KeyCode): void {
    const r = this.rejects();
    const rs = this.purgeRows(r);
    if (k === 'up' || k === 'down') {
      this.st.purge = Math.max(0, Math.min(rs.length - 1, this.st.purge + (k === 'down' ? 1 : -1)));
      return;
    }
    const back = () => {
      this.st.view = this.safeView(this.st.purgeFrom ?? 'lib');
      this.st.purgeFrom = null;
    };
    if (k === 'back') {
      back();
      return;
    }
    if (k === 'ok' || (k === 'right' && rs[this.st.purge].a === 'review')) {
      const a = rs[this.st.purge].a;
      if (a === 'review') {
        this.st.rej = { cur: 0, scroll: 0, from: this.st.purgeFrom ?? 'lib' };
        this.st.view = 'rejects';
        return;
      }
      if (a === 'do') {
        const n = r.length;
        const m = mb(r);
        r.forEach((p) => {
          p.erased = true;
        });
        this.refresh();
        if (this.st.photo?.erased) {
          this.st.inGroup = null;
          const l = this.chrono();
          const last = l.at(-1);
          this.st.photo = last ? this.itemPhoto(last) : null;
        }
        this.toast(`${n} FRAMES ERASED · ${m} MB FREE`);
      }
      back();
    }
  }

  private keyRejects(k: KeyCode): void {
    const s = this.st.rej;
    const rs = this.rejects();
    const f = rs[s.cur];
    if (k === 'back' || k === 'play') {
      this.st.view = this.safeView(s.from || 'lib');
      return;
    }
    if (!f) return;
    if (k === 'left') s.cur = Math.max(0, s.cur - 1);
    else if (k === 'right') s.cur = Math.min(rs.length - 1, s.cur + 1);
    else if (k === 'up') s.cur = Math.max(0, s.cur - 4);
    else if (k === 'down') s.cur = Math.min(rs.length - 1, s.cur + 4);
    else if (k === 'ok') {
      this.st.photo = f;
      this.st.inGroup = f.group && this.gOn(f.group) ? f.group : null;
      this.st.view = 'single';
      this.st.disp = 0;
    } else if (k === 'erase') {
      f.rejected = false;
    } else if (k === 'ael') {
      this.togglePick(f);
    } else if (k === 'q' || k === 'eraseLong') {
      this.st.purgeFrom = s.from;
      this.st.purge = 0;
      this.st.view = 'purge';
    }
  }

  /* ---------- per-view fixed-slot hints ---------- */

  currentHints(): HintMap {
    switch (this.st.view) {
      case 'single': {
        const p = this.st.photo;
        if (p && p.type === 'movie') {
          const m = this.st.movie;
          if (m.volume) return { ud: 'Volume', ok: 'Resume', disp: 'Display', rd: 'Library' };
          if (m.started)
            return {
              lr: m.playing ? 'Speed' : 'Frame',
              ud: m.playing ? '▲ Stop · ▼ Pause' : '▲ Stop · ▼ Play',
              ok: m.playing ? 'Volume' : 'This clip',
              disp: 'Display',
              rd: 'Library',
            };
          return {
            lr: 'Other file',
            ud: '▼ Play',
            ok: 'This clip',
            disp: 'Display',
            rd: 'Library',
            q: 'Clip actions',
            erase: 'Reject / hold',
          };
        }
        const g = p?.group && this.gOn(p.group) ? p.group : null;
        const ud =
          this.st.disp === 2
            ? '▲ More info · ▼ Less'
            : this.st.inGroup
              ? '▲ Burst grid · ▼ Close burst'
              : g
                ? '▲ Open burst'
                : '';
        const ok = 'This frame';
        const rd = this.st.inGroup ? 'Burst grid / zoom' : 'Library / zoom';
        if (this.st.disp === 2) {
          return {
            lr: this.st.inGroup ? 'Group frame' : 'Next',
            ud,
            ok,
            disp: this.st.inGroup ? 'Close burst' : 'Rating',
            rd,
            rp: '100%',
            fd: 'Next',
            q: 'Edit',
            fn: this.st.inGroup
              ? 'Key frame'
              : this.OPT.groupToggle === 'fn'
                ? this.S.grouped
                  ? 'Flat view'
                  : 'Grouped'
                : '',
            ael: 'Pick',
            afl: 'Compare',
            erase: 'Reject / hold',
          };
        }
        return {
          lr: this.st.inGroup ? 'Group frame' : 'Next',
          ud,
          ok,
          disp: this.st.inGroup ? 'Close burst' : this.st.disp === 1 ? 'Info' : 'Clean',
          rd,
          rp: '100%',
          fd: 'Next',
          q: 'Edit',
          fn: this.st.inGroup
            ? 'Key frame'
            : this.OPT.groupToggle === 'fn'
              ? this.S.grouped
                ? 'Flat view'
                : 'Grouped'
              : '',
          ael: 'Pick',
          afl: 'Compare',
          erase: 'Reject / hold',
        };
      }
      case 'lib': {
        const L = this.st.lib;
        const tabs = this.OPT.layout === 'tabs';
        if (L.rail) {
          return {
            lr: tabs ? 'Switch tab' : '▶ Enter tab',
            ud: tabs ? '▼ Enter tab' : 'Switch tab',
            ok: 'Enter tab',
            disp: 'Photo',
            fd: 'Switch tab',
          };
        }
        if ((L.tab === 0 || L.tab === 1) && this.filmOn(L.tab)) {
          return {
            lr: 'Move',
            ud: L.tab === 0 ? 'Session' : 'Start / end',
            ok: 'Open',
            disp: 'Photo',
            fd: 'Switch tab',
            q: 'Actions',
            fn:
              L.tab === 0 && this.OPT.groupToggle === 'fn'
                ? this.S.grouped
                  ? 'Flat view'
                  : 'Grouped'
                : '',
            ael: L.tab === 1 ? 'Unpick' : 'Pick',
            afl: 'Compare',
            erase: 'Reject / hold',
          };
        }
        if (L.tab === 0) {
          return {
            lr: 'Move',
            ud: tabs ? 'Move · ▲ tabs' : 'Move',
            ok: 'Open',
            disp: 'Photo',
            rd: 'Grid size',
            fd: 'Switch tab',
            q: 'Actions',
            fn: this.OPT.groupToggle === 'fn' ? (this.S.grouped ? 'Flat view' : 'Grouped') : '',
            ael: 'Pick',
            afl: 'Compare',
            erase: 'Reject / hold',
          };
        }
        if (L.tab === 1) {
          return {
            lr: 'Move',
            ud: tabs ? 'Move · ▲ tabs' : 'Move',
            ok: 'Open',
            disp: 'Photo',
            rd: 'Grid size',
            fd: 'Switch tab',
            q: 'Actions',
            ael: 'Unpick',
            afl: 'Compare',
            erase: 'Reject / hold',
          };
        }
        if (L.tab === DAYS) {
          return this.OPT.daysView === 'sessions'
            ? {
                ud: tabs ? 'Session · ▲ tabs' : 'Session',
                ok: 'Open session',
                disp: 'Photo',
                fd: 'Switch tab',
              }
            : {
                lr: 'Day',
                ud: tabs ? 'Week · ▲ tabs' : 'Week',
                ok: 'Show day',
                disp: 'Photo',
                fd: 'Switch tab',
              };
        }
        return {
          lr: this.OPT.menuNav === 'selector' ? '▶ Open / ◀ tabs' : 'Change value',
          ud: 'Item',
          ok: 'Choose / toggle',
          disp: 'Photo',
          rd: 'Quick cycle',
          fd: 'Switch tab',
        };
      }
      case 'picker':
        return { lr: '◀ Cancel', ud: 'Choice', ok: 'Set', disp: 'Cancel' };
      case 'stack':
        return {
          lr: 'Move',
          ud: 'Move',
          ok: 'Open',
          disp: 'Close',
          rd: 'Library / open',
          rp: '100%',
          fd: 'Other group',
          q: 'Group Q',
          fn: 'Key frame',
          ael: 'Pick',
          afl: 'Compare',
          erase: 'Reject / hold',
        };
      case 'actions': {
        const a = this.st.act;
        const canFrame =
          this.OPT.qStack === 'drawer' &&
          Boolean(a.frame || (a.from === 'single' && this.st.inGroup));
        return {
          lr: 'Rating',
          ud: 'Action',
          ok: 'Run',
          disp: 'Close',
          fd: canFrame ? 'Frame / Group' : '',
          q: 'Close',
        };
      }
      case 'compare': {
        const c = this.st.cmp;
        const z1 = Boolean(c && c.z === 1);
        return {
          lr: z1 ? 'Swap frame' : 'Pan',
          ud: z1 ? '' : 'Pan',
          ok: 'Switch side',
          disp: 'Close',
          rd: 'Zoom',
          rp: c && c.z > 1 ? '1× fit' : '100%',
          fd: 'Swap frame',
          fn: c && c.g ? 'Key frame' : '',
          ael: 'Pick',
          afl: 'Link / unlink',
          erase: 'Reject / hold',
        };
      }
      case 'zoom':
        return {
          lr: 'Pan',
          ud: 'Pan',
          disp: 'Back',
          rd: 'Zoom',
          rp: 'Fit',
          fd: 'Next, same spot',
          fn: this.st.inGroup ? 'Key frame' : '',
          ael: 'Pick',
        };
      case 'qpage': {
        const grp = this.drawerGroup();
        if (this.st.qRate) return { lr: 'Stars', ud: 'Stars', ok: 'Done', disp: 'Done' };
        return {
          lr: 'Choose',
          ud: 'Close',
          ok: 'Do',
          fd: this.st.qFrom === 'single' ? 'Next' : '',
          fn: this.st.photo && this.hasVersionScope(this.st.photo) ? 'Version' : grp ? 'Group' : '',
        };
      }
      case 'slotpick':
        return { lr: '◀ Cancel', ud: 'Slot', ok: 'Save recipe', disp: 'Cancel' };
      case 'erase':
        return { ud: 'Choice', ok: 'Confirm', disp: 'Cancel', erase: 'Close' };
      case 'purge':
        return { ud: 'Choice', ok: 'Confirm', disp: 'Back' };
      case 'rejects':
        return {
          lr: 'Move',
          ud: 'Move',
          ok: 'Inspect',
          disp: 'Back',
          q: 'Erase all',
          ael: 'Pick',
          erase: 'Un-reject',
        };
    }
  }

  /* ---------- transitions & DOM rendering ---------- */

  isDrawer(v: ViewName): boolean {
    return (
      v === 'qpage' ||
      v === 'picker' ||
      v === 'slotpick' ||
      (v === 'actions' && this.OPT.qStack === 'drawer')
    );
  }

  isModal(v: ViewName): boolean {
    return v === 'erase' || v === 'purge';
  }

  private activeRowKey(): string {
    const v = this.st.view;
    const L = this.st.lib;
    if (v === 'lib') {
      if (L.rail) return '';
      if (L.tab === DAYS && this.OPT.daysView === 'sessions') return `lib:${DAYS}:${L.dcur}`;
      if (L.tab === TOOLS) return `lib:${TOOLS}:${L.scur}`;
      return '';
    }
    if (v === 'qpage') return `qpage:${this.st.q}`;
    if (v === 'actions') return `actions:${this.st.act.cur}`;
    if (v === 'picker' && this.st.pick) return `picker:${this.st.pick.cur}`;
    if (v === 'slotpick' && this.st.slot) return `slotpick:${this.st.slot.cur}`;
    if (v === 'erase') return `erase:${this.st.er.cur}`;
    if (v === 'purge') return `purge:${this.st.purge}`;
    return '';
  }

  private snap(): RenderSnapshot {
    return {
      cols: this.st.view === 'lib' ? this.st.lib.cols : null,
      view: this.st.view,
      photo: this.st.photo,
      inGroup: this.st.inGroup,
      tab: this.st.lib.tab,
      disp: this.st.disp,
      infoPage: this.st.infoPage,
      z: this.st.zoom ? this.st.zoom.z : null,
      movie: this.st.movie.playing,
      ca: this.st.cmp ? this.st.cmp.a : null,
      cb: this.st.cmp ? this.st.cmp.b : null,
      rowKey: this.activeRowKey(),
    };
  }

  private pickAnim(b: RenderSnapshot): string {
    const a = b.view;
    const n = this.st.view;
    if (a !== n) {
      if ((a === 'qpage' && n === 'actions') || (a === 'actions' && n === 'qpage')) return '';
      if (a === 'slotpick' && (n === 'qpage' || n === 'actions')) return 'o-sheet';
      if (this.isDrawer(n) || this.isModal(n)) return 'a-sheet';
      if (this.isDrawer(a)) return 'o-sheet';
      if (this.isModal(a)) return 'o-modal';
      if (a === 'zoom' && n === 'single') return 'a-zout-fit';
      if (n === 'lib' && a === 'single') return 'a-out';
      if (n === 'single' && (a === 'lib' || a === 'stack')) return 'a-in';
      if (n === 'stack' && a !== 'actions' && a !== 'compare') return 'a-in';
      if (n === 'actions') return 'a-in';
      if (n === 'zoom') return 'a-zoom';
      if (n === 'compare') return 'a-fade';
      return 'a-fade';
    }
    if (n === 'single') {
      if (b.photo !== this.st.photo) return '';
      if (b.inGroup !== this.st.inGroup) return this.st.inGroup ? 'a-strip' : 'o-strip';
      if (b.disp !== this.st.disp) return b.disp === 2 || this.st.disp === 2 ? 'a-fade' : '';
      if (this.st.disp === 2 && b.infoPage !== this.st.infoPage) return 'a-info';
      if (b.movie !== this.st.movie.playing) return 'a-pop';
    }
    if (n === 'lib' && b.tab !== this.st.lib.tab) return 'a-tabfade';
    if (n === 'zoom' && this.st.zoom && b.z !== null) {
      if (this.st.zoom.z > b.z) return 'a-zin';
      if (this.st.zoom.z < b.z) return 'a-zout';
      if (b.photo !== this.st.photo) return '';
    }
    if (n === 'compare' && this.st.cmp && (b.ca !== this.st.cmp.a || b.cb !== this.st.cmp.b)) {
      return '';
    }
    return '';
  }

  private dropOld(): void {
    this.oldTimers.forEach((t) => clearTimeout(t));
    this.oldTimers = [];
    this.olds.forEach((o) => o.remove());
    this.olds = [];
  }

  private render(anim = ''): void {
    const screen = this.screenEl;
    if (!screen || !this.viewEl || !this.toastEl) {
      this.emit();
      return;
    }
    /* The views and the toast live in the element the engine draws into. */
    const host = this.toastEl.parentElement;
    if (!host) return;
    let prevTab: { l: number; w: number } | null = null;
    if (
      this.st.view === 'lib' &&
      this.OPT.layout === 'tabs' &&
      this.st.lib.ptab !== this.st.lib.tab
    ) {
      const ot = this.viewEl.querySelector<HTMLElement>('.tbar .ttab.on');
      if (ot) prevTab = { l: ot.offsetLeft + 12, w: Math.max(1, ot.offsetWidth - 24) };
    }
    const isOut = Boolean(anim && anim.startsWith('o-'));
    const nv = document.createElement('div');
    nv.className = `view${anim && !isOut ? ` ${anim}` : ''}`;
    nv.innerHTML = this.renderViewHtml(this.st.view);
    this.dropOld();
    if (isOut) {
      const o = this.viewEl;
      o.classList.add('old', anim);
      this.olds.push(o);
      host.insertBefore(nv, o);
      this.oldTimers.push(
        setTimeout(() => {
          this.olds = this.olds.filter((x) => x !== o);
          o.remove();
        }, 190),
      );
    } else if (anim) {
      const o = this.viewEl;
      o.classList.add('old');
      this.olds.push(o);
      host.insertBefore(nv, this.toastEl);
      this.oldTimers.push(
        setTimeout(() => {
          this.olds = this.olds.filter((x) => x !== o);
          o.remove();
        }, 220),
      );
    } else {
      host.replaceChild(nv, this.viewEl);
    }
    this.viewEl = nv;

    const nt = nv.querySelector<HTMLElement>('.tbar .ttab.on');
    const tl = nv.querySelector<HTMLElement>('.tbar .tline');
    if (nt && tl) {
      const l = nt.offsetLeft + 12;
      const w = Math.max(1, nt.offsetWidth - 24);
      tl.style.left = `${l}px`;
      tl.style.width = `${w}px`;
      if (this.st.view === 'lib' && prevTab && (prevTab.l !== l || prevTab.w !== w)) {
        tl.style.setProperty('--td', `${prevTab.l - l}px`);
        tl.style.setProperty('--ts', String(prevTab.w / w));
        tl.classList.add('mv');
      }
    }

    this.st.lib.ptab = this.st.lib.tab;
    this.st.lib.prail = this.st.lib.rail;
    this.st.lib.pcols = this.st.view === 'lib' ? this.st.lib.cols : null;
    this.rollSkip = false;
    this.rowBarAnim = false;
    this.groupFlip = null;
    this.badgePopPhoto = null;
    this.scrollCarry = 0;
    this.emit();
  }

  private act(fn: () => void): void {
    const b = this.snap();
    const t0 = this.toastSeq;
    let anim = '';
    fn();
    anim = this.pickAnim(b);
    const r1 = this.activeRowKey();
    this.rowBarAnim = Boolean(r1 && r1 !== b.rowKey);
    if (this.toastSeq === t0 && (b.view !== this.st.view || b.tab !== this.st.lib.tab)) {
      this.clearToast();
    }
    this.render(anim);
  }

  /* ---------- touch & pointer gestures ---------- */

  private loc(e: PointerEvent): { x: number; y: number } {
    if (!this.screenEl) return { x: 0, y: 0 };
    const r = this.screenEl.getBoundingClientRect();
    const s = r.width / 720 || 1;
    return { x: (e.clientX - r.left) / s, y: (e.clientY - r.top) / s };
  }

  private two(): { d: number; m: { x: number; y: number } } {
    const [a, b] = [...this.ptrs.values()];
    return {
      d: Math.hypot(a.x - b.x, a.y - b.y) || 1,
      m: { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 },
    };
  }

  private neighbor(d: number): Photo | null {
    const p = this.st.photo;
    if (!p) return null;
    if (this.st.inGroup) {
      const fr = this.gFrames(this.st.inGroup);
      return fr[(fr.indexOf(p) + d + fr.length) % fr.length];
    }
    const list = this.navList();
    const i = this.itemIndexOf(p, list);
    return this.itemPhoto(list[(i + d + list.length) % list.length]);
  }

  private ghost(p: Photo, x: number): HTMLDivElement {
    const keep = this.st.photo;
    this.st.photo = p;
    const g = document.createElement('div');
    g.className = 'view ghost';
    this.rollFreeze = true;
    try {
      g.innerHTML = this.renderSingle();
    } finally {
      this.st.photo = keep;
      this.rollFreeze = false;
    }
    g.style.transform = `translateX(${x}px)`;
    this.toastEl?.parentElement?.insertBefore(g, this.toastEl);
    return g;
  }

  private scrollRef(): { pitch: number; get: () => number; set: (s: number) => void } | null {
    const v = this.st.view;
    const L = this.st.lib;
    if (
      v === 'lib' &&
      (L.tab !== DAYS || this.OPT.daysView === 'sessions') &&
      !this.filmOn(L.tab)
    ) {
      const tab = L.tab;
      return {
        pitch: this.gridTab(tab) ? this.gm(this.geo().w, L.cols).pitch : tab === DAYS ? 62 : 57,
        get: () => L.scroll[tab],
        set: (s) => {
          L.scroll[tab] = s;
        },
      };
    }
    if (v === 'stack') {
      return {
        pitch: 119,
        get: () => this.st.stack.scroll,
        set: (s) => {
          this.st.stack.scroll = s;
        },
      };
    }
    if (v === 'rejects') {
      return {
        pitch: 119,
        get: () => this.st.rej.scroll,
        set: (s) => {
          this.st.rej.scroll = s;
        },
      };
    }
    if (v === 'actions') {
      return {
        pitch: 57,
        get: () => this.st.act.scroll || 0,
        set: (s) => {
          this.st.act.scroll = s;
        },
      };
    }
    if (v === 'qpage') {
      return {
        pitch: 57,
        get: () => this.st.qScroll || 0,
        set: (s) => {
          this.st.qScroll = s;
        },
      };
    }
    return null;
  }

  private startDrag(): void {
    if (!this.G || !this.viewEl) return;
    const v = this.st.view;
    const horiz = Math.abs(this.G.dx) > Math.abs(this.G.dy);
    this.dropOld();
    this.viewEl.className = 'view';
    if (v === 'single' && horiz && this.st.photo) {
      this.stopMovie();
      const prev = this.neighbor(-1);
      const next = this.neighbor(1);
      if (prev && next) {
        this.G.kind = 'swipe';
        this.G.prev = this.ghost(prev, -720);
        this.G.next = this.ghost(next, 720);
      }
    } else if (v === 'zoom') {
      this.G.kind = 'pan';
      const zs = this.viewEl.querySelector<HTMLElement>('.zs');
      this.G.els = zs ? [zs] : [];
    } else if (v === 'compare' && this.st.cmp) {
      const c = this.st.cmp;
      const sideEl =
        this.G.target instanceof Element ? this.G.target.closest<HTMLElement>('[data-side]') : null;
      if (sideEl && !c.linked && Number(sideEl.dataset.side) !== c.active) {
        c.active = Number(sideEl.dataset.side) === 0 ? 0 : 1;
        this.render('');
      }
      this.G.kind = 'cpan';
      this.G.els = [...this.viewEl.querySelectorAll<HTMLElement>('.cpane')]
        .filter((_, i) => c.linked || i === c.active)
        .map((el) => el.querySelector<HTMLElement>('.zs'))
        .filter((el): el is HTMLElement => el !== null);
    } else if (!horiz && this.scrollRef() && this.viewEl.querySelector('.sc')) {
      this.G.kind = 'scroll';
      this.G.sc = this.viewEl.querySelector<HTMLElement>('.sc') ?? undefined;
      this.G.sc?.classList.remove('scrolly');
    } else {
      this.G.kind = 'flick';
    }
  }

  private moveDrag(): void {
    if (!this.G || !this.viewEl) return;
    const { dx, dy } = this.G;
    if (this.G.kind === 'swipe' && this.G.prev && this.G.next) {
      const pairs: readonly (readonly [HTMLElement, number])[] = [
        [this.viewEl, 0],
        [this.G.prev, -720],
        [this.G.next, 720],
      ];
      for (const [el, o] of pairs) el.style.transform = `translateX(${o + dx}px)`;
    } else if ((this.G.kind === 'pan' || this.G.kind === 'cpan') && this.G.els) {
      for (const el of this.G.els) el.style.transform = `translate(${dx}px,${dy}px)`;
    } else if (this.G.kind === 'scroll' && this.G.sc) {
      this.G.sc.style.transform = `translateY(${dy}px)`;
    }
  }

  private endDrag(): void {
    if (!this.G || !this.viewEl) return;
    const { dx, dy } = this.G;
    if (this.G.kind === 'swipe' && this.G.prev && this.G.next) {
      const fast = Math.abs(this.G.vx) > 0.45 && Math.abs(dx) > 30;
      const d = Math.abs(dx) > 110 || fast ? (dx < 0 ? 1 : -1) : 0;
      const end = d ? -d * 720 : 0;
      const prevEl = this.G.prev;
      const nextEl = this.G.next;
      const curEl = this.viewEl;
      this.busy = true;
      const pairs: readonly (readonly [HTMLElement, number])[] = [
        [curEl, 0],
        [prevEl, -720],
        [nextEl, 720],
      ];
      for (const [el, o] of pairs) {
        el.style.transition = EASE;
        el.style.transform = `translateX(${o + end}px)`;
      }
      setTimeout(() => {
        prevEl.remove();
        nextEl.remove();
        this.busy = false;
        if (d) {
          this.rollSkip = true;
          this.press(d > 0 ? 'right' : 'left');
        } else {
          curEl.style.transition = '';
          curEl.style.transform = '';
        }
      }, 210);
    } else if (this.G.kind === 'pan' && this.st.zoom) {
      const z = this.st.zoom;
      z.c = [
        clampC(clampC(z.c[0], z.z) - dx / (720 * z.z), z.z),
        clampC(clampC(z.c[1], z.z) - dy / (480 * z.z), z.z),
      ];
      this.render('');
    } else if (this.G.kind === 'cpan' && this.st.cmp) {
      const c = this.st.cmp;
      const t = c.linked || c.active === 0 ? c.c : c.c2;
      t[0] = clampC(clampC(t[0], c.z) - dx / (358 * c.z), c.z);
      t[1] = clampC(clampC(t[1], c.z) - dy / ((358 * c.z) / 1.5), c.z);
      this.render('');
    } else if (this.G.kind === 'scroll') {
      const r = this.scrollRef();
      if (!r) return;
      const n = Math.round(-dy / r.pitch);
      if (this.st.view === 'lib') this.st.lib.rail = false;
      if (n) r.set(Math.max(0, r.get() + n * r.pitch));
      this.scrollCarry = dy + n * r.pitch;
      this.act(() => {
        for (let i = 0; i < Math.abs(n); i++) this.handleKey(this.st.view, n > 0 ? 'down' : 'up');
      });
    } else if (this.G.kind === 'flick') {
      const v = this.st.view;
      const ax = Math.abs(dx);
      const ay = Math.abs(dy);
      if (v === 'single' && ay > 50 && ay > ax) this.press(dy < 0 ? 'up' : 'down');
      else if (
        v === 'lib' &&
        this.filmOn(this.st.lib.tab) &&
        !this.st.lib.rail &&
        ax > 40 &&
        ax > ay
      ) {
        this.act(() => {
          const n = Math.max(1, Math.round(ax / 90));
          for (let i = 0; i < n; i++) this.keyLib(dx < 0 ? 'right' : 'left');
        });
      } else if (v === 'lib' && ax > 60 && ax > ay && dx > 0 && !this.st.lib.rail) {
        this.act(() => {
          this.st.lib.rail = true;
        });
      } else if (v === 'lib' && ax > 60 && ax > ay && dx < 0 && this.st.lib.rail) {
        this.act(() => {
          this.st.lib.rail = false;
        });
      }
    }
  }

  private startPinch(): void {
    if (this.G?.kind === 'swipe') {
      this.G.prev?.remove();
      this.G.next?.remove();
      if (this.viewEl) this.viewEl.style.transform = '';
    }
    if (this.G && (this.G.kind === 'pan' || this.G.kind === 'cpan' || this.G.kind === 'scroll')) {
      this.render('');
    }
    if (this.tapTimer) clearTimeout(this.tapTimer);
    const t = this.two();
    this.G = {
      kind: 'pinch',
      x0: 0,
      y0: 0,
      dx: 0,
      dy: 0,
      vx: 0,
      px: 0,
      pt: 0,
      target: null,
      d0: t.d,
      m0: t.m,
      r: 1,
      m: t.m,
      fired: false,
    };
    if (this.viewEl) this.viewEl.className = 'view';
    if (this.st.view === 'zoom' && this.viewEl) {
      this.G.zs = this.viewEl.querySelector<HTMLElement>('.zs');
      if (this.G.zs) this.G.zs.style.transformOrigin = `${t.m.x}px ${t.m.y}px`;
    }
  }

  private movePinch(): void {
    if (!this.G || !this.G.d0 || !this.G.m0) return;
    const t = this.two();
    this.G.r = t.d / this.G.d0;
    this.G.m = t.m;
    const v = this.st.view;
    const out = this.G.r > 1.3;
    const inn = this.G.r < 0.77;
    if (v === 'zoom') {
      if (this.G.zs) {
        this.G.zs.style.transform = `translate(${t.m.x - this.G.m0.x}px,${t.m.y - this.G.m0.y}px) scale(${this.G.r})`;
      }
      return;
    }
    if (this.G.fired || !(out || inn)) return;
    this.G.fired = true;
    if (v === 'single') {
      const m0 = this.G.m0;
      if (out && this.st.photo && this.st.photo.type !== 'movie') {
        this.act(() => {
          this.openZoom(2);
          if (this.st.zoom) this.st.zoom.c = [m0.x / 720, m0.y / 480];
        });
      } else if (inn) this.press('rl');
    } else if (v === 'lib') {
      this.press(out ? 'rr' : 'rl');
      if (this.st.view === 'lib') {
        this.G.fired = false;
        this.G.d0 = t.d;
      }
    } else if (v === 'stack') {
      this.press(out ? 'ok' : 'back');
    } else if (v === 'compare') {
      this.press(out ? 'rr' : 'rl');
      this.G.fired = false;
      this.G.d0 = t.d;
    }
  }

  private endPinch(): void {
    if (this.st.view !== 'zoom' || !this.st.zoom || !this.G?.r || !this.G.m0 || !this.G.m) return;
    const z = this.st.zoom;
    const want = z.z * this.G.r;
    if (want < 1.5) {
      this.act(() => {
        this.st.view = 'single';
      });
      return;
    }
    const nz = [2, 4, 8].reduce((a, b) =>
      Math.abs(Math.log(b / want)) < Math.abs(Math.log(a / want)) ? b : a,
    );
    const ux = clampC(z.c[0], z.z) + (this.G.m0.x - 360) / (720 * z.z);
    const uy = clampC(z.c[1], z.z) + (this.G.m0.y - 240) / (480 * z.z);
    z.z = nz;
    z.c = [
      clampC(ux - (this.G.m.x - 360) / (720 * nz), nz),
      clampC(uy - (this.G.m.y - 240) / (480 * nz), nz),
    ];
    this.render('');
  }

  private longPress(target: EventTarget | null): void {
    const v = this.st.view;
    const el = target instanceof Element ? target.closest<HTMLElement>('[data-i]') : null;
    const i = el ? Number(el.dataset.i) : null;
    if (this.tapTimer) clearTimeout(this.tapTimer);
    this.lastTap = null;
    if (v === 'single' || v === 'zoom') {
      this.press('eraseLong');
      return;
    }
    if (v === 'lib' && this.gridTab(this.st.lib.tab) && i !== null) {
      const n = this.gridSections(this.st.lib.tab).flatMap((s) => s.items).length;
      if (i < n) {
        this.st.lib.rail = false;
        this.setGridCur(this.st.lib.tab, i);
        this.press('eraseLong');
      }
      return;
    }
    if (
      v === 'stack' &&
      this.st.stack.g &&
      i !== null &&
      i < this.gFrames(this.st.stack.g).length
    ) {
      this.st.stack.cur = i;
      this.press('eraseLong');
    }
  }

  private onTap(x: number, y: number, target: EventTarget | null): void {
    const now = performance.now();
    const v = this.st.view;
    const dbl = Boolean(
      this.lastTap &&
      now - this.lastTap.t < 300 &&
      Math.hypot(x - this.lastTap.x, y - this.lastTap.y) < 40,
    );
    this.lastTap = dbl ? null : { t: now, x, y };
    const hit = (sel: string): HTMLElement | null =>
      target instanceof Element ? target.closest<HTMLElement>(sel) : null;
    const num = (sel: string, attr: string): number | null => {
      const el = hit(sel);
      if (!el) return null;
      const raw = el.dataset[attr];
      return raw !== undefined ? Number(raw) : null;
    };

    if (v === 'zoom') {
      if (dbl) this.press('rp');
      return;
    }
    if (v === 'single') {
      if (dbl) {
        if (this.tapTimer) clearTimeout(this.tapTimer);
        const p = this.st.photo;
        if (p && p.type !== 'movie') {
          this.act(() => {
            this.openZoom(4);
            if (this.st.zoom) this.st.zoom.c = [x / 720, y / 480];
          });
        }
        return;
      }
      const j = num('[data-j]', 'j');
      if (j !== null && this.st.inGroup) {
        const fr = this.gFrames(this.st.inGroup);
        if (fr[j]) this.act(() => (this.st.photo = fr[j]));
        return;
      }
      const ip = num('[data-infopage]', 'infopage');
      if (ip !== null && this.st.disp === 2) {
        this.act(() => (this.st.infoPage = ip));
        return;
      }
      if (hit('[data-t="chip"], [data-part="belongs"]')) {
        const p = this.st.photo;
        const g = this.st.inGroup ?? (p?.group && this.gOn(p.group) ? p.group : null);
        if (g && p) {
          this.act(() => this.openStack(g, 'single', this.gFrames(g).indexOf(p)));
          return;
        }
      }
      if (hit('.mbtn')) {
        this.press('ok');
        return;
      }
      this.tapTimer = setTimeout(() => {
        this.act(() => {
          this.st.disp = this.st.disp ? 0 : 1;
        });
      }, 300);
      return;
    }
    if (hit('[data-t="out"]')) {
      this.press('back');
      return;
    }
    const qs = hit('[data-qscope]');
    if (qs && (v === 'qpage' || v === 'actions')) {
      const want = qs.dataset.qscope;
      if ((v === 'qpage' && want === 'group') || (v === 'actions' && want === 'frame')) {
        this.press('fr');
      }
      return;
    }
    const i = num('[data-i]', 'i');
    if (v === 'lib') {
      const L = this.st.lib;
      const tab = num('[data-tab]', 'tab') ?? num('[data-place]', 'place');
      if (hit('[data-t="grp"], [data-part="grouped"]')) {
        const flat = this.libFlat();
        const it = flat[L.cur];
        this.act(() => this.toggleGrouped(it ? this.itemPhoto(it) : null));
        return;
      }
      if (tab !== null) {
        this.act(() => {
          if (L.tab !== tab && L.tab === 1) L.pickHeld = null;
          L.tab = tab;
          L.rail = false;
        });
        return;
      }
      const d = num('[data-day]', 'day');
      if (d !== null && d < this.daysWithPhotos().length) {
        L.rail = false;
        L.dcur = d;
        this.press('ok');
        return;
      }
      const counts = [
        () => this.libFlat().length,
        () => this.picksSections()[0].items.length,
        () => this.editsSections()[0].items.length,
        () => (this.OPT.daysView === 'sessions' ? this.sessionRows().length : 0),
        () => this.menuItems().filter((x) => !x.sec).length,
      ];
      const n = counts[L.tab]();
      if (i === null || i >= n) return;
      L.rail = false;
      if (this.gridTab(L.tab)) this.setGridCur(L.tab, i);
      else if (L.tab === DAYS) L.dcur = i;
      else L.scur = i;
      this.press('ok');
      return;
    }
    if (v === 'compare' && this.st.cmp) {
      const s = num('[data-side]', 'side');
      if (s !== null && s !== this.st.cmp.active) this.press('ok');
      return;
    }
    if (i !== null) this.chooseRow(i);
  }

  /** Moves the open list's cursor to row `i`; false when the open view has
   * no such row. */
  focusRow(i: number): boolean {
    const v = this.st.view;
    if (v === 'stack' && this.st.stack.g && i < this.gFrames(this.st.stack.g).length) {
      this.st.stack.cur = i;
    } else if (v === 'rejects' && i < this.rejects().length) {
      this.st.rej.cur = i;
    } else if (v === 'actions' && this.st.act.g && i < this.actionRows(this.st.act.g).length) {
      this.st.act.cur = i;
    } else if (v === 'qpage' && this.st.photo && i < this.qRows(this.st.photo).length) {
      this.st.q = i;
    } else if (v === 'erase' && i < this.eraseRows(this.st.er).length) {
      this.st.er.cur = i;
    } else if (v === 'purge' && i < this.purgeRows(this.rejects()).length) {
      this.st.purge = i;
    } else if (v === 'picker' && this.st.pick) {
      const sp = this.settingSpec(this.st.pick.k);
      if (!sp || i >= sp.opts.length) return false;
      this.st.pick.cur = i;
    } else if (v === 'slotpick' && this.st.slot && i < CUSTOM_SLOTS.length) {
      this.st.slot.cur = i;
    } else {
      return false;
    }
    this.render('');
    return true;
  }

  /** A tap on row `i` of the open list: the cursor moves there and OK acts. */
  chooseRow(i: number): void {
    if (this.focusRow(i)) this.press('ok');
  }
}
