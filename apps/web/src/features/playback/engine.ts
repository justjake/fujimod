import { histChannelsSvg, histSvg, ICONS, LIBRARY_TABS, sceneHtml } from './icons';
import type { EraseModel } from './views/erase';
import { isComponentView, mountView, type ComponentView, type ViewModel } from './views/views';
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
  type FilmSim,
  type GridItem,
  type HintMap,
  type KeyCode,
  type OpenEditorRequest,
  type Photo,
  type PhotoEditVersion,
  type PhotoGroup,
  type PlaybackState,
  type Session,
  type UiSnapshot,
  type ViewName,
} from './types';

interface ListRow {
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

interface SettingOption<T extends string | number = string | number> {
  v: T;
  label: string;
}

interface SettingSpec {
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
  histOverlay: boolean;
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
  /** Each mounted screen component's unmount, by its view. */
  private mounted = new Map<HTMLElement, () => void>();
  private toastEl: HTMLDivElement | null = null;
  private onChange: ((snap: UiSnapshot) => void) | null = null;
  private onOpenEditor: ((req: OpenEditorRequest) => void) | null = null;
  private onKeyIntercept: ((k: KeyCode) => boolean) | null = null;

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
  private eraseHeld = false;
  private cleanups: (() => void)[] = [];

  constructor(
    initialPpi = 96,
    onChange?: (snap: UiSnapshot) => void,
    hooks?: {
      onOpenEditor?: (req: OpenEditorRequest) => void;
      onKeyIntercept?: (k: KeyCode) => boolean;
    },
  ) {
    this.OPT = defaultOptions(initialPpi);
    this.onChange = onChange ?? null;
    this.onOpenEditor = hooks?.onOpenEditor ?? null;
    this.onKeyIntercept = hooks?.onKeyIntercept ?? null;
    this.build();
  }

  build(): void {
    this.stopMovie();
    const data = buildSampleCard();
    this.photos = data.photos;
    this.groups = data.groups;
    this.liveSlots = data.liveSlots;
    this.S = defaultSettings();
    this.st = {
      view: 'single',
      disp: 0,
      histOverlay: false,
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
        scroll: [0, 0, 0, 0],
        pcur: 0,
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
      pick: null,
      slot: null,
      menu: 0,
      er: { cur: 0, from: 'single', p: null, g: null },
      purge: 0,
      purgeFrom: null,
      movie: { playing: false, t: 0, vol: 6 },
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
    const view = this.st.view;
    return isComponentView(view) ? '' : this.renderViewHtml(view);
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

  mount(screenEl: HTMLDivElement): void {
    this.unmount();
    this.screenEl = screenEl;
    screenEl.innerHTML = '<div class="view"></div><div class="toast" role="status"></div>';
    this.viewEl = screenEl.firstElementChild as HTMLDivElement;
    this.toastEl = screenEl.lastElementChild as HTMLDivElement;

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

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      const t = e.target;
      if (t instanceof HTMLElement && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA')) return;
      const k = KEYMAP[e.key];
      if (!k) return;
      if (k === 'ok' && t instanceof HTMLElement && t.tagName === 'BUTTON') return;
      e.preventDefault();
      if (k === 'q' && e.shiftKey) {
        if (this.onKeyIntercept?.('qLong')) return;
        return;
      }
      if (k === 'erase' && (e.shiftKey || e.repeat)) {
        if (this.eraseHeld) return;
        this.eraseHeld = true;
        if (e.repeat) this.undoLastReject();
        if (this.onKeyIntercept?.('eraseLong')) return;
        this.press('eraseLong');
        return;
      }
      if (!e.repeat) this.eraseHeld = false;
      if (this.onKeyIntercept?.(k)) return;
      this.press(k);
    };
    document.addEventListener('keydown', onKeyDown);

    this.cleanups = [
      () => screenEl.removeEventListener('pointerdown', onDown),
      () => screenEl.removeEventListener('pointermove', onMove),
      () => screenEl.removeEventListener('pointerup', onEnd),
      () => screenEl.removeEventListener('pointercancel', onEnd),
      () => screenEl.removeEventListener('dragstart', prevent),
      () => screenEl.removeEventListener('contextmenu', prevent),
      () => document.removeEventListener('keydown', onKeyDown),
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
    this.mounted.forEach((unmount) => unmount());
    this.mounted.clear();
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
    this.OPT.theme = 'fuji';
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
          `<div data-j="${j}" class="rth${j === i ? ' cur' : ''}" style="left:${xs[j]}px;width:${W}px;height:${H}px">${sceneHtml(f, 'inset:0')}${f.picked ? '<div style="position:absolute;right:2px;top:2px;width:7px;height:7px;border-radius:50%;background:#26ba7b;box-shadow:0 0 0 1px rgba(0,0,0,.65)"></div>' : ''}${f.rejected ? '<div style="position:absolute;right:2px;top:2px;width:7px;height:7px;border-radius:50%;background:#e0444e;box-shadow:0 0 0 1px rgba(0,0,0,.65)"></div>' : ''}${f === key ? `<div style="position:absolute;left:2px;top:1px;filter:drop-shadow(0 1px 2px rgba(0,0,0,.85))">${ICONS.key(11)}</div>` : ''}</div>`,
      )
      .join('');
    return `<div class="abs strip rollbox" style="left:0;top:${top}px;width:720px;height:${H + 16}px">${this.rollStrip('group', this.st.inGroup, xs, i, 360 - W / 2, inner)}</div>`;
  }

  private canvasBg(): string {
    return '<div class="abs bgcanvas" style="inset:0;background:#1b1b1b"></div>';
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
    return this.OPT.railHide && this.st.lib.tab !== 3;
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

  private settingSpec(k: CardSettingKey): SettingSpec | null {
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

  /** Sync a C1-C7 custom slot label from the Custom Settings Editor. */
  syncSlot(slot: CustomSlot, recipeName: string): void {
    this.liveSlots[slot] = recipeName;
    if (this.st.view === 'single' && this.st.disp === 2) this.render('');
    else this.emit();
  }

  /** Add a developed JPEG from the Custom Settings Editor back into the card (and group). */
  addDevelopedPhoto(
    sourcePhoto: Photo | null,
    opts: {
      dataUrl: string;
      recipeName: string;
      film: FilmSim;
      slot: string;
      summary: Record<string, string>;
      select?: boolean;
    },
  ): Photo {
    const base = sourcePhoto ?? this.st.photo ?? this.live().at(-1);
    const maxNo = this.photos.reduce((m, x) => Math.max(m, x.no), 360);
    const created: Photo = {
      no: maxNo + 1,
      abs: base ? base.abs + 1 : 28 * 86400 + 19 * 3600,
      scene: base?.scene ?? 'sunset',
      img: base?.img,
      developedUrl: opts.dataUrl,
      developedSummary: opts.summary,
      x: base?.x ?? 50,
      exp: 1,
      person: base?.person ?? false,
      fp: base?.fp,
      film: opts.film,
      recipe: opts.recipeName,
      c: opts.slot,
      ss: base?.ss ?? '1/250',
      f: base?.f ?? 'F5.6',
      iso: base?.iso ?? 'ISO 200',
      ev: base?.ev ?? '±0',
      mode: base?.mode ?? 'A · MULTI',
      lens: base?.lens ?? 'XF35mmF1.4 R',
      fl: base?.fl ?? '35mm',
      drive: 'RAW DEV',
      type: 'still',
      group: base?.group ?? null,
      picked: true,
      rejected: false,
      rating: 0,
      protect: false,
      jpeg: true,
      raw: false,
      erased: false,
      dur: 0,
    };
    const srcIdx = base ? this.photos.indexOf(base) : -1;
    if (srcIdx >= 0) this.photos.splice(srcIdx + 1, 0, created);
    else this.photos.push(created);
    if (base?.group) {
      const gi = base.group.frames.indexOf(base);
      if (gi >= 0) base.group.frames.splice(gi + 1, 0, created);
      else base.group.frames.push(created);
    }
    this.refresh();
    if (opts.select !== false) {
      this.st.photo = created;
      if (created.group && this.gOn(created.group)) {
        this.st.inGroup = created.group;
      }
      this.st.view = 'single';
      this.st.disp = 0;
    }
    this.render('');
    return created;
  }

  /** Apply a non-destructive edit version (from the Lightroom-style editor) to a photo.
   *  Supports both 'inplace' (updates photo in-place, version history inside editor) and
   *  'promote' (promotes edited burst keepers to top-level / stacks multi-version singles). */
  applyPhotoVersion(
    sourcePhoto: Photo | null,
    opts: {
      versions: PhotoEditVersion[];
      activeVersion: number;
      dataUrl?: string;
      recipeName: string;
      film: FilmSim;
      slot: string;
      summary: Record<string, string>;
      silent?: boolean;
    },
  ): Photo | null {
    const base = sourcePhoto ?? this.st.photo;
    if (!base) return null;
    const versions = opts.versions.map((v, idx) =>
      idx === opts.activeVersion && idx > 0
        ? { ...v, developedUrl: opts.dataUrl ?? v.developedUrl, summary: opts.summary }
        : { ...v },
    );
    const active = versions[opts.activeVersion] ?? versions[0];

    const promoteMode = this.OPT.groupEditMode === 'promote';
    const inGroupMode = this.OPT.groupEditMode === 'ingroup';
    const srcNo = base.sourcePhotoNo ?? base.no;
    const sourceOrigin = this.photos.find((x) => !x.erased && x.no === srcNo);
    const isBurstFrame = Boolean(base.group && base.group.kind !== 'edit');
    const originInBurst = Boolean(sourceOrigin?.group && sourceOrigin.group.kind !== 'edit');

    // Reverted to ORIG (version 0)
    if (opts.activeVersion <= 0) {
      if ((promoteMode || inGroupMode) && originInBurst && sourceOrigin) {
        sourceOrigin.versions = versions;
        sourceOrigin.activeVersion = 0;
        if (!opts.silent) {
          if (inGroupMode && sourceOrigin.group) sourceOrigin.group.key = sourceOrigin;
          this.st.inGroup = sourceOrigin.group ?? null;
          this.st.photo = sourceOrigin;
          this.toast('SHOWING ORIGINAL');
        }
        this.render('');
        return sourceOrigin;
      }
      if ((promoteMode || inGroupMode) && base.group?.kind === 'edit') {
        const origin =
          base.group.frames.find((x) => !x.erased && x.no === srcNo) ??
          base.group.frames.find((x) => !x.erased && !x.versionLabel) ??
          base;
        for (const f of base.group.frames) f.versions = versions;
        origin.activeVersion = 0;
        base.group.key = origin;
        if (!opts.silent) {
          this.st.photo = origin;
          this.toast('SHOWING ORIGINAL');
        }
        this.render('');
        return origin;
      }
      base.versions = versions;
      base.activeVersion = 0;
      base.developedUrl = undefined;
      base.developedSummary = undefined;
      base.versionId = undefined;
      base.versionLabel = undefined;
      base.recipe = opts.recipeName;
      base.film = opts.film;
      base.c = opts.slot;
      this.render('');
      if (!opts.silent) this.toast('REVERTED TO ORIGINAL');
      return base;
    }

    // Option A — Promote edited burst frame to top-level right beside the burst (1-level deep).
    // Handles BOTH launching Q from the burst frame AND re-editing/forking its promoted copy!
    if (promoteMode && (isBurstFrame || originInBurst)) {
      const burstOrigin = sourceOrigin ?? base;
      const burstGroup = burstOrigin.group;
      burstOrigin.versions = versions;
      burstOrigin.activeVersion = opts.activeVersion;
      const siblings = this.photos.filter((x) => !x.erased && x.sourcePhotoNo === srcNo);
      const existingPromoted = siblings.find(
        (x) => x.versionId === active.id || x.versionLabel === active.label,
      );
      if (existingPromoted) {
        existingPromoted.versions = versions;
        existingPromoted.activeVersion = opts.activeVersion;
        existingPromoted.versionId = active.id;
        existingPromoted.versionLabel = active.label;
        existingPromoted.developedUrl = opts.dataUrl ?? existingPromoted.developedUrl;
        existingPromoted.developedSummary = opts.summary;
        existingPromoted.recipe = opts.recipeName;
        existingPromoted.film = opts.film;
        existingPromoted.c = opts.slot;
        for (const sib of siblings) sib.versions = versions;
        if (existingPromoted.group?.kind === 'edit') existingPromoted.group.key = existingPromoted;
        this.refresh();
        if (!opts.silent) {
          this.st.inGroup = null;
          this.st.photo = existingPromoted;
          this.toast(`UPDATED ${active.label} · ${opts.recipeName.toUpperCase()}`);
        }
        this.render('');
        return existingPromoted;
      }

      const maxNo = this.photos.reduce((m, x) => Math.max(m, x.no), 360);
      let editGroup: PhotoGroup | null =
        siblings[0]?.group?.kind === 'edit' ? siblings[0].group : null;
      if (!editGroup && siblings.length >= 1) {
        editGroup = {
          kind: 'edit',
          short: 'EDIT',
          label: `EDITS · DSCF${String(srcNo).padStart(4, '0')}`,
          setting: 'bursts',
          frames: [...siblings],
          key: null,
          ungrouped: false,
        };
        for (const sib of siblings) sib.group = editGroup;
        this.groups.push(editGroup);
      }

      const lastBurstFrame = burstGroup?.frames.at(-1) ?? burstOrigin;
      const promoted: Photo = {
        ...burstOrigin,
        no: maxNo + 1,
        abs: lastBurstFrame.abs + 1 + siblings.length,
        developedUrl: opts.dataUrl,
        developedSummary: opts.summary,
        versions,
        activeVersion: opts.activeVersion,
        versionId: active.id,
        versionLabel: active.label,
        sourcePhotoNo: srcNo,
        film: opts.film,
        recipe: opts.recipeName,
        c: opts.slot,
        drive: 'EDIT',
        group: editGroup,
        picked: true,
        rejected: false,
        jpeg: true,
        raw: false,
      };
      const insertAfter = siblings.at(-1) ?? lastBurstFrame;
      const idx = this.photos.indexOf(insertAfter);
      if (idx >= 0) this.photos.splice(idx + 1, 0, promoted);
      else this.photos.push(promoted);
      if (editGroup) {
        editGroup.frames.push(promoted);
        editGroup.key = promoted;
        for (const f of editGroup.frames) f.versions = versions;
      }
      this.refresh();
      if (!opts.silent) {
        this.st.inGroup = null;
        this.st.photo = promoted;
        this.st.view = 'single';
        this.st.disp = 0;
        this.toast(
          editGroup
            ? `SAVED ${active.label} · EDIT STACK (${editGroup.frames.length})`
            : `SAVED ${active.label} · PROMOTED TO GALLERY`,
        );
      }
      this.render('');
      return promoted;
    }

    // Option A on a standalone single still (or its EDIT stack): keep ORIG as frame 1 and stack looks
    if (promoteMode && !isBurstFrame && !originInBurst) {
      const origin = sourceOrigin ?? base;
      let editGroup: PhotoGroup | null =
        origin.group?.kind === 'edit'
          ? origin.group
          : base.group?.kind === 'edit'
            ? base.group
            : null;
      if (!editGroup) {
        editGroup = {
          kind: 'edit',
          short: 'EDIT',
          label: `EDITS · DSCF${String(srcNo).padStart(4, '0')}`,
          setting: 'bursts',
          frames: [origin],
          key: null,
          ungrouped: false,
        };
        origin.group = editGroup;
        origin.activeVersion = 0;
        origin.versionId = undefined;
        origin.versionLabel = undefined;
        origin.developedUrl = undefined;
        this.groups.push(editGroup);
      }

      const existingVer = editGroup.frames.find(
        (x) =>
          !x.erased &&
          x.sourcePhotoNo === srcNo &&
          (x.versionId === active.id || x.versionLabel === active.label),
      );
      if (existingVer) {
        existingVer.versions = versions;
        existingVer.activeVersion = opts.activeVersion;
        existingVer.versionId = active.id;
        existingVer.versionLabel = active.label;
        existingVer.developedUrl = opts.dataUrl ?? existingVer.developedUrl;
        existingVer.developedSummary = opts.summary;
        existingVer.recipe = opts.recipeName;
        existingVer.film = opts.film;
        existingVer.c = opts.slot;
        for (const f of editGroup.frames) f.versions = versions;
        editGroup.key = existingVer;
        this.refresh();
        if (!opts.silent) {
          this.st.photo = existingVer;
          this.st.inGroup = null;
          this.toast(`UPDATED ${active.label} · EDIT STACK (${editGroup.frames.length})`);
        }
        this.render('');
        return existingVer;
      }

      const maxNo = this.photos.reduce((m, x) => Math.max(m, x.no), 360);
      const verPhoto: Photo = {
        ...origin,
        no: maxNo + 1,
        abs: origin.abs + editGroup.frames.length,
        developedUrl: opts.dataUrl,
        developedSummary: opts.summary,
        versions,
        activeVersion: opts.activeVersion,
        versionId: active.id,
        versionLabel: active.label,
        sourcePhotoNo: srcNo,
        film: opts.film,
        recipe: opts.recipeName,
        c: opts.slot,
        drive: 'EDIT',
        group: editGroup,
        picked: true,
        rejected: false,
        jpeg: true,
        raw: false,
      };
      const idx = this.photos.indexOf(editGroup.frames.at(-1) ?? origin);
      if (idx >= 0) this.photos.splice(idx + 1, 0, verPhoto);
      else this.photos.push(verPhoto);
      editGroup.frames.push(verPhoto);
      editGroup.key = verPhoto;
      for (const f of editGroup.frames) f.versions = versions;
      this.refresh();
      if (!opts.silent) {
        this.st.photo = verPhoto;
        this.st.inGroup = null;
        this.st.view = 'single';
        this.st.disp = 0;
        this.toast(`SAVED ${active.label} · EDIT STACK (${editGroup.frames.length})`);
      }
      this.render('');
      return verPhoto;
    }

    // Option C — Add to group: standalone photo creates an EDIT group (latest look picked & key);
    // already-grouped photo adds the new version directly into that same group (5 -> 6 frames).
    if (inGroupMode) {
      const origin = sourceOrigin ?? base;
      let targetGroup: PhotoGroup | null = origin.group ?? base.group ?? null;
      let createdNewGroup = false;
      if (!targetGroup) {
        targetGroup = {
          kind: 'edit',
          short: 'EDIT',
          label: `EDITS · DSCF${String(srcNo).padStart(4, '0')}`,
          setting: 'bursts',
          frames: [origin],
          key: null,
          ungrouped: false,
        };
        origin.group = targetGroup;
        origin.activeVersion = 0;
        origin.versionId = undefined;
        origin.versionLabel = undefined;
        origin.developedUrl = undefined;
        this.groups.push(targetGroup);
        createdNewGroup = true;
      }

      origin.versions = versions;
      origin.activeVersion = 0;

      const syncSiblings = () => {
        for (const f of targetGroup!.frames) {
          if (f === origin || f.sourcePhotoNo === srcNo) f.versions = versions;
        }
      };

      const existingVer = targetGroup.frames.find(
        (x) =>
          !x.erased &&
          x.sourcePhotoNo === srcNo &&
          (x.versionId === active.id || x.versionLabel === active.label),
      );
      if (existingVer) {
        existingVer.versions = versions;
        existingVer.activeVersion = opts.activeVersion;
        existingVer.versionId = active.id;
        existingVer.versionLabel = active.label;
        existingVer.developedUrl = opts.dataUrl ?? existingVer.developedUrl;
        existingVer.developedSummary = opts.summary;
        existingVer.recipe = opts.recipeName;
        existingVer.film = opts.film;
        existingVer.c = opts.slot;
        existingVer.picked = true;
        existingVer.rejected = false;
        syncSiblings();
        targetGroup.key = existingVer;
        this.refresh();
        if (!opts.silent) {
          this.st.photo = existingVer;
          this.toast(
            `UPDATED ${active.label} · ${targetGroup.short} (${targetGroup.frames.length})`,
          );
        }
        this.render('');
        return existingVer;
      }

      const maxNo = this.photos.reduce((m, x) => Math.max(m, x.no), 360);
      const siblingsInGroup = targetGroup.frames.filter(
        (x) => !x.erased && x.sourcePhotoNo === srcNo,
      );
      const insertAfter = siblingsInGroup.at(-1) ?? origin;
      const verPhoto: Photo = {
        ...origin,
        no: maxNo + 1,
        abs: insertAfter.abs,
        developedUrl: opts.dataUrl,
        developedSummary: opts.summary,
        versions,
        activeVersion: opts.activeVersion,
        versionId: active.id,
        versionLabel: active.label,
        sourcePhotoNo: srcNo,
        film: opts.film,
        recipe: opts.recipeName,
        c: opts.slot,
        drive: targetGroup.kind === 'edit' ? 'EDIT' : origin.drive,
        group: targetGroup,
        picked: true,
        rejected: false,
        jpeg: true,
        raw: false,
      };
      const pIdx = this.photos.indexOf(insertAfter);
      if (pIdx >= 0) this.photos.splice(pIdx + 1, 0, verPhoto);
      else this.photos.push(verPhoto);
      const gIdx = targetGroup.frames.indexOf(insertAfter);
      if (gIdx >= 0) targetGroup.frames.splice(gIdx + 1, 0, verPhoto);
      else targetGroup.frames.push(verPhoto);
      targetGroup.key = verPhoto;
      syncSiblings();
      this.refresh();
      if (!opts.silent) {
        this.st.photo = verPhoto;
        this.st.view = 'single';
        this.st.disp = 0;
        this.toast(
          createdNewGroup
            ? `SAVED ${active.label} · NEW EDIT GROUP (${targetGroup.frames.length})`
            : `SAVED ${active.label} · ADDED TO ${targetGroup.short} (${targetGroup.frames.length})`,
        );
      }
      this.render('');
      return verPhoto;
    }

    base.versions = versions;
    base.activeVersion = opts.activeVersion;
    base.versionId = active.id;
    base.developedUrl = opts.dataUrl ?? base.developedUrl;
    base.developedSummary = opts.summary;
    base.versionLabel = active.label;
    base.recipe = opts.recipeName;
    base.film = opts.film;
    base.c = opts.slot;
    this.render('');
    if (!opts.silent) {
      this.toast(`SAVED ${active.label} · ${opts.recipeName.toUpperCase()}`);
    }
    return base;
  }

  /** Open the Custom Settings / RAW Editor for a photo or group. */
  private triggerEditor(p: Photo | null, g: PhotoGroup | null): void {
    if (!p && !g) return;
    if (p && p.type === 'movie') {
      this.toast('RAW development is for still photos');
      return;
    }
    const isEditable = (f: Photo) =>
      f.raw || Boolean(f.versions?.length || f.sourcePhotoNo !== undefined);
    // An 'edit' version stack edits the selected photo's own version history directly
    const groupForEditor = g && g.kind === 'edit' ? null : g;
    let candidates: Photo[];
    if (groupForEditor) {
      const groupAll = this.gFrames(groupForEditor);
      const baseRaws = groupAll.filter((f) => f.raw && f.sourcePhotoNo === undefined);
      if (baseRaws.length > 0) {
        candidates = [...baseRaws];
        if (p && p.sourcePhotoNo !== undefined) {
          const origIdx = candidates.findIndex((f) => f.no === p.sourcePhotoNo);
          if (origIdx >= 0) candidates[origIdx] = p;
          else if (isEditable(p)) candidates.push(p);
        }
      } else {
        candidates = groupAll.filter(isEditable);
      }
    } else {
      candidates = p && isEditable(p) ? [p] : [];
    }
    if (!candidates.length) {
      this.toast(g ? 'No RAW files in this group' : 'This frame has no RAW file');
      return;
    }
    const target =
      p && candidates.includes(p) ? p : groupForEditor ? this.keyOf(groupForEditor) : candidates[0];
    const activeIndex = Math.max(0, candidates.indexOf(target));
    if (this.onOpenEditor) {
      this.stopMovie();
      this.onOpenEditor({ photos: candidates, activeIndex, group: groupForEditor });
    } else {
      this.toast(
        groupForEditor
          ? `Opens Custom Settings Editor with ${candidates.length} RAWs (${target.recipe})`
          : `Opens Custom Settings Editor with ${target.recipe}`,
      );
    }
  }

  /** Resolve the source original photo for an edited version copy, if it exists. */
  private originOf(p: Photo | null): Photo | null {
    if (!p || p.sourcePhotoNo === undefined || p.sourcePhotoNo === p.no) return null;
    return this.photos.find((x) => !x.erased && x.no === p.sourcePhotoNo) ?? null;
  }

  /** Jump directly to the original frame for an edited version copy. */
  private jumpToOriginal(p: Photo | null): boolean {
    const orig = this.originOf(p);
    if (!orig) return false;
    this.st.view = 'single';
    this.st.photo = orig;
    this.st.inGroup = orig.group && this.gOn(orig.group) ? orig.group : null;
    this.st.zoom = null;
    this.st.disp = 0;
    this.toast(`ORIGINAL · ${fno(orig)}`);
    return true;
  }

  /** Build an OpenEditorRequest for the currently selected photo/group (used by external UI triggers). */
  openEditorForCurrent(): boolean {
    const p = this.st.photo;
    if (!p || p.type === 'movie') return false;
    const g = this.st.inGroup ?? (p.group && this.gOn(p.group) ? p.group : null);
    this.triggerEditor(p, g);
    return true;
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

  private undoLastReject(): void {
    if (this.lastRej) {
      this.lastRej.p.rejected = this.lastRej.rejected;
      this.lastRej.p.picked = this.lastRej.picked;
      this.lastRej = null;
    }
  }

  /** Clean up version links after one or more photos are marked erased.
   *  - Erasing an edited copy prunes its look from the source photo & surviving siblings (never touches the RAW).
   *  - Erasing an original photo detaches surviving edited copies into standalone rendered JPEGs (no RAW link).
   *  Returns the count of surviving edited copies detached into plain JPEGs. */
  private cleanupAfterErase(erased: readonly Photo[]): number {
    let detachedToJpeg = 0;
    for (const p of erased) {
      // 1) Original erased -> surviving edited copies remain as plain rendered JPEGs
      const derived = this.photos.filter(
        (x) => !x.erased && x.sourcePhotoNo === p.no && x.no !== p.no,
      );
      for (const d of derived) {
        d.sourcePhotoNo = undefined;
        d.versions = undefined;
        d.activeVersion = undefined;
        d.raw = false;
        d.jpeg = true;
        detachedToJpeg++;
      }

      // 2) Edited copy erased -> prune its look from the original and surviving siblings
      if (p.sourcePhotoNo !== undefined && p.sourcePhotoNo !== p.no && p.versionId) {
        const srcNo = p.sourcePhotoNo;
        const removedId = p.versionId;
        const related = this.photos.filter(
          (x) => !x.erased && (x.no === srcNo || x.sourcePhotoNo === srcNo),
        );
        for (const r of related) {
          if (!r.versions?.length) continue;
          const nextVers = r.versions.filter((v, idx) => idx === 0 || v.id !== removedId);
          r.versions = nextVers;
          if (r.versionId) {
            const foundIdx = nextVers.findIndex((v) => v.id === r.versionId);
            r.activeVersion = foundIdx >= 0 ? foundIdx : 0;
          } else {
            r.activeVersion = Math.min(r.activeVersion ?? 0, nextVers.length - 1);
          }
        }
      }
    }
    return detachedToJpeg;
  }

  private removePhoto(p: Photo): number {
    const wasGroup = this.st.inGroup;
    const list = wasGroup ? this.gFrames(wasGroup) : this.chrono().map((it) => this.itemPhoto(it));
    const i = list.indexOf(p);
    p.erased = true;
    const detached = this.cleanupAfterErase([p]);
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
    return detached;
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

  private startMovie(): void {
    const m = this.st.movie;
    const p = this.st.photo;
    if (!p || p.type !== 'movie') return;
    if (m.playing) return;
    m.playing = true;
    if (this.movieTimer) clearInterval(this.movieTimer);
    if (m.t >= p.dur) m.t = 0;
    this.movieTimer = setInterval(() => {
      if (!this.st.photo || this.st.photo.type !== 'movie') {
        this.stopMovie();
        return;
      }
      m.t += 0.2;
      if (m.t >= this.st.photo.dur) {
        m.t = this.st.photo.dur;
        this.stopMovie();
      }
      if (this.st.view === 'single') this.render('');
    }, 200);
  }

  private toggleMovie(): void {
    const m = this.st.movie;
    const p = this.st.photo;
    if (!p || p.type !== 'movie') return;
    if (m.playing) this.stopMovie();
    else this.startMovie();
  }

  private stopMovie(resetTime = false): void {
    if (this.st) {
      this.st.movie.playing = false;
      if (resetTime) this.st.movie.t = 0;
    }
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

  private menuItems(): ListRow[] {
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

  private actionItems(g: PhotoGroup): ListRow[] {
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
    const hasRaw = fr.some((f) => f.raw);
    const gRow: ListRow = {
      label: 'GROUPED VIEW',
      value: this.S.grouped ? 'ON' : 'OFF',
      a: 'grouped',
      noChev: nc,
    };
    const keySlot = this.liveSlotOf(key.recipe);
    const activeFrame = this.st.inGroup ? this.st.photo : key;
    const origForActive = this.originOf(activeFrame);
    const gotoOrigRows: ListRow[] = origForActive
      ? [{ label: 'GO TO ORIGINAL', value: fno(origForActive), a: 'gotoOrig' }]
      : [];
    if (this.OPT.qStack === 'drawer') {
      return [
        ...(this.OPT.groupToggle === 'qtop' ? [gRow] : []),
        { label: 'RATING', value: rateVal, cls: rates.length > 1 ? 'muted' : '', a: 'rate' },
        { label: 'PROTECT', value: prot ? 'ON' : 'OFF', a: 'protect', noChev: nc },
        {
          label: 'RAW CONVERSION',
          value: hasRaw ? key.recipe : 'NO RAW',
          cls: hasRaw ? '' : 'muted',
          a: 'raw',
          dim: !hasRaw,
        },
        ...gotoOrigRows,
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
        { label: '', sec: 'SETTINGS' },
        { label: 'PLAYBACK SETTINGS', value: '', a: 'menu' },
      ];
    }
    return [
      { label: 'SET KEY FRAME', value: String(key.no).padStart(4, '0'), a: 'key' },
      { label: 'RATE GROUP', value: rateVal, cls: rates.length > 1 ? 'muted' : '', a: 'rate' },
      { label: 'PROTECT GROUP', value: prot ? 'ON' : 'OFF', a: 'protect', noChev: nc },
      {
        label: 'RAW CONVERT ALL',
        value: hasRaw ? key.recipe : 'NO RAW',
        cls: hasRaw ? '' : 'muted',
        a: 'raw',
        dim: !hasRaw,
      },
      ...gotoOrigRows,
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
      { label: 'PLAYBACK SETTINGS', value: '', a: 'menu' },
    ];
  }

  private actionRows(g: PhotoGroup): ListRow[] {
    return this.actionItems(g).filter((x) => !x.sec);
  }

  private qItems(p: Photo): ListRow[] {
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
    const canRaw = p.raw || Boolean(p.versions?.length || p.sourcePhotoNo !== undefined);
    const origPhoto = this.originOf(p);
    const tail: ListRow[] =
      p.type === 'movie'
        ? [
            { label: 'SAVE STILL', value: '', a: 'stock' },
            { label: 'MOVIE TRIM', value: fmtDur(p.dur), a: 'stock' },
            { label: 'SEND TO PHONE', value: '', a: 'send' },
          ]
        : [
            {
              label: 'RAW CONVERSION',
              value: canRaw ? p.recipe : 'NO RAW',
              cls: canRaw ? '' : 'muted',
              a: 'raw',
              dim: !canRaw,
            },
            ...(origPhoto
              ? [{ label: 'GO TO ORIGINAL', value: fno(origPhoto), a: 'gotoOrig' }]
              : []),
            { label: 'CROP', value: '', a: 'stock' },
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
    const settingsSec: ListRow[] = [
      { label: '', sec: 'SETTINGS' },
      { label: 'PLAYBACK SETTINGS', value: '', a: 'menu' },
    ];
    return [...base, ...tail, ...viewSec, ...settingsSec];
  }

  private qRows(p: Photo): ListRow[] {
    return this.qItems(p).filter((x) => !x.sec);
  }

  private eraseRows(e: { p: Photo | null; g: PhotoGroup | null }): ListRow[] {
    const p = e.p;
    const g = e.g;
    const r = this.rejects();
    const out: ListRow[] = [];
    if (p) {
      const derivedCount = this.photos.filter(
        (x) => !x.erased && x.sourcePhotoNo === p.no && x.no !== p.no,
      ).length;
      out.push({
        label: 'ERASE THIS FRAME',
        value: p.protect
          ? 'PROTECTED'
          : derivedCount > 0
            ? `${fileKind(p)} · ${derivedCount} ${derivedCount === 1 ? 'EDIT' : 'EDITS'} → JPEG`
            : `${fileKind(p)} · NO UNDO`,
        cls: 'danger',
        a: 'all',
        noChev: true,
        dim: p.protect,
      });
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

  private purgeRows(r: readonly Photo[]): ListRow[] {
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

  /** The model of a screen drawn by a component. */
  private viewModel(view: ComponentView): ViewModel {
    switch (view) {
      case 'erase':
        return this.eraseModel();
    }
  }

  private renderViewHtml(view: Exclude<ViewName, ComponentView>): string {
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
    const g = p.group && this.gOn(p.group) ? p.group : null;
    let h = `<div class="photo">${sceneHtml(p, 'left:0;top:0;width:720px;height:480px')}</div>`;
    if (p.rejected) h += '<div class="abs" style="inset:0;background:rgba(0,0,0,.35)"></div>';
    if (this.st.disp === 1) {
      if (p.type === 'movie' && !this.st.movie.playing) {
        h += `<div class="abs mbtn" style="left:315px;top:195px;width:90px;height:90px;border-radius:50%;background:rgba(0,0,0,.55);display:flex;align-items:center;justify-content:center">${ICONS.play()}</div>`;
      }
      if (this.st.histOverlay && p.type !== 'movie') {
        h += this.renderHistOverlay(p, false);
      }
      return h + (this.st.inGroup && p.type !== 'movie' ? this.renderSingleStrip(p, false) : '');
    }
    h += `<div class="scrimT"></div><div class="scrimB"${this.st.inGroup ? ' style="height:220px"' : ''}></div>`;
    if (p.type === 'movie') h += this.renderSingleMovie(p);
    let chip = '';
    const verChip = p.versionLabel
      ? `<span class="chip" style="background:rgba(65,199,100,.22);border:1px solid rgba(65,199,100,.65);color:#bdf5ca">${p.versionLabel}</span>`
      : '';
    if (this.st.inGroup) {
      const fr = this.gFrames(this.st.inGroup);
      chip = `<span class="chip" data-t="chip">${ICONS.stack()}<span>${this.st.inGroup.short} ${fr.indexOf(p) + 1}/${fr.length}</span></span>${verChip}`;
    } else if (g) {
      chip = `<span class="chip" data-t="chip">${ICONS.stack()}<span>${g.short} · ${this.gFrames(g).length}</span></span>${verChip}<span class="ov-sm" style="font-size:16.5px;font-weight:500;color:#f4f4f4">▲ OPEN</span>`;
    } else if (verChip) {
      chip = verChip;
    } else if (p.developedUrl) {
      chip = '<span class="chip">DEV</span>';
    } else if (p.type === 'movie') {
      chip = '<span class="chip">MOV</span>';
    }
    const neutral = this.OPT.recipeStyle === 'neutral';
    const topSlot =
      !neutral && p.c
        ? `<span style="padding:1px 7px;border-radius:4px;background:#8f6ae8;font-size:18px;font-weight:700">${p.c}</span>`
        : '';
    const qual =
      p.type === 'movie'
        ? '4K 30P'
        : `${p.jpeg ? 'F' : ''}${p.jpeg && p.raw ? '+' : ''}${p.raw ? 'RAW' : ''}`;
    h += `<div class="abs ov" style="left:20px;top:14px;width:680px;display:flex;align-items:flex-start;justify-content:space-between">
      <div class="hudpill" style="display:flex;flex-direction:column;gap:3px">
        <div style="display:flex;align-items:center;gap:12px"><span style="font-size:${neutral ? 23 : 26}px;letter-spacing:1px">${fno(p)}</span>${chip}</div>
        <div class="ov-sm" style="font-size:16.5px;font-weight:500;color:#f2f2f2;letter-spacing:.35px">${dateOf(p)}</div>
      </div>
      <div class="hudpill" style="display:flex;align-items:center;gap:11px">${p.rating ? this.starsHtml(p.rating) : ''}${p.protect ? ICONS.lock() : ''}${this.marksHtml(p)}${topSlot}<span class="ov-md" style="font-size:19px;font-weight:500;color:#f0f0f0">${qual}</span></div></div>`;
    if (this.st.inGroup && p.type !== 'movie') h += this.renderSingleStrip(p, true);
    if (this.st.histOverlay && p.type !== 'movie') h += this.renderHistOverlay(p, true);
    if (p.type !== 'movie') {
      const recHtml = neutral
        ? `<div class="hudpill ov-md" style="display:flex;align-items:center;gap:8px;font-size:18px;font-weight:500;color:#f2f2f2"><span>${p.recipe}</span><span style="color:#e0e0e0">· 3:2 L</span></div>`
        : `<div class="hudpill" style="display:flex;align-items:baseline;gap:16px;font-size:25px"><span class="${p.c ? 'purple' : ''}">${p.recipe}</span><span style="color:#ddd">3:2 L</span></div>`;
      h += `<div class="abs ov" style="left:20px;bottom:14px;width:680px;display:flex;justify-content:space-between;align-items:center">
        <div class="hudpill" style="display:flex;gap:20px;font-size:${neutral ? 23 : 25}px"><span>${p.ss}</span><span>${p.f}</span><span>${p.iso}</span><span>${p.ev}</span></div>
        ${recHtml}</div>`;
    }
    return h;
  }

  private renderSingleStrip(p: Photo, label: boolean): string {
    const g = this.st.inGroup;
    if (!g) return '';
    const fr = this.gFrames(g);
    const i = fr.indexOf(p);
    const key = this.keyOf(g);
    const hdr = label
      ? `<div class="abs strip" style="left:20px;top:314px;width:680px;display:flex;justify-content:space-between;align-items:center;font-size:16.5px;letter-spacing:.4px"><span class="stripcap">${g.label} · ${hms(fr[0].abs)}</span><span class="stripcap">${fr.filter((x) => x.picked).length} PICKED · ▲ GRID · AF-L COMPARE · ▼/BACK EXIT</span></div>`
      : '';
    return hdr + this.groupRoll(fr, i, key, 344, 60, 40, 66);
  }

  private renderHistOverlay(p: Photo, withHud: boolean): string {
    const channels = this.OPT.histOverlayMode === 'channels';
    const topPos = this.st.inGroup ? 'top:64px' : `bottom:${withHud ? 54 : 18}px`;
    const title =
      p.film === 'ACROS'
        ? 'LUMA HISTOGRAM'
        : channels
          ? 'Y / R / G / B HISTOGRAM'
          : 'RGB HISTOGRAM';
    const body = channels ? histChannelsSvg(p, 252, 42) : histSvg(p, 252, 96);
    return `<div class="abs hist-ov${channels ? ' is-channels' : ''}" style="right:20px;${topPos}">
      <div class="hist-ov-head"><span>${title}</span><span>▼ HIDE</span></div>
      ${body}
    </div>`;
  }

  private renderSingleMovie(p: Photo): string {
    const m = this.st.movie;
    const pct = (m.t / p.dur) * 100;
    const cue = m.playing ? '▼ STOP' : '▲ PLAY';
    return `<div class="abs mbtn" style="left:315px;top:195px;width:90px;height:90px;border-radius:50%;background:rgba(0,0,0,.58);display:flex;align-items:center;justify-content:center">${m.playing ? ICONS.pause() : ICONS.play()}</div>
      <div class="abs ov" style="left:20px;top:416px;width:680px;display:flex;align-items:center;gap:14px;font-size:20px">
        <span>${fmtDur(m.t)}</span><div style="position:relative;flex:1;height:6px;border-radius:3px;background:rgba(255,255,255,.35)"><div style="position:absolute;left:0;top:0;height:6px;width:${pct}%;border-radius:3px;background:#fff"></div><div style="position:absolute;left:calc(${pct}% - 8px);top:-5px;width:16px;height:16px;border-radius:50%;background:#fff"></div></div><span style="color:#eee">${fmtDur(p.dur)}</span><span class="ov-sm" style="color:#ddd;font-size:15.5px;letter-spacing:.5px">${cue}</span><span style="color:#ddd;font-size:17px">VOL ${m.vol}</span></div>`;
  }

  private renderInfo(p: Photo): string {
    const page = this.st.infoPage || 0;
    const [expMode, meter] = (p.mode || 'A · MULTI').split(' · ');
    const flNum = parseInt(p.fl, 10) || 35;
    const flEq = Math.round(flNum * 1.5);
    const hasOis = /55-200|100-400/.test(p.lens);
    const isLong = p.ss.includes('"');
    const gAll = p.group ? this.gFrames(p.group) : null;
    const dev = p.developedSummary;
    const pages: readonly { name: string; rows: readonly (readonly [string, string])[] }[] = [
      {
        name: 'RECIPE',
        rows: [
          ['FILM', dev?.FILM ?? p.film],
          ['GRAIN', dev?.GRAIN ?? (p.c ? 'WEAK' : 'OFF')],
          ['DR', dev?.DR ?? 'DR200'],
          ['WB', dev?.WB ?? 'AUTO'],
          ['WB SHIFT', dev?.['WB SHIFT'] ?? (p.c ? 'R+2 B-5' : '0')],
          ['COLOR', dev?.COLOR ?? (p.c ? '+2' : '0')],
          ['HIGHLIGHT', dev?.HIGHLIGHT ?? (p.c ? '+1' : '0')],
          ['SHADOW', dev?.SHADOW ?? (p.c ? '+1' : '0')],
          ['SHARP', dev?.SHARP ?? (p.c ? '+1' : '0')],
          ['NR', dev?.NR ?? (p.c ? '-4' : '0')],
          ['CHROME FX', dev?.['CHROME FX'] ?? (p.c ? 'STRONG' : 'OFF')],
          ['CLARITY', dev?.CLARITY ?? (p.c ? '+1' : '0')],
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
      `<div class="abs info-thumb" style="left:20px;top:58px;width:${tw}px;height:${th}px;overflow:hidden">${sceneHtml(p, 'inset:0')}${hiClip ? '<div class="blink"></div><div class="badge" style="position:absolute;left:6px;top:6px;background:rgba(195,28,36,.88);font-size:13px">HI CLIP</div>' : ''}${afBox}</div>
    <div class="abs" style="left:${rx}px;top:58px;width:${rw}px;display:flex;flex-direction:column;gap:${G ? 6 : 10}px">
      ${histSvg(p, rw, hh)}
      <div style="display:flex;gap:14px;font-size:${G ? 22 : 24}px;white-space:nowrap"><span>${p.ss}</span><span>${p.f}</span><span>${p.iso}</span><span>${p.ev}</span></div>
      <div style="display:flex;align-items:baseline;justify-content:space-between;gap:10px;font-size:17.5px;color:#bbb"><span style="white-space:nowrap;overflow:hidden;text-overflow:ellipsis">${p.lens} · <span style="color:#ddd">${p.fl}</span></span><span style="font-size:15px;color:#999;letter-spacing:.4px;white-space:nowrap">${p.mode}</span></div>
      <div style="display:flex;align-items:center;justify-content:space-between;gap:10px;font-size:17px;color:#bbb;white-space:nowrap"><span style="overflow:hidden;text-overflow:ellipsis">3:2 L · ${p.jpeg ? 'F' : ''}${p.jpeg && p.raw ? '+' : ''}${p.raw ? 'RAW' : ''} · ${p.drive}</span><span>${p.rating ? this.starsHtml(p.rating) : ''}</span></div>
    </div>
    <div class="abs info-sec" style="left:20px;top:${G ? 290 : 294}px;width:680px;border-top:1px solid #2c2c2c;padding-top:8px">
      <div style="display:flex;align-items:center;gap:8px">${subTabs}${pageMeta}<span style="margin-left:auto;font-size:15px;color:#999;letter-spacing:.5px">OK ${page + 1}/3</span></div>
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
    s += `<div style="position:absolute;inset:0;overflow:hidden">${sceneHtml(p, 'inset:0')}${(p.rejected && !it.stack) || softUnpicked ? '<div style="position:absolute;inset:0;background:rgba(0,0,0,.52)"></div>' : ''}</div>`;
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
    scrollKey: 0 | 1,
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
        return `<div data-i="${j}" class="rth${j === cur && !this.st.lib.rail ? ' cur' : ''}" style="left:${xs[j]}px;width:${W}px;height:${H}px">${sceneHtml(q, 'inset:0')}${t.stack ? '<div style="position:absolute;left:0;top:0;right:0;height:3px;background:#fff;opacity:.85"></div>' : ''}${!t.stack && q.picked ? `<div style="position:absolute;right:3px;top:6px">${this.dotHtml('#26ba7b')}</div>` : ''}${!t.stack && q.rejected ? `<div style="position:absolute;right:3px;top:6px">${this.dotHtml('#e0444e')}</div>` : ''}</div>`;
      })
      .join('');
    h += `<div class="rollbox" style="left:0;top:${stripTop - 10}px;width:${A.w}px;height:${H + 16}px">${this.rollStrip(`film${tab}`, `${tab}|${flat.length}|${this.S.grouped}`, xs, cur, A.w / 2 - W / 2, thumbs)}</div>`;
    return h;
  }

  private tabHead(tab: number): [string, string] {
    const L = this.st.lib;
    const cnt = (t: string) => `<span style="font-size:18px;color:#aaa">${t}</span>`;
    if (tab === 0) {
      const n = this.libFlat().length;
      const gpill =
        this.OPT.groupToggle === 'fn'
          ? `<span data-t="grp" style="display:inline-flex;align-items:center;gap:5px;padding:1px 8px;border:1px solid ${this.S.grouped ? '#666' : '#ddd'};border-radius:4px;font-size:14px;color:${this.S.grouped ? '#ccc' : '#fff'};margin-right:10px;letter-spacing:.6px;cursor:pointer">${ICONS.stack(this.S.grouped ? '#ccc' : '#fff', 13)}${this.S.grouped ? 'STACKED' : 'FLAT'}</span>`
          : '';
      return [
        'PLAYBACK · ALL',
        `<span style="display:inline-flex;align-items:center">${gpill}${cnt(`${n} ITEMS · ${this.live().length} FRAMES`)}</span>`,
      ];
    }
    if (tab === 1) return ['PICKS', cnt(`${this.live().filter((p) => p.picked).length} FRAMES`)];
    if (tab === 2) {
      if (this.OPT.daysView === 'sessions') {
        return [
          'SESSIONS & DAYS',
          cnt(`${this.M.length} SESSIONS · ${this.daysWithPhotos().length} DAYS`),
        ];
      }
      return [
        'NOVEMBER 2026',
        cnt(
          `${this.OPT.layout === 'tabs' ? 'NOVEMBER 2026 · ' : ''}${this.daysWithPhotos().length} DAYS`,
        ),
      ];
    }
    const n = this.menuItems().filter((x) => !x.sec).length;
    return ['PLAYBACK MENU', this.pgHtml(Math.min(L.scur, n - 1) + 1, n)];
  }

  private renderRail(active: number, focus: boolean): string {
    const top = (i: number) => 12 + i * 62 + (i >= 3 ? 13 : 0);
    const prev = this.st.lib.ptab;
    const d = top(prev) - top(active);
    const fl = this.hideTabs() ? ` float${this.st.lib.prail ? '' : ' slide'}` : '';
    return `<div class="rail${focus ? ' focus' : ''}${fl}"><div class="pill${focus ? ' focus' : ''}${d ? ' mv' : ''}" style="top:${top(active)}px;--pd:${d}px"></div>${LIBRARY_TABS.map((t, i) => `${i === 3 ? '<div class="sep"></div>' : ''}<div data-tab="${i}" class="tab${i === active ? ' on' : ''}" aria-label="${t.name}" title="${t.name}">${t.svg}</div>`).join('')}</div>`;
  }

  private renderTbar(active: number, focus: boolean): string {
    const fl = this.hideTabs() ? ` float${this.st.lib.prail ? '' : ' slide'}` : '';
    return `<div class="tbar${focus ? ' focus' : ''}${fl}">${LIBRARY_TABS.map((t, i) => `${i === 3 ? '<div class="tsep"></div>' : ''}<div data-tab="${i}" class="ttab${i === active ? ' on' : ''}" aria-label="${t.name}" title="${t.name}">${t.svg}</div>`).join('')}<div class="tline"></div><div class="cnt">${this.tabHead(active)[1]}</div></div>`;
  }

  private renderChrome(tab: number): string {
    const L = this.st.lib;
    if (this.hideTabs() && !L.rail) return '';
    return this.OPT.layout === 'tabs' ? this.renderTbar(tab, L.rail) : this.renderRail(tab, L.rail);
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
    if (A.title) {
      const [t, r] = this.tabHead(tab);
      h += this.titleHtml(t, r);
    }
    const area = (inner: string) =>
      `<div style="position:absolute;left:0;top:${A.top}px;width:${A.w}px;height:${A.h}px;overflow:hidden">${inner}</div>`;

    if (tab === 0 || tab === 1) {
      const secs = tab === 0 ? this.libSections() : this.picksSections();
      const flat = secs.flatMap((s) => s.items);
      if (tab === 0) L.cur = Math.max(0, Math.min(L.cur, flat.length - 1));
      else L.pcur = Math.max(0, Math.min(L.pcur, flat.length - 1));
      const cur = tab === 0 ? L.cur : L.pcur;
      if (!flat.length) {
        h += `<div style="position:absolute;left:40px;top:${A.top + 130}px;width:${A.w - 80}px;text-align:center;font-size:22px;color:#bbb;line-height:1.4">${tab === 1 ? 'No picks yet.<br>Press AE-L on a frame to pick it.' : 'No images on the card.'}</div>`;
      } else if (this.filmOn(tab)) {
        h += area(this.renderFilm(secs, cur, A, tab));
      } else {
        h += area(this.renderGrid(secs, cur, tab, A, this.gm(A.w, L.cols)).html);
      }
    } else if (tab === 2) {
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
                `<div style="position:relative;width:48px;height:32px;overflow:hidden;background:#111;flex-shrink:0">${sceneHtml(this.itemPhoto(it), 'inset:0')}</div>`,
            )
            .join('');
          out += `<div data-i="${i}" class="row${this.fCls(i === L.dcur && !L.rail)}" style="position:absolute;top:${y}px;width:${A.w}px;gap:14px;padding-left:18px;height:62px">
            <div style="display:flex;gap:4px;width:152px;flex-shrink:0">${thumbs}</div>
            <span style="flex:1;min-width:0;font-size:22px">${hm(s.start)}${hm(s.end) !== hm(s.start) ? ` – ${hm(s.end)}` : ''}</span>
            <span style="font-size:18px;color:#a0a0a0">${s.count} FR${np ? ` · <span style="color:#3ec7b5">${np} PICK</span>` : ''}</span>${ICONS.chev}</div>`;
          y += 62;
        });
        const old = L.scroll[2];
        L.scroll[2] = this.scrollFor(fy, 62, old, A.h);
        h += area(
          `<div class="${this.scrolledAttr(old, L.scroll[2])}position:absolute;left:0;top:${-L.scroll[2]}px;width:${A.w}px">${out}</div>`,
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
          h += `<div${has ? ` data-day="${days.indexOf(d)}"` : ''} style="position:relative;height:${ch}px;overflow:hidden;background:${inM ? '#242424' : 'transparent'}">${rep ? sceneHtml(rep, 'inset:0') : ''}${inM ? `<div class="daynum ${has ? 'has' : 'empty'}">${d}</div>` : ''}${has ? `<div style="position:absolute;right:4px;bottom:4px" class="badge">${has}</div>` : ''}${foc ? '<div class="ring" style="left:0;top:0;right:0;bottom:0"></div>' : ''}</div>`;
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
      const old = L.scroll[3];
      L.scroll[3] = this.scrollFor(fy, 57, old, A.h);
      h += area(
        `<div class="${this.scrolledAttr(old, L.scroll[3])}position:absolute;left:0;top:${-L.scroll[3]}px;width:${A.w}px">${out}</div>`,
      );
    }
    return `${h}</div></div>${this.renderChrome(tab)}`;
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
    return p ? sceneHtml(p, 'left:0;top:0;width:720px;height:480px') : this.canvasBg();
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

  private renderPicker(): string {
    const pk = this.st.pick;
    if (!pk) return this.libBg();
    const sp = this.settingSpec(pk.k);
    if (!sp) return this.libBg();
    const opts = sp.opts;
    pk.cur = Math.max(0, Math.min(pk.cur, opts.length - 1));
    const curVal = this.S[pk.k] as string | number;
    const list: ListRow[] = opts.map((o) => ({
      label: o.label,
      value: o.v === curVal ? ICONS.check('#3ec7b5', 16) : '',
      noChev: true,
    }));
    return `${this.libBg()}<div class="abs shade" data-t="out" style="inset:0;background:rgba(0,0,0,.42)"></div>
      <div class="abs panel side popup" style="right:0;top:0;width:360px;height:480px;background:rgba(27,27,27,.97);border-left:1px solid #2c2c2c">
        ${this.titleHtml(sp.title, this.pgHtml(pk.cur + 1, opts.length))}
        <div style="position:absolute;left:0;top:48px;width:360px;height:388px;overflow:hidden">${this.rowsHtml(list, pk.cur, 24)}</div>
        <div class="pfoot" style="position:absolute;left:0;bottom:0;width:360px;height:44px;background:#111;display:flex;align-items:center;gap:18px;padding:0 18px;box-sizing:border-box;font-size:17px;color:#ccc"><div><span class="k">OK</span>SET</div><div style="margin-left:auto"><span class="k">◀ / BACK</span>CANCEL</div></div>
      </div>`;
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
      h += `<div data-i="${i}" style="position:absolute;left:${x}px;top:${yy}px;width:161px;height:107px"><div style="position:absolute;inset:0;overflow:hidden">${sceneHtml(f, 'inset:0')}${f.rejected ? '<div style="position:absolute;inset:0;background:rgba(0,0,0,.45)"></div>' : ''}</div>
        <div class="fnum">${String(f.no).padStart(4, '0')}${f.versionLabel ? ` · ${f.versionLabel}` : ''}${f.ev !== '±0' && g.kind === 'bkt' ? ` · ${f.ev}` : ''}${g.kind === 'bkt' && f.film !== 'CLASSIC CHROME' ? ` · ${f.film}` : ''}</div>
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
        ['Q', 'EDIT RAW'],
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
      const bg =
        a.from === 'lib'
          ? this.libBg()
          : a.from === 'stack'
            ? this.stackBg()
            : this.singleBg(this.st.inGroup ? this.st.photo : key);
      const canFrame = Boolean(a.frame || (a.from === 'single' && this.st.inGroup));
      const list = this.renderSecList(items, a.cur, a.scroll || 0, 440, 24);
      a.scroll = list.sc;
      const overText = a.from === 'single' && this.st.disp === 2;
      const card = `<div class="abs gcard${overText ? ' popup' : ''}" style="left:16px;bottom:${a.from === 'stack' ? 54 : 18}px;width:248px;background:${overText ? '#181818' : 'rgba(18,18,18,.88)'};border:1px solid #3a3a3a;border-radius:6px;padding:12px 14px;box-sizing:border-box;display:flex;flex-direction:column;gap:6px;font-size:17px">
        <div style="display:flex;align-items:center;gap:8px;font-size:19px">${ICONS.stack('#fff', 17)}<span style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap">${g.label}</span></div>
        <div class="muted">${fr.length} FRAMES · ${hms(fr[0].abs)}</div>
        <div style="display:flex;align-items:center;gap:14px;margin-top:2px">
          <span style="display:inline-flex;align-items:center;gap:6px"><span class="pick" style="width:18px;height:18px">${ICONS.check('#fff', 11)}</span>${np} PICKED</span>
          <span style="display:inline-flex;align-items:center;gap:6px"><span class="rej" style="width:18px;height:18px">${ICONS.x(10)}</span>${nr} REJ</span>
        </div></div>`;
      return `${bg}<div class="abs shade" data-t="out" style="inset:0;background:rgba(0,0,0,.42)"></div>${a.from === 'single' && this.st.disp !== 2 ? `<div class="abs ov" style="left:20px;top:14px;font-size:22px">${fno(key)}</div>` : ''}${card}
        <div class="abs panel side${overText ? ' popup' : ''}" style="right:0;top:0;width:440px;height:480px;background:${overText ? '#1b1b1b' : 'rgba(27,27,27,.95)'};border-left:1px solid #2c2c2c">${this.titleHtml(this.qScopeHeader('group', canFrame, 'THIS GROUP'), this.pgHtml(a.cur + 1, rs.length))}${list.html}</div>`;
    }
    const old = a.scroll || 0;
    a.scroll = this.scrollFor(a.cur * 57, 57, old, 432);
    let h = this.canvasBg() + this.titleHtml('GROUP ACTIONS', this.pgHtml(a.cur + 1, rs.length));
    h += `<div class="abs info-side" style="left:0;top:48px;width:260px;height:432px;border-right:1px solid #2c2c2c;padding:18px 18px 0 20px;box-sizing:border-box;display:flex;flex-direction:column;gap:14px">
      <div style="position:relative;width:222px;height:148px"><div style="position:absolute;left:8px;top:-8px;width:206px;height:148px;background:#3b3b3b"></div><div style="position:absolute;left:4px;top:-4px;width:214px;height:148px;background:#5a5a5a"></div>
      <div style="position:absolute;inset:0;overflow:hidden">${sceneHtml(key, 'inset:0')}</div><div style="position:absolute;left:6px;top:6px" class="badge">${ICONS.key()}<span>KEY ${String(key.no).padStart(4, '0')}</span></div></div>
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
    return `<div class="zs">${sceneHtml(p, `left:${W / 2 - cx * w}px;top:${H / 2 - cy * h}px;width:${w}px;height:${h}px`)}</div>`;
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
      <div class="abs" style="right:20px;bottom:60px;width:120px;height:80px;border:1.5px solid rgba(255,255,255,.85);overflow:hidden">${sceneHtml(p, 'inset:0;opacity:.75')}<div style="position:absolute;left:${(cx - 1 / (2 * z.z)) * 120}px;top:${(cy - 1 / (2 * z.z)) * 80}px;width:${120 / z.z}px;height:${80 / z.z}px;border:1.5px solid #fff;background:rgba(255,255,255,.25);box-sizing:border-box"></div></div>` +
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
    const from = this.st.qFrom ?? 'single';
    const rs = this.qRows(p);
    this.st.q = Math.min(this.st.q, rs.length - 1);
    const bg = from === 'lib' ? this.libBg() : from === 'stack' ? this.stackBg() : this.singleBg(p);
    const grp =
      this.OPT.qStack === 'drawer'
        ? (this.st.qGroup ?? (from !== 'lib' && this.st.inGroup ? this.st.inGroup : null))
        : null;
    const list = this.renderSecList(this.qItems(p), this.st.q, this.st.qScroll || 0, 440, 24);
    this.st.qScroll = list.sc;
    const overText = from === 'single' && this.st.disp === 2;
    return `${bg}<div class="abs shade" data-t="out" style="inset:0;background:rgba(0,0,0,.38)"></div>${from === 'single' && this.st.disp !== 2 ? `<div class="abs ov" style="left:20px;top:14px;font-size:22px">${fno(p)}</div>` : ''}
      <div class="abs panel side${overText ? ' popup' : ''}" style="right:0;top:0;width:440px;height:480px;background:${overText ? '#1b1b1b' : 'rgba(27,27,27,.95)'};border-left:1px solid #2c2c2c">${this.titleHtml(this.qScopeHeader('frame', Boolean(grp), p.type === 'movie' ? 'THIS CLIP' : 'THIS FRAME'), this.pgHtml(this.st.q + 1, rs.length))}${list.html}</div>`;
  }

  private renderSlotPick(): string {
    const s = this.st.slot;
    if (!s) return this.canvasBg();
    const from = s.back === 'actions' ? this.st.act.from : (this.st.qFrom ?? 'single');
    const bg =
      from === 'lib'
        ? this.libBg()
        : from === 'stack'
          ? this.stackBg()
          : this.singleBg(this.st.photo);
    const list: ListRow[] = CUSTOM_SLOTS.map((k) => {
      const cur = this.liveSlots[k];
      const same = cur === s.recipe;
      return {
        label: k,
        value: cur ? (same ? `<span style="color:#3ec7b5">${cur} ✓</span>` : cur) : 'EMPTY',
        cls: same ? '' : 'muted',
        noChev: true,
      };
    });
    const old = s.scroll || 0;
    s.scroll = this.scrollFor(s.cur * 57, 57, old, 388);
    return `${bg}<div class="abs shade" data-t="out" style="inset:0;background:rgba(0,0,0,.45)"></div>
      <div class="abs panel side popup" style="right:0;top:0;width:440px;height:480px;background:rgba(27,27,27,.97);border-left:1px solid #2c2c2c">
        ${this.titleHtml(`SAVE "${s.recipe.toUpperCase()}"`, this.pgHtml(s.cur + 1, CUSTOM_SLOTS.length))}
        <div style="position:absolute;left:0;top:48px;width:440px;height:388px;overflow:hidden"><div class="${this.scrolledAttr(old, s.scroll)}position:absolute;left:0;top:${-s.scroll}px;width:440px">${this.rowsHtml(list, s.cur, 22)}</div></div>
        <div class="pfoot" style="position:absolute;left:0;bottom:0;width:440px;height:44px;background:#111;display:flex;align-items:center;gap:18px;padding:0 18px;box-sizing:border-box;font-size:17px;color:#ccc"><div><span class="k">OK</span>SAVE TO SLOT</div><div style="margin-left:auto"><span class="k">◀ / BACK</span>CANCEL</div></div>
      </div>`;
  }

  private eraseModel(): EraseModel {
    const e = this.st.er;
    const p = e.p;
    const rows = this.eraseRows(e);
    e.cur = Math.min(e.cur, rows.length - 1);
    const behind =
      e.from === 'lib'
        ? this.libBg()
        : e.from === 'stack'
          ? this.stackBg()
          : this.singleBg(p ?? (e.g ? this.keyOf(e.g) : null));
    const info = p
      ? `${fno(p)} · ${fileKind(p)} · ${(p.jpeg ? 13 : 0) + (p.raw ? 24 : 0)} MB`
      : e.g
        ? `${e.g.label} · ${this.gFrames(e.g).length} FRAMES`
        : '';
    return { view: 'erase', behind, info, rows, cur: e.cur, slide: this.rowBarAnim };
  }

  private renderPurge(): string {
    const r = this.rejects();
    const rs = this.purgeRows(r);
    this.st.purge = Math.min(this.st.purge, rs.length - 1);
    const top = Math.max(24, 240 - (48 + 56 + rs.length * 57 + 44) / 2);
    return `<div class="abs shade" data-t="out" style="inset:0;background:rgba(14,14,14,.86)"></div><div class="abs panel popup" style="left:110px;top:${top}px;width:500px;background:#1b1b1b;border:1px solid #3a3a3a;border-radius:6px;overflow:hidden">
      <div class="title"><div class="t">ERASE REJECTS</div><span style="font-size:18px;color:#a0a0a0">${mb(r)} MB</span></div>
      <div style="display:flex;gap:6px;padding:14px 20px;flex-wrap:wrap">${r
        .slice(0, 10)
        .map(
          (p) =>
            `<div style="position:relative;width:40px;height:27px;overflow:hidden">${sceneHtml(p, 'inset:0')}</div>`,
        )
        .join(
          '',
        )}${r.length > 10 ? `<span style="font-size:18px;color:#aaa;align-self:center">+${r.length - 10}</span>` : ''}</div>
      ${this.rowsHtml(rs, this.st.purge)}
      <div style="padding:12px 20px;font-size:17px;color:#aaa">Protected frames are kept.</div></div>`;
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
      h += `<div data-i="${i}" style="position:absolute;left:${x}px;top:${yy}px;width:161px;height:107px"><div style="position:absolute;inset:0;overflow:hidden">${sceneHtml(f, 'inset:0')}<div style="position:absolute;inset:0;background:rgba(0,0,0,.35)"></div></div>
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
    const list = this.navList();
    const idx = this.itemIndexOf(p, list);
    const g = p.group && this.gOn(p.group) ? p.group : null;

    if (k === 'left' || k === 'right') {
      this.stopMovie();
      const d = k === 'right' ? 1 : -1;
      if (this.st.inGroup) {
        const fr = this.gFrames(this.st.inGroup);
        const cur = fr.indexOf(p);
        const next = cur + d;
        if (next < 0) {
          this.toast('FIRST FRAME IN BURST · ▼ OR BACK TO EXIT');
          return;
        }
        if (next >= fr.length) {
          this.toast('LAST FRAME IN BURST · ▼ OR BACK TO EXIT');
          return;
        }
        this.st.photo = fr[next];
      } else {
        this.st.photo = this.itemPhoto(list[(idx + d + list.length) % list.length]);
      }
      return;
    }
    if (k === 'fl' || k === 'fr') {
      this.stopMovie();
      this.st.inGroup = null;
      const ms = this.S.order === 'TOP' ? [...this.M].reverse() : this.M;
      const si = ms.findIndex((s) => s.photos.includes(p));
      const ns = ms[(si + (k === 'fr' ? 1 : -1) + ms.length) % ms.length];
      if (!ns || !ns.items.length) return;
      const target = this.S.order === 'TOP' ? ns.items.at(-1) : ns.items[0];
      if (target) this.st.photo = this.itemPhoto(target);
      this.toast(sessionHead(ns));
      return;
    }
    if (isMovie && k === 'up') {
      this.startMovie();
      return;
    }
    if (isMovie && k === 'down') {
      this.stopMovie(true);
      return;
    }
    if (isMovie && this.st.movie.playing && (k === 'rl' || k === 'rr')) {
      this.st.movie.vol = Math.max(0, Math.min(10, this.st.movie.vol + (k === 'rr' ? 1 : -1)));
      return;
    }
    if (k === 'up') {
      if (this.st.inGroup) {
        this.openStack(this.st.inGroup, 'single', this.gFrames(this.st.inGroup).indexOf(p));
      } else if (g) {
        this.st.inGroup = g;
      }
      return;
    }
    if (k === 'down') {
      if (this.st.inGroup) {
        this.st.inGroup = null;
      } else if (this.st.disp !== 2) {
        this.st.histOverlay = !this.st.histOverlay;
      }
      return;
    }
    if (k === 'ok') {
      if (this.st.disp === 2) {
        this.st.infoPage = (this.st.infoPage + 1) % 3;
        return;
      }
      if (isMovie) {
        this.toggleMovie();
        return;
      }
      if (!this.st.inGroup && g) {
        this.openActions(g, 'single');
        return;
      }
      this.stopMovie();
      this.st.view = 'qpage';
      this.st.q = 0;
      this.st.qScroll = 0;
      this.st.qFrom = 'single';
      this.st.qGroup = this.st.inGroup;
      if (this.st.inGroup) {
        this.tipOnce('q-scope', 'TURN FRONT DIAL TO SWITCH FRAME / GROUP');
      }
      return;
    }
    if (k === 'back') {
      if (this.st.inGroup) {
        this.st.inGroup = null;
        return;
      }
      this.st.disp = ((this.st.disp + 1) % 3) as 0 | 1 | 2;
      return;
    }
    if (k === 'rl') {
      this.stopMovie();
      if (this.st.inGroup) {
        this.openStack(this.st.inGroup, 'single', this.gFrames(this.st.inGroup).indexOf(p));
        return;
      }
      this.openLib(0);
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
      if (isMovie) {
        this.stopMovie();
        this.st.view = 'qpage';
        this.st.q = 0;
        this.st.qScroll = 0;
        this.st.qFrom = 'single';
        this.st.qGroup = null;
        return;
      }
      this.triggerEditor(p, this.st.inGroup ?? g);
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
      setTab((L.tab + (k === 'fr' ? 1 : -1) + 4) % 4);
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
      if ((L.tab === 0 || L.tab === 1) && !L.rail) {
        const flat = (L.tab === 0 ? this.libSections() : this.picksSections()).flatMap(
          (x) => x.items,
        );
        const it = flat[L.tab === 0 ? L.cur : L.pcur];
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
        setTab((L.tab + (k === nextK ? 1 : -1) + 4) % 4);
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

    if (L.tab === 0 || L.tab === 1) {
      const secs = L.tab === 0 ? this.libSections() : this.picksSections();
      const flat = secs.flatMap((s) => s.items);
      const getCur = () => (L.tab === 0 ? L.cur : L.pcur);
      const setCur = (v: number) => {
        if (L.tab === 0) L.cur = v;
        else L.pcur = v;
      };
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
        this.triggerEditor(p, it.stack ?? null);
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

    if (L.tab === 2) {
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
        if (k === 'ok' || k === 'right') {
          const s = ss[L.dcur];
          if (!s || !s.items.length) return;
          const flat = this.libFlat();
          const i = this.itemIndexOf(this.itemPhoto(s.items[0]), flat);
          L.tab = 0;
          L.cur = Math.max(0, i);
          return;
        }
        if (k === 'back' || k === 'rr') this.st.view = 'single';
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
      if (k === 'ok') {
        const d = days[L.dcur];
        const flat = this.libFlat();
        const i = flat.findIndex((it) => dayOf(this.itemPhoto(it).abs) === d);
        L.tab = 0;
        L.cur = Math.max(0, i);
        return;
      }
      if (k === 'back' || k === 'rr') this.st.view = 'single';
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
    if (k === 'left') s.cur = Math.max(0, s.cur - 1);
    else if (k === 'right') s.cur = Math.min(fr.length - 1, s.cur + 1);
    else if (k === 'up') s.cur = Math.max(0, s.cur - 4);
    else if (k === 'down') s.cur = Math.min(fr.length - 1, s.cur + 4);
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
    else if (k === 'q') this.triggerEditor(f, s.g);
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
    if (k === 'back') {
      this.st.view = a.from;
      return;
    }
    if (k === 'q') {
      this.st.view = a.from;
      this.triggerEditor(this.st.inGroup ? this.st.photo : this.keyOf(g), g);
      return;
    }
    const frameTarget = a.frame ?? (a.from === 'single' && this.st.inGroup ? this.st.photo : null);
    if (this.OPT.qStack === 'drawer' && frameTarget && (k === 'fl' || k === 'fr')) {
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
    } else if (r.a === 'raw') {
      this.st.view = a.from;
      this.triggerEditor(this.st.inGroup ? this.st.photo : this.keyOf(g), g);
    } else if (r.a === 'gotoOrig') {
      this.jumpToOriginal(this.st.inGroup ? this.st.photo : this.keyOf(g));
    } else if (r.a === 'menu') {
      this.openLib(3);
      this.st.lib.scur = 0;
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
    };
    if (k === 'up' || k === 'down') {
      this.st.q = Math.max(0, Math.min(rs.length - 1, this.st.q + (k === 'down' ? 1 : -1)));
      return;
    }
    if (k === 'back') {
      close();
      return;
    }
    if (k === 'q') {
      close();
      const grpForQ =
        this.st.qGroup ?? (from !== 'lib' && this.st.inGroup ? this.st.inGroup : null);
      this.triggerEditor(p, grpForQ);
      return;
    }
    const grp =
      this.OPT.qStack === 'drawer'
        ? (this.st.qGroup ?? (from !== 'lib' && this.st.inGroup ? this.st.inGroup : null))
        : null;
    if (grp && (k === 'fl' || k === 'fr')) {
      this.openActions(grp, from, p);
      this.st.qFrom = null;
      this.st.qGroup = null;
      return;
    }
    if (k === 'ael') {
      this.togglePick(p);
      return;
    }
    if (r.a === 'rate' && (k === 'left' || k === 'right' || k === 'ok')) {
      p.rating =
        k === 'ok' && p.rating === 5
          ? 0
          : Math.max(0, Math.min(5, p.rating + (k === 'left' ? -1 : 1)));
      return;
    }
    if (k !== 'ok' && k !== 'right') return;
    if (r.a === 'pick') this.togglePick(p);
    else if (r.a === 'grouped') {
      this.st.inGroup = null;
      this.changeSetting('grouped');
    } else if (r.a === 'protect') p.protect = !p.protect;
    else if (r.a === 'reject') {
      p.rejected = !p.rejected;
      if (p.rejected) p.picked = false;
      this.badgePopPhoto = p;
    } else if (r.a === 'raw') {
      close();
      this.triggerEditor(p, grp);
    } else if (r.a === 'gotoOrig') {
      close();
      this.jumpToOriginal(p);
    } else if (r.a === 'menu') {
      close();
      this.openLib(3);
      this.st.lib.scur = 0;
    } else if (r.a === 'stock') this.toast(`Stock ${r.label} screen for ${fno(p)}`);
    else if (r.a === 'load') {
      if (!p.c) this.toast('No recipe stored with this frame');
      else this.openSlotPick(p.recipe, 'qpage');
    } else if (r.a === 'send') this.toast('Stock image transfer');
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
      const detached = this.removePhoto(p);
      this.toast(
        detached > 0
          ? `ERASED · ${detached} ${detached === 1 ? 'EDIT' : 'EDITS'} KEPT AS JPEG`
          : 'ERASED',
      );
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
        const detached = this.cleanupAfterErase(r);
        this.refresh();
        if (this.st.photo?.erased) {
          this.st.inGroup = null;
          const l = this.chrono();
          const last = l.at(-1);
          this.st.photo = last ? this.itemPhoto(last) : null;
        }
        this.toast(
          detached > 0
            ? `${n} FRAMES ERASED · ${detached} ${detached === 1 ? 'EDIT' : 'EDITS'} → JPEG`
            : `${n} FRAMES ERASED · ${m} MB FREE`,
        );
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
          return {
            lr: 'Other file',
            ud: this.st.movie.playing ? '▼ Stop' : '▲ Play',
            ok: this.st.movie.playing ? 'Pause' : 'Play',
            disp: 'Display',
            rd: this.st.movie.playing ? 'Volume' : 'Library',
            q: 'Clip actions',
            erase: 'Reject / hold',
          };
        }
        const g = p?.group && this.gOn(p.group) ? p.group : null;
        if (this.st.disp === 2) {
          return {
            lr: this.st.inGroup ? 'Burst frame' : 'Next',
            ud: this.st.inGroup ? '▲ Grid / ▼ Exit' : g ? '▲ Open burst' : '',
            ok: 'Recipe / Cam / File',
            disp: this.st.inGroup ? 'Exit burst' : 'Photo',
            rd: this.st.inGroup ? 'Grid / zoom' : 'Library / zoom',
            rp: '100%',
            fd: 'Session',
            q: 'Edit RAW',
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
          lr: this.st.inGroup ? 'Burst frame' : 'Next',
          ud: this.st.inGroup
            ? '▲ Grid / ▼ Exit'
            : g
              ? this.st.histOverlay
                ? '▲ Burst / ▼ Hide hist'
                : '▲ Burst / ▼ Hist'
              : this.st.histOverlay
                ? '▼ Hide hist'
                : '▼ Histogram',
          ok: !this.st.inGroup && g ? 'Group actions' : 'Actions',
          disp: this.st.inGroup ? 'Exit burst' : 'Display',
          rd: this.st.inGroup ? 'Grid / zoom' : 'Library / zoom',
          rp: '100%',
          fd: 'Session',
          q: 'Edit RAW',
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
            q: 'Edit RAW',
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
            q: 'Edit RAW',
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
            q: 'Edit RAW',
            ael: 'Unpick',
            afl: 'Compare',
            erase: 'Reject / hold',
          };
        }
        if (L.tab === 2) {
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
          q: 'Edit RAW',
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
          q: 'Edit RAW',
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
        const grp =
          this.OPT.qStack === 'drawer'
            ? (this.st.qGroup ??
              (this.st.qFrom !== 'lib' && this.st.inGroup ? this.st.inGroup : null))
            : null;
        return {
          lr: 'Rating',
          ud: 'Row',
          ok: 'Change',
          disp: 'Close',
          fd: grp ? 'Frame / Group' : '',
          q: 'Edit RAW',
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

  private isDrawer(v: ViewName): boolean {
    return (
      v === 'qpage' ||
      v === 'picker' ||
      v === 'slotpick' ||
      (v === 'actions' && this.OPT.qStack === 'drawer')
    );
  }

  private isModal(v: ViewName): boolean {
    return v === 'erase' || v === 'purge';
  }

  private activeRowKey(): string {
    const v = this.st.view;
    const L = this.st.lib;
    if (v === 'lib') {
      if (L.rail) return '';
      if (L.tab === 2 && this.OPT.daysView === 'sessions') return `lib:2:${L.dcur}`;
      if (L.tab === 3) return `lib:3:${L.scur}`;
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
      histOverlay: this.st.histOverlay,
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

  /** Removes a screen's view, unmounting its component if it has one. */
  private retire(el: HTMLElement): void {
    this.mounted.get(el)?.();
    this.mounted.delete(el);
    el.remove();
  }

  private dropOld(): void {
    this.oldTimers.forEach((t) => clearTimeout(t));
    this.oldTimers = [];
    this.olds.forEach((o) => this.retire(o));
    this.olds = [];
  }

  private render(anim = ''): void {
    const screen = this.screenEl;
    if (!screen || !this.viewEl || !this.toastEl) {
      this.emit();
      return;
    }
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
    const view = this.st.view;
    if (isComponentView(view)) this.mounted.set(nv, mountView(nv, this.viewModel(view)));
    else nv.innerHTML = this.renderViewHtml(view);
    this.dropOld();
    if (isOut) {
      const o = this.viewEl;
      o.classList.add('old', anim);
      this.olds.push(o);
      screen.insertBefore(nv, o);
      this.oldTimers.push(
        setTimeout(() => {
          this.olds = this.olds.filter((x) => x !== o);
          this.retire(o);
        }, 190),
      );
    } else if (anim) {
      const o = this.viewEl;
      o.classList.add('old');
      this.olds.push(o);
      screen.insertBefore(nv, this.toastEl);
      this.oldTimers.push(
        setTimeout(() => {
          this.olds = this.olds.filter((x) => x !== o);
          this.retire(o);
        }, 220),
      );
    } else {
      screen.replaceChild(nv, this.viewEl);
      this.retire(this.viewEl);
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
      const next = fr.indexOf(p) + d;
      if (next < 0 || next >= fr.length) return null;
      return fr[next];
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
    if (this.screenEl && this.toastEl) this.screenEl.insertBefore(g, this.toastEl);
    return g;
  }

  private scrollRef(): { pitch: number; get: () => number; set: (s: number) => void } | null {
    const v = this.st.view;
    const L = this.st.lib;
    if (v === 'lib' && (L.tab !== 2 || this.OPT.daysView === 'sessions') && !this.filmOn(L.tab)) {
      const tab = L.tab as 0 | 1 | 2 | 3;
      return {
        pitch: tab === 0 || tab === 1 ? this.gm(this.geo().w, L.cols).pitch : tab === 2 ? 62 : 57,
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
      if (prev || next) {
        this.G.kind = 'swipe';
        if (prev) this.G.prev = this.ghost(prev, -720);
        if (next) this.G.next = this.ghost(next, 720);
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
    if (this.G.kind === 'swipe') {
      const hasEdge = (dx > 0 && !this.G.prev) || (dx < 0 && !this.G.next);
      const effDx = hasEdge ? dx * 0.25 : dx;
      this.viewEl.style.transform = `translateX(${effDx}px)`;
      if (this.G.prev) this.G.prev.style.transform = `translateX(${-720 + effDx}px)`;
      if (this.G.next) this.G.next.style.transform = `translateX(${720 + effDx}px)`;
    } else if ((this.G.kind === 'pan' || this.G.kind === 'cpan') && this.G.els) {
      for (const el of this.G.els) el.style.transform = `translate(${dx}px,${dy}px)`;
    } else if (this.G.kind === 'scroll' && this.G.sc) {
      this.G.sc.style.transform = `translateY(${dy}px)`;
    }
  }

  private endDrag(): void {
    if (!this.G || !this.viewEl) return;
    const { dx, dy } = this.G;
    if (this.G.kind === 'swipe') {
      const fast = Math.abs(this.G.vx) > 0.45 && Math.abs(dx) > 30;
      let d = Math.abs(dx) > 110 || fast ? (dx < 0 ? 1 : -1) : 0;
      if ((d < 0 && !this.G.prev) || (d > 0 && !this.G.next)) {
        if (d !== 0 && this.st.inGroup) {
          this.toast(
            d < 0
              ? 'FIRST FRAME IN BURST · ▼ OR BACK TO EXIT'
              : 'LAST FRAME IN BURST · ▼ OR BACK TO EXIT',
          );
        }
        d = 0;
      }
      const end = d ? -d * 720 : 0;
      const prevEl = this.G.prev;
      const nextEl = this.G.next;
      const curEl = this.viewEl;
      this.busy = true;
      const pairs: (readonly [HTMLElement, number])[] = [[curEl, 0]];
      if (prevEl) pairs.push([prevEl, -720]);
      if (nextEl) pairs.push([nextEl, 720]);
      for (const [el, o] of pairs) {
        el.style.transition = EASE;
        el.style.transform = `translateX(${o + end}px)`;
      }
      setTimeout(() => {
        prevEl?.remove();
        nextEl?.remove();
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
    if (v === 'lib' && (this.st.lib.tab === 0 || this.st.lib.tab === 1) && i !== null) {
      const n =
        this.st.lib.tab === 0 ? this.libFlat().length : this.picksSections()[0].items.length;
      if (i < n) {
        this.st.lib.rail = false;
        if (this.st.lib.tab === 0) this.st.lib.cur = i;
        else this.st.lib.pcur = i;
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
      if (hit('[data-t="chip"]')) {
        const p = this.st.photo;
        const g = this.st.inGroup ?? (p?.group && this.gOn(p.group) ? p.group : null);
        if (g && p) {
          if (!this.st.inGroup) {
            this.act(() => {
              this.st.inGroup = g;
            });
          } else {
            this.act(() => this.openStack(g, 'single', this.gFrames(g).indexOf(p)));
          }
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
      const tab = num('[data-tab]', 'tab');
      if (hit('[data-t="grp"]')) {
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
        () => (this.OPT.daysView === 'sessions' ? this.sessionRows().length : 0),
        () => this.menuItems().filter((x) => !x.sec).length,
      ];
      const n = counts[L.tab]();
      if (i === null || i >= n) return;
      L.rail = false;
      if (L.tab === 0) L.cur = i;
      else if (L.tab === 1) L.pcur = i;
      else if (L.tab === 2) L.dcur = i;
      else L.scur = i;
      this.press('ok');
      return;
    }
    if (v === 'compare' && this.st.cmp) {
      const s = num('[data-side]', 'side');
      if (s !== null && s !== this.st.cmp.active) this.press('ok');
      return;
    }
    if (i === null) return;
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
      if (!sp || i >= sp.opts.length) return;
      this.st.pick.cur = i;
    } else if (v === 'slotpick' && this.st.slot && i < CUSTOM_SLOTS.length) {
      this.st.slot.cur = i;
    } else {
      return;
    }
    this.press('ok');
  }
}
