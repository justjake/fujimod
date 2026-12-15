import type { CameraKey } from '../../../design/screen';
import { pickerStep } from '../../../design/picker';
import { padStep, padType, padValue, type PadKey } from '../../../design/numberpad';
import { CUSTOM_SLOTS, type CustomSlot } from '../types';
import {
  ASPECTS,
  CROP_GRID,
  FULL_CROP,
  adjusted,
  isCropItem,
  straightened,
  turned,
  withAspect,
  ANGLE_STEP,
  type Crop,
  type CropItem,
} from './crop';
import { GUIDES } from './guides';

/* ---- Constants & layout metrics -------------------------------------------------- */

/* The column's metrics; the screen's size is the editor's screen (screen.ts). */
export const RAIL = 52;
export const SCROLLER = 308;
export const CONTENT = SCROLLER - 12;
export const PICTURE_LEFT = RAIL + SCROLLER;
/** A compare split's place: a fraction of the picture from its left edge. */
export const SPLIT = 0.5;

/* ---- Tone curve math ------------------------------------------------------------- */

/** Curve knots, on the curve's 12-bit linear input. */
export const XS = [0, 64, 128, 256, 512, 1024, 1536, 2048, 3072, 4096];

/** Input position on the stops axis, 0..1: knot 1 is -6 EV, the white knot 0 EV. */
export function axis(x: number): number {
  if (x < 64) return Math.max(0, x / 64) / 7;
  return (Math.log2(x / 4096) + 7) / 7;
}
export const US = XS.map(axis);

export const encode = (l: number) => (l <= 0.0031308 ? 12.92 * l : 1.055 * l ** (1 / 2.4) - 0.055);
export const decode = (v: number) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);

/** Neutral identity knots (encoded sRGB values at each linear X). */
export const NEUTRAL_KNOTS = XS.map((x) => encode(x / 4096));
export const ZERO_TILT = XS.map(() => 0);

/** Where an output value sits on the graph: stops on both axes, so a neutral curve is a diagonal. */
export const disp = (y: number) => axis(decode(Math.max(0, y)) * 4096);
export function fromDisp(d: number): number {
  const c = Math.min(1, Math.max(0, d));
  const x = c < 1 / 7 ? c * 7 * 64 : 4096 * 2 ** (7 * c - 7);
  return encode(x / 4096);
}

export const ZONES = [
  'BLACK',
  'BLACKS',
  'SHADOWS',
  'SHADOWS',
  'MIDTONES',
  'MIDTONES',
  'HIGHLIGHTS',
  'HIGHLIGHTS',
  'WHITES',
  'WHITE',
];
export const KNOT_EV = [
  '',
  '−6 EV',
  '−5 EV',
  '−4 EV',
  '−3 EV',
  '−2 EV',
  '−1.6 EV',
  '−1 EV',
  '−0.4 EV',
  '0 EV',
];
export const BAND_NAMES = ['BLACKS', 'SHADOWS', 'MIDTONES', 'HIGHLIGHTS', 'WHITES'];

/* ---- Film simulation model ------------------------------------------------------- */

export type CurveChannel = 'all' | 'r' | 'g' | 'b';
export type RgbChannel = 'r' | 'g' | 'b';

export interface Primary {
  hue: number;
  sat: number;
}

export type Matrix = number[];

export interface Film {
  base: number;
  knots: number[];
  tilt: number[];
  channelKnots: Record<RgbChannel, number[]>;
  channelTilt: Record<RgbChannel, number[]>;
  saturation: number;
  hue: number;
  warmth: number;
  primaries: Primary[];
  matrix?: Matrix;
  chroma?: number[];
  edges: number[];
  bands: number[];
}

export interface BaseFilmSpec {
  name: string;
  shape: number[];
  saturation: number;
  hue?: number;
  warmth?: number;
  bands?: number[];
}

export const BASES: BaseFilmSpec[] = [
  {
    name: 'PROVIA',
    shape: [0, -0.01, -0.015, -0.012, 0, 0.012, 0.016, 0.012, 0.005, 0],
    saturation: 0,
  },
  {
    name: 'Velvia',
    shape: [0, -0.02, -0.035, -0.03, -0.005, 0.02, 0.028, 0.02, 0.008, 0],
    saturation: 30,
    bands: [20, 10, 0, -10, -30],
  },
  {
    name: 'ASTIA',
    shape: [0, -0.005, -0.01, -0.006, 0, 0.006, 0.008, 0.004, 0, 0],
    saturation: 10,
  },
  {
    name: 'CLASSIC CHR.',
    shape: [0, -0.02, -0.04, -0.035, -0.01, 0.005, 0.0, -0.008, -0.012, 0],
    saturation: -30,
    warmth: -15,
    bands: [-10, 0, 0, -10, -30],
  },
  {
    name: 'PRO Neg. Hi',
    shape: [0, -0.018, -0.025, -0.018, 0, 0.016, 0.02, 0.01, 0.002, 0],
    saturation: -5,
  },
  {
    name: 'PRO Neg. Std',
    shape: [0, 0.01, 0.01, 0.006, 0, -0.004, -0.008, -0.008, -0.004, 0],
    saturation: -12,
  },
  {
    name: 'MONOCHROME',
    shape: [0, -0.015, -0.022, -0.015, 0, 0.012, 0.018, 0.01, 0.004, 0],
    saturation: -100,
  },
  {
    name: 'ETERNA',
    shape: [0.03, 0.04, 0.035, 0.02, 0.005, -0.01, -0.02, -0.025, -0.02, 0],
    saturation: -35,
    bands: [-20, -10, 0, -10, -30],
  },
  {
    name: 'CLASSIC Neg.',
    shape: [0, -0.03, -0.05, -0.04, -0.01, 0.02, 0.025, 0.01, -0.01, 0],
    saturation: -15,
    hue: 4,
    warmth: 10,
  },
];

export const EDGES = [64, 120, 200, 230];

export function baseFilm(base: number): Film {
  const b = BASES[base] ?? BASES[0];
  return {
    base,
    knots: XS.map((x, i) => Math.min(1, Math.max(0, encode(x / 4096) + b.shape[i]))),
    tilt: [...ZERO_TILT],
    channelKnots: {
      r: [...NEUTRAL_KNOTS],
      g: [...NEUTRAL_KNOTS],
      b: [...NEUTRAL_KNOTS],
    },
    channelTilt: {
      r: [...ZERO_TILT],
      g: [...ZERO_TILT],
      b: [...ZERO_TILT],
    },
    saturation: b.saturation,
    hue: b.hue ?? 0,
    warmth: b.warmth ?? 0,
    primaries: [0, 1, 2].map(() => ({ hue: 0, sat: 0 })),
    edges: [...EDGES],
    bands: [...(b.bands ?? [0, 0, 0, 0, 0])],
  };
}

export function cloneFilm(f: Film): Film {
  return {
    ...f,
    knots: [...f.knots],
    tilt: [...f.tilt],
    channelKnots: {
      r: [...f.channelKnots.r],
      g: [...f.channelKnots.g],
      b: [...f.channelKnots.b],
    },
    channelTilt: {
      r: [...f.channelTilt.r],
      g: [...f.channelTilt.g],
      b: [...f.channelTilt.b],
    },
    primaries: f.primaries.map((p) => ({ ...p })),
    matrix: f.matrix ? [...f.matrix] : undefined,
    chroma: f.chroma ? [...f.chroma] : undefined,
    edges: [...f.edges],
    bands: [...f.bands],
  };
}

export function curveKnots(f: Film, ch: CurveChannel): number[] {
  return ch === 'all' ? f.knots : f.channelKnots[ch];
}

export function curveTilt(f: Film, ch: CurveChannel): number[] {
  return ch === 'all' ? f.tilt : f.channelTilt[ch];
}

export function setCurveData(f: Film, ch: CurveChannel, knots: number[], tilt: number[]): Film {
  if (ch === 'all') return { ...f, knots, tilt };
  return {
    ...f,
    channelKnots: { ...f.channelKnots, [ch]: knots },
    channelTilt: { ...f.channelTilt, [ch]: tilt },
  };
}

export function slopesOf(knots: number[], tilt: number[]): number[] {
  return knots.map((_, i) => {
    const a = Math.max(0, i - 1);
    const b = Math.min(9, i + 1);
    return (knots[b] - knots[a]) / (US[b] - US[a]) + tilt[i];
  });
}

export function handlesOf(knots: number[], tilt: number[]): [number, number][] {
  const m = slopesOf(knots, tilt);
  return knots.slice(0, 9).map((y, i) => {
    const du = US[i + 1] - US[i];
    return [y + (m[i] * du) / 3, knots[i + 1] - (m[i + 1] * du) / 3];
  });
}

export function curveEval(knots: number[], hs: [number, number][], u: number): number {
  let i = 0;
  while (i < 8 && u > US[i + 1]) i++;
  const t = Math.min(1, Math.max(0, (u - US[i]) / (US[i + 1] - US[i])));
  const [p1, p2] = hs[i];
  const s = 1 - t;
  return s * s * s * knots[i] + 3 * s * s * t * p1 + 3 * s * t * t * p2 + t * t * t * knots[i + 1];
}

export function primariesMatrix(ps: Primary[]): Matrix {
  const g = 1 / 3;
  const axisN = 1 / Math.sqrt(3);
  const columns = ps.map((p, c) => {
    const chroma = [0, 1, 2].map((k) => (k === c ? 1 : 0) - g);
    const a = (p.hue * Math.PI) / 180;
    const cos = Math.cos(a);
    const sin = Math.sin(a);
    const cross = [
      axisN * (chroma[2] - chroma[1]),
      axisN * (chroma[0] - chroma[2]),
      axisN * (chroma[1] - chroma[0]),
    ];
    const scale = 1 + p.sat / 100;
    return chroma.map((v, k) => (v * cos + cross[k] * sin) * scale);
  });
  const drift = [0, 1, 2].map((k) => columns.reduce((sum, col) => sum + col[k], 0) / 3);
  const m: Matrix = [];
  for (let row = 0; row < 3; row++)
    for (let col = 0; col < 3; col++) m.push(g + columns[col][row] - drift[row]);
  return m;
}

export const mixMatrix = (f: Film): Matrix => f.matrix ?? primariesMatrix(f.primaries);

export function fitPrimaries(m: Matrix): Primary[] {
  const n = 1 / Math.sqrt(3);
  return [0, 1, 2].map((c) => {
    const col = [m[c], m[3 + c], m[6 + c]];
    const mean = (col[0] + col[1] + col[2]) / 3;
    const v = col.map((x) => x - mean);
    const h = [0, 1, 2].map((k) => (k === c ? 1 : 0) - 1 / 3);
    const cross = [h[1] * v[2] - h[2] * v[1], h[2] * v[0] - h[0] * v[2], h[0] * v[1] - h[1] * v[0]];
    const hue =
      (Math.atan2(n * (cross[0] + cross[1] + cross[2]), h[0] * v[0] + h[1] * v[1] + h[2] * v[2]) *
        180) /
      Math.PI;
    const sat = (Math.hypot(v[0], v[1], v[2]) / Math.hypot(h[0], h[1], h[2]) - 1) * 100;
    return { hue: Math.round(hue), sat: Math.round(Math.max(-100, Math.min(100, sat))) };
  });
}

export function chromaMatrix(f: Film): number[] {
  if (f.chroma) return f.chroma;
  const s = 1 + f.saturation / 100;
  const a = (f.hue * Math.PI) / 180;
  const dx = -0.6;
  const dy = 0.8;
  const w = f.warmth / 100;
  const k00 = 1 + w * dx * dx;
  const k01 = w * dx * dy;
  const k11 = 1 + w * dy * dy;
  const c = Math.cos(a) * s;
  const sn = Math.sin(a) * s;
  return [c * k00 - sn * k01, c * k01 - sn * k11, sn * k00 + c * k01, sn * k01 + c * k11];
}

export function bandGains(f: Film): Float32Array {
  const band = new Float32Array(256);
  const centers = [0, ...f.edges, 255];
  for (let y = 0; y < 256; y++) {
    let i = 0;
    while (i < 4 && y > f.edges[i]) i++;
    const mid = (centers[i] + centers[i + 1]) / 2;
    const next = y < mid ? Math.max(0, i - 1) : Math.min(4, i + 1);
    const nextMid = (centers[next] + centers[next + 1]) / 2;
    const t =
      next === i ? 0 : Math.min(0.5, Math.abs(y - mid) / Math.max(1, Math.abs(nextMid - mid)));
    band[y] = 1 + ((1 - t) * f.bands[i] + t * f.bands[next]) / 100;
  }
  return band;
}

/* ---- Film catalog (stock + SD card films) ---------------------------------------- */

export interface FilmEntry {
  id: string;
  name: string;
  short: string;
  icon: string;
  stockIcon?: number;
  isCard: boolean;
  from?: string;
  author?: string;
  film: Film;
}

function makeLeicaX(): Film {
  const f = baseFilm(3);
  f.knots[0] += 0.035;
  f.knots[1] += 0.025;
  f.knots[3] -= 0.015;
  f.knots[7] += 0.022;
  f.channelKnots.r[6] += 0.018;
  f.channelKnots.r[7] += 0.022;
  f.channelKnots.b[2] += 0.015;
  f.channelKnots.b[7] -= 0.02;
  f.saturation = -22;
  f.warmth = 10;
  f.primaries = [
    { hue: 4, sat: -8 },
    { hue: -10, sat: -22 },
    { hue: 2, sat: 6 },
  ];
  f.bands = [-15, 0, 5, -10, -35];
  return f;
}

function makeAcros(): Film {
  const f = baseFilm(6);
  f.knots[0] = 0;
  f.knots[1] -= 0.012;
  f.knots[2] -= 0.024;
  f.knots[6] += 0.022;
  f.knots[7] += 0.028;
  f.saturation = -100;
  return f;
}

export function initialFilmCatalog(): FilmEntry[] {
  return [
    {
      id: 'provia',
      name: 'PROVIA/STANDARD',
      short: 'PROVIA',
      icon: 'provia',
      stockIcon: 0x1dc,
      isCard: false,
      film: baseFilm(0),
    },
    {
      id: 'velvia',
      name: 'Velvia/VIVID',
      short: 'Velvia',
      icon: 'velvia',
      stockIcon: 0x1dd,
      isCard: false,
      film: baseFilm(1),
    },
    {
      id: 'astia',
      name: 'ASTIA/SOFT',
      short: 'ASTIA',
      icon: 'astia',
      stockIcon: 0x1de,
      isCard: false,
      film: baseFilm(2),
    },
    {
      id: 'classic-chrome',
      name: 'CLASSIC CHROME',
      short: 'CLASSIC CHR.',
      icon: 'classic-chrome',
      stockIcon: 0x1e5,
      isCard: false,
      film: baseFilm(3),
    },
    {
      id: 'pro-neg-hi',
      name: 'PRO Neg. Hi',
      short: 'PRO Neg. Hi',
      icon: 'pro-neg-hi',
      stockIcon: 0x1df,
      isCard: false,
      film: baseFilm(4),
    },
    {
      id: 'pro-neg-std',
      name: 'PRO Neg. Std',
      short: 'PRO Neg. Std',
      icon: 'pro-neg-std',
      stockIcon: 0x1e0,
      isCard: false,
      film: baseFilm(5),
    },
    {
      id: 'mono',
      name: 'MONOCHROME',
      short: 'MONO',
      icon: 'mono',
      stockIcon: 0x1e1,
      isCard: false,
      film: baseFilm(6),
    },
    {
      id: 'leica-x',
      name: 'LEICA X',
      short: 'LEICA X',
      icon: 'leica-x',
      isCard: true,
      from: 'CLASSIC CHR.',
      film: makeLeicaX(),
    },
    {
      id: 'acros',
      name: 'ACROS',
      short: 'ACROS',
      icon: 'acros',
      isCard: true,
      from: 'MONOCHROME',
      film: makeAcros(),
    },
  ];
}

export const FILM_ICONS = [
  'provia',
  'velvia',
  'astia',
  'classic-chrome',
  'pro-neg-hi',
  'pro-neg-std',
  'eterna',
  'bleach-bypass',
  'classic-neg',
  'nostalgic-neg',
  'reala-ace',
  'neutral',
  'acros',
  'acros-ye',
  'acros-r',
  'acros-g',
  'mono',
  'mono-ye',
  'mono-r',
  'mono-g',
  'sepia',
  'leica-x',
  'custom',
  'text:',
];
export const ICON_COLUMNS = 6;
export const ICON_CELL = 60;
export const MONOGRAM_LIMIT = 4;

/* ---- Film tools & groups --------------------------------------------------------- */

export type FilmTool = 'curve' | 'chroma' | 'mix' | 'luma';
export const FILM_TOOLS: FilmTool[] = ['curve', 'chroma', 'mix', 'luma'];

export const FILM_TOOL_NAMES: Record<FilmTool, string> = {
  curve: 'TONE CURVE',
  chroma: 'CHROMA',
  mix: 'COLOR MIX',
  luma: 'LUMA SAT',
};

export const FILM_GROUPS: Record<FilmTool, (f: Film) => unknown> = {
  curve: (f) => [f.knots, f.tilt, f.channelKnots, f.channelTilt],
  chroma: (f) => [f.saturation, f.hue, f.warmth, f.chroma],
  mix: (f) => [f.primaries, f.matrix],
  luma: (f) => [f.bands, f.edges],
};

export const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

export function groupSource(f: Film, tool: FilmTool): number | undefined {
  const value = FILM_GROUPS[tool](f);
  if (same(FILM_GROUPS[tool](baseFilm(f.base)), value)) return f.base;
  const k = BASES.findIndex((_, i) => same(FILM_GROUPS[tool](baseFilm(i)), value));
  return k < 0 ? undefined : k;
}

/** AUTO UPDATE's choices, as the camera's on and off settings read. */
export const AUTO_UPDATE = ['OFF', 'ON'];
/** PROTECT's choices. */
export const PROTECT = ['OFF', 'ON'];
/** Where MOVE TO puts custom settings: a favorite slot or the library. */
export const PLACES = ['C1', 'C2', 'C3', 'C4', 'C5', 'C6', 'C7', 'LIBRARY'];

/** MOVE TO: the favorite slot the custom settings take, or none in the library. */
export function moveTo(s: UnifiedState, place: number): UnifiedState {
  return { ...s, slot: place < 7 ? PLACES[place] : '' };
}

/** The camera's SETTING CONTROL menu: its rows, and the choice each one offers. */
export const SETTING_CONTROL = [
  'GRAIN EFFECT',
  'COLOR CHROME',
  'HALATION',
  'CLARITY',
  'SMOOTH SKIN EFFECT',
  'LIGHT LEAKS',
  'D RANGE PRIORITY',
  'FILM BORDERS',
  'NEGATIVE',
  'DATE STAMP',
];
export const SETTING_CONTROL_CHOICES = ['GLOBAL', 'FROM CUSTOM SETTING'];

/** SETTING CONTROL: whether custom settings carry a row's setting or never touch it. */
export function setControl(s: UnifiedState, row: number, choice: number): UnifiedState {
  const settingControl = [...s.settingControl];
  settingControl[row] = choice;
  return { ...s, settingControl };
}

/** RESET: the saved values and film again. */
export function resetRecipe(s: UnifiedState): UnifiedState {
  const entry = s.films.find((f) => f.id === s.savedFilmId) ?? activeFilmEntry(s);
  return {
    ...s,
    recipe: { ...s.savedRecipe },
    filmId: entry.id,
    film: cloneFilm(entry.film),
    inside: false,
    bend: false,
  };
}

export function setAutoUpdate(s: UnifiedState, of: 'recipe' | 'film', on: boolean): UnifiedState {
  return of === 'recipe' ? { ...s, recipeAutoUpdate: on } : { ...s, filmAutoUpdate: on };
}

/** The names in a tool's list of sources: CUSTOM first while the tool is edited (it keeps
 * what is there), then each film. */
export function copySources(f: Film, tool: FilmTool): string[] {
  const films = BASES.map((b) => b.name);
  return groupSource(f, tool) === undefined ? ['CUSTOM', ...films] : films;
}

/** The film after choosing row `at` of a tool's list of sources. */
export function copyChoice(f: Film, tool: FilmTool, at: number): Film {
  if (groupSource(f, tool) !== undefined) return copyGroup(f, tool, at);
  return at === 0 ? f : copyGroup(f, tool, at - 1);
}

export function copyGroup(f: Film, tool: FilmTool, k: number): Film {
  const b = baseFilm(k);
  switch (tool) {
    case 'curve':
      return {
        ...f,
        knots: b.knots,
        tilt: b.tilt,
        channelKnots: b.channelKnots,
        channelTilt: b.channelTilt,
      };
    case 'chroma':
      return { ...f, saturation: b.saturation, hue: b.hue, warmth: b.warmth, chroma: undefined };
    case 'mix':
      return { ...f, primaries: b.primaries, matrix: undefined };
    case 'luma':
      return { ...f, bands: b.bands, edges: b.edges };
  }
}

export interface Scale {
  name: string;
  get: (f: Film) => number;
  put: (f: Film, v: number) => Film;
  min: number;
  max: number;
  step: number;
  track: string;
}

const gradient = (...stops: string[]) => `linear-gradient(to right, ${stops.join(', ')})`;
const GRAY = '#8e8e93';

export const CHROMA_SCALES: Scale[] = [
  {
    name: 'SATURATION',
    get: (f) => f.saturation,
    put: (f, v) => ({ ...f, saturation: v, chroma: undefined }),
    min: -100,
    max: 100,
    step: 5,
    track: gradient(GRAY, '#ff9500'),
  },
  {
    name: 'HUE',
    get: (f) => f.hue,
    put: (f, v) => ({ ...f, hue: v, chroma: undefined }),
    min: -180,
    max: 180,
    step: 1,
    track: gradient(
      '#00c7be',
      '#0a84ff',
      '#bf5af2',
      '#ff375f',
      '#ff9f0a',
      '#ffd60a',
      '#30d158',
      '#00c7be',
    ),
  },
  {
    name: 'WARM/COOL',
    get: (f) => f.warmth,
    put: (f, v) => ({ ...f, warmth: v, chroma: undefined }),
    min: -100,
    max: 100,
    step: 5,
    track: gradient('#0a84ff', GRAY, '#ff9f0a'),
  },
];

export const MIX = [
  {
    name: 'REDS',
    color: '#ff3b30',
    linear: [0.75, 0.06, 0.04],
    hue: gradient('#ff2d78', '#ff3b30', '#ff9500'),
  },
  {
    name: 'GREENS',
    color: '#34c759',
    linear: [0.08, 0.5, 0.1],
    hue: gradient('#b5d334', '#34c759', '#00c7be'),
  },
  {
    name: 'BLUES',
    color: '#0a64ff',
    linear: [0.04, 0.1, 0.7],
    hue: gradient('#32ade6', '#0a64ff', '#a35bff'),
  },
];

export const mixScales = (p: number): Scale[] => [
  {
    name: 'HUE',
    get: (f) => f.primaries[p].hue,
    put: (f, v) => ({
      ...f,
      matrix: undefined,
      primaries: f.primaries.map((q, i) => (i === p ? { ...q, hue: v } : q)),
    }),
    min: -180,
    max: 180,
    step: 2,
    track: MIX[p].hue,
  },
  {
    name: 'SATURATION',
    get: (f) => f.primaries[p].sat,
    put: (f, v) => ({
      ...f,
      matrix: undefined,
      primaries: f.primaries.map((q, i) => (i === p ? { ...q, sat: v } : q)),
    }),
    min: -100,
    max: 100,
    step: 5,
    track: gradient(GRAY, MIX[p].color),
  },
];

export const MATRIX_SIZE = { mix: 3, chroma: 2 } as const;
export const matrixCells = (f: Film, tool: 'mix' | 'chroma'): number[] =>
  tool === 'mix' ? mixMatrix(f) : chromaMatrix(f);
export const fixedCell = (tool: 'mix' | 'chroma', cell: number) => tool === 'mix' && cell % 4 === 0;

export function putMatrixCell(f: Film, tool: 'mix' | 'chroma', cell: number, v: number): Film {
  const m = [...matrixCells(f, tool)];
  m[cell] = Math.round(v * 100) / 100;
  if (tool === 'chroma') {
    const hue = Math.round((Math.atan2(m[2], m[0]) * 180) / Math.PI);
    const saturation = Math.round((Math.hypot(m[0], m[2]) - 1) * 100);
    return { ...f, chroma: m, hue, saturation: Math.max(-100, Math.min(100, saturation)) };
  }
  const row = Math.floor(cell / 3) * 3;
  const diag = row + row / 3;
  m[diag] =
    Math.round(
      (1 - m.slice(row, row + 3).reduce((sum, x, k) => (row + k === diag ? sum : sum + x), 0)) *
        100,
    ) / 100;
  return { ...f, matrix: m, primaries: fitPrimaries(m) };
}

/* ---- Recipe settings (Light, Color, Detail, Effects) ----------------------------- */

export type Step = number | string;
export const LEVELS: Step[] = [-2, -1, 0, 1, 2];
export const CLARITY_STEPS: Step[] = [-5, -4, -3, -2, -1, 0, 1, 2, 3, 4, 5];
export const NR_LEVELS: Step[] = ['OFF', 'SNR', 'CNR', 'LNR', -2, -1, 0, 1, 2];

export const STEP_NAMES: Record<string, string> = {
  OFF: 'NR OFF',
  SNR: 'SPECKLE NR ONLY',
  CNR: 'COLOR NR LOW',
  LNR: 'LUMA NR OFF',
};

export const fmtStep = (n: Step) =>
  typeof n === 'string' ? n : n > 0 ? `+${n}` : n < 0 ? `\u2212${-n}` : '0';

export interface ChoiceOption {
  name: string;
  icon?: number;
}

export type RowIcon = { stock: number } | { mod: string } | { word: string; badge?: string };

export type SettingGroupId = 'light' | 'color' | 'detail' | 'effects';

export interface SliderSetting {
  kind: 'slider';
  id: string;
  group: SettingGroupId;
  name: string;
  icon: RowIcon;
  continues?: boolean;
  /** Only for a shot opened from playback: a setting of its development,
   * not of a custom setting. */
  frameOnly?: boolean;
  /** A labeled stop every this many steps, on a slider or a dial; the
   * steps between are small detents. */
  labelEvery?: number;
  steps: Step[];
}

export interface ChoiceSetting {
  kind: 'choice';
  id: string;
  group: SettingGroupId;
  name: string;
  icon: RowIcon;
  continues?: boolean;
  frameOnly?: boolean;
  choices: ChoiceOption[];
}

export type RecipeSetting = SliderSetting | ChoiceSetting;

const WB_CHOICES: ChoiceOption[] = [
  { name: 'AUTO', icon: 0x1d2 },
  { name: 'CUSTOM 1', icon: 0x1d3 },
  { name: 'COLOR TEMPERATURE', icon: 0x1d4 },
  { name: 'FINE', icon: 0x1d5 },
  { name: 'SHADE', icon: 0x1d6 },
  { name: 'FLUORESCENT LIGHT-1', icon: 0x1d7 },
  { name: 'FLUORESCENT LIGHT-2', icon: 0x1d8 },
  { name: 'FLUORESCENT LIGHT-3', icon: 0x1d9 },
  { name: 'INCANDESCENT LIGHT', icon: 0x1da },
  { name: 'UNDERWATER', icon: 0x1db },
];

const DR_CHOICES: ChoiceOption[] = [
  { name: 'AUTO', icon: 0x575 },
  { name: 'DR100', icon: 0x572 },
  { name: 'DR200', icon: 0x573 },
  { name: 'DR400', icon: 0x574 },
];

const PRIORITY_CHOICES: ChoiceOption[] = [
  { name: 'OFF' },
  { name: 'WEAK' },
  { name: 'STRONG' },
  { name: 'AUTO' },
];
const EFFECT_CHOICES: ChoiceOption[] = [{ name: 'OFF' }, { name: 'WEAK' }, { name: 'STRONG' }];
const GRAIN_SIZE_CHOICES: ChoiceOption[] = [{ name: 'SMALL' }, { name: 'LARGE' }];
const BORDER_CHOICES: ChoiceOption[] = [{ name: 'OFF' }, { name: 'THIN' }, { name: 'CLASSIC' }];
const ON_OFF_CHOICES: ChoiceOption[] = [{ name: 'OFF' }, { name: 'ON' }];

/** EXPOSURE: RAW CONVERSION's push/pull processing, in thirds of a stop. */
export const EXPOSURE_STEPS: Step[] = [
  '−1',
  '−⅔',
  '−⅓',
  0,
  '+⅓',
  '+⅔',
  '+1',
  '+1⅓',
  '+1⅔',
  '+2',
  '+2⅓',
  '+2⅔',
  '+3',
];

export const RECIPE_SETTINGS: RecipeSetting[] = [
  // LIGHT
  {
    kind: 'slider',
    id: 'exposure',
    group: 'light',
    name: 'EXPOSURE',
    icon: { word: 'EV' },
    frameOnly: true,
    /* Whole stops labeled, thirds between, as the camera's scale. */
    labelEvery: 3,
    steps: EXPOSURE_STEPS,
  },
  {
    kind: 'choice',
    id: 'dr',
    group: 'light',
    name: 'DYNAMIC RANGE',
    icon: { stock: 0x5f1 },
    choices: DR_CHOICES,
  },
  {
    kind: 'choice',
    id: 'priority',
    group: 'light',
    name: 'D RANGE PRIORITY',
    icon: { mod: 'd_range_priority' },
    choices: PRIORITY_CHOICES,
  },
  {
    kind: 'slider',
    id: 'highlight',
    group: 'light',
    name: 'HIGHLIGHT TONE',
    icon: { stock: 0x5f6 },
    steps: LEVELS,
  },
  {
    kind: 'slider',
    id: 'shadow',
    group: 'light',
    name: 'SHADOW TONE',
    icon: { stock: 0x607 },
    steps: LEVELS,
  },
  // COLOR
  {
    kind: 'choice',
    id: 'wb',
    group: 'color',
    name: 'WHITE BALANCE',
    icon: { stock: 0x609 },
    choices: WB_CHOICES,
  },
  {
    kind: 'slider',
    id: 'color',
    group: 'color',
    name: 'COLOR',
    icon: { stock: 0x5f0 },
    steps: LEVELS,
  },
  {
    kind: 'choice',
    id: 'chrome',
    group: 'color',
    name: 'COLOR CHROME EFFECT',
    icon: { mod: 'color_chrome' },
    choices: EFFECT_CHOICES,
  },
  {
    kind: 'choice',
    id: 'fxblue',
    group: 'color',
    name: 'COLOR CHROME FX BLUE',
    icon: { mod: 'color_chrome_blue' },
    choices: EFFECT_CHOICES,
  },
  // DETAIL
  {
    kind: 'slider',
    id: 'sharp',
    group: 'detail',
    name: 'SHARPNESS',
    icon: { stock: 0x605 },
    steps: LEVELS,
  },
  {
    kind: 'slider',
    id: 'clarity',
    group: 'detail',
    name: 'CLARITY',
    icon: { mod: 'clarity' },
    steps: CLARITY_STEPS,
  },
  {
    kind: 'slider',
    id: 'nr',
    group: 'detail',
    name: 'NOISE REDUCTION',
    icon: { stock: 0x603 },
    steps: NR_LEVELS,
  },
  // EFFECTS
  {
    kind: 'choice',
    id: 'grain',
    group: 'effects',
    name: 'GRAIN EFFECT',
    icon: { mod: 'film_grain' },
    choices: EFFECT_CHOICES,
  },
  {
    kind: 'choice',
    id: 'grainSize',
    group: 'effects',
    name: 'GRAIN SIZE',
    icon: { mod: 'film_grain' },
    continues: true,
    choices: GRAIN_SIZE_CHOICES,
  },
  {
    kind: 'choice',
    id: 'halation',
    group: 'effects',
    name: 'HALATION',
    icon: { mod: 'halation' },
    choices: EFFECT_CHOICES,
  },
  {
    kind: 'choice',
    id: 'mist',
    group: 'effects',
    name: 'MIST FILTER',
    icon: { word: 'Mist' },
    choices: EFFECT_CHOICES,
  },
  {
    kind: 'choice',
    id: 'leaks',
    group: 'effects',
    name: 'LIGHT LEAKS',
    icon: { mod: 'light_leaks' },
    choices: EFFECT_CHOICES,
  },
  {
    kind: 'choice',
    id: 'borders',
    group: 'effects',
    name: 'FILM BORDERS',
    icon: { mod: 'borders' },
    choices: BORDER_CHOICES,
  },
  {
    kind: 'choice',
    id: 'dateStamp',
    group: 'effects',
    name: 'DATE STAMP',
    icon: { mod: 'date_stamp' },
    choices: ON_OFF_CHOICES,
  },
];

export const SETTING_GROUPS: SettingGroupId[] = ['light', 'color', 'detail', 'effects'];
export const SETTING_GROUP_TITLES: Record<SettingGroupId, string> = {
  light: 'LIGHT',
  color: 'COLOR',
  detail: 'DETAIL',
  effects: 'EFFECTS',
};

/** A section's settings; a shot's own only when one is open. */
export const settingsIn = (group: SettingGroupId, frame: boolean) =>
  RECIPE_SETTINGS.filter((s) => s.group === group && (frame || !s.frameOnly));

/** Groups rows that share an icon (e.g. Grain Effect + Grain Size) within each section. */
export function rowsByIcon(group: SettingGroupId, frame: boolean): RecipeSetting[][] {
  /* The same arrays every time, so a list keyed by them keeps its rows. */
  const key = `${group}:${frame}`;
  let rows = ROWS_BY_ICON.get(key);
  if (!rows) {
    rows = settingsIn(group, frame).reduce<RecipeSetting[][]>((acc, setting) => {
      if (setting.continues && acc.length) acc[acc.length - 1].push(setting);
      else acc.push([setting]);
      return acc;
    }, []);
    ROWS_BY_ICON.set(key, rows);
  }
  return rows;
}
const ROWS_BY_ICON = new Map<string, RecipeSetting[][]>();

export const ICON_WORDS: Record<string, string> = {
  [0x5f3]: 'Film',
  [0x609]: 'WB',
  [0x5f1]: 'DR',
  [0x5f6]: 'H',
  [0x607]: 'S',
  [0x5f0]: 'Color',
  [0x605]: 'Sharp',
  [0x603]: 'NR',
  d_range_priority: 'D-Pri',
  clarity: 'Clarity',
  film_grain: 'Grain',
  color_chrome: 'CCR',
  color_chrome_blue: 'CCB',
};

export type RecipeValues = Record<string, number> & { shiftR: number; shiftB: number };

const at = (steps: Step[], value: Step) => steps.indexOf(value);

export const NEUTRAL_RECIPE: RecipeValues = {
  dr: 1,
  priority: 0,
  highlight: at(LEVELS, 0),
  shadow: at(LEVELS, 0),
  wb: 0,
  color: at(LEVELS, 0),
  chrome: 0,
  fxblue: 0,
  sharp: at(LEVELS, 0),
  clarity: at(CLARITY_STEPS, 0),
  nr: at(NR_LEVELS, 0),
  grain: 0,
  grainSize: 0,
  halation: 0,
  mist: 0,
  leaks: 0,
  borders: 0,
  dateStamp: 0,
  shiftR: 0,
  shiftB: 0,
};

export const BASE_RECIPE: RecipeValues = {
  dr: 0,
  priority: 0,
  highlight: at(LEVELS, -1),
  shadow: at(LEVELS, 1),
  wb: 0,
  color: at(LEVELS, 1),
  chrome: 1,
  fxblue: 0,
  sharp: at(LEVELS, -1),
  clarity: at(CLARITY_STEPS, 0),
  nr: at(NR_LEVELS, -2),
  grain: 1,
  grainSize: 0,
  halation: 0,
  mist: 0,
  leaks: 0,
  borders: 0,
  dateStamp: 0,
  shiftR: 2,
  shiftB: -3,
};

export function settingValueName(setting: RecipeSetting, recipe: RecipeValues): string {
  const idx = recipe[setting.id] ?? 0;
  if (setting.kind === 'choice') return setting.choices[idx]?.name ?? '';
  const step = setting.steps[idx];
  return STEP_NAMES[String(step)] ?? fmtStep(step);
}

/* ---- RAW conversion -------------------------------------------------------------- */

export interface EditVersion {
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
}

export interface RawFrame {
  name: string;
  info: string;
  src?: string;
  photoNo?: number;
  picked?: boolean;
  zoom?: number;
  x?: number;
  y?: number;
  filmId?: string;
  recipeName?: string;
  slot?: string;
  recipe?: RecipeValues;
  versions?: EditVersion[];
  activeVersion?: number;
  /** Its variants changed in this editor session, to be saved on leaving. */
  edited?: boolean;
}

export const RAWS: RawFrame[] = [
  { name: 'DSCF0412.RAF', zoom: 1.8, x: 0.62, y: 0.42, info: 'f/2.8 · 1/500 · ISO 200' },
  { name: 'DSCF0413.RAF', zoom: 2.2, x: 0.18, y: 0.5, info: 'f/4 · 1/250 · ISO 400' },
  { name: 'DSCF0415.RAF', zoom: 1.5, x: 0.4, y: 0.2, info: 'f/5.6 · 1/1000 · ISO 200' },
];

export const RAW_OPTIONS = [
  {
    key: 'push',
    name: 'PUSH/PULL PROCESSING',
    short: 'PUSH/PULL',
    values: [
      '−1 EV',
      '−2/3 EV',
      '−1/3 EV',
      '0',
      '+1/3 EV',
      '+2/3 EV',
      '+1 EV',
      '+1 1/3 EV',
      '+1 2/3 EV',
      '+2 EV',
      '+2 1/3 EV',
      '+2 2/3 EV',
      '+3 EV',
    ],
    start: 3,
  },
  {
    key: 'space',
    name: 'COLOR SPACE',
    short: 'COLOR SPACE',
    values: ['sRGB', 'Adobe RGB'],
    start: 0,
  },
  {
    key: 'filetype',
    name: 'FILE TYPE',
    short: 'FILE TYPE',
    values: ['JPEG', 'HEIF', 'TIFF 8BIT', 'TIFF 16BIT'],
    start: 0,
  },
  {
    key: 'size',
    name: 'IMAGE SIZE',
    short: 'IMAGE SIZE',
    values: ['L 3:2', 'M 3:2', 'S 3:2'],
    start: 0,
  },
  { key: 'quality', name: 'IMAGE QUALITY', short: 'QUALITY', values: ['FINE', 'NORMAL'], start: 0 },
  { key: 'lmo', name: 'LENS MODULATION OPTIMIZER', short: 'LMO', values: ['ON', 'OFF'], start: 0 },
] as const;

export const RAW_DEFAULT: number[] = RAW_OPTIONS.map((o) => o.start);

/* ---- Saved recipes on SD card ---------------------------------------------------- */

export interface SavedRecipe {
  slot: string;
  name: string;
  author: string;
  filmId: string;
  recipe: RecipeValues;
}

export const CARD_RECIPES: SavedRecipe[] = [
  {
    slot: 'C1',
    name: 'KODAK GOLD 200',
    author: 'FujiXWeekly',
    filmId: 'classic-chrome',
    recipe: { ...BASE_RECIPE },
  },
  {
    slot: 'C2',
    name: 'LEICA STREET',
    author: 'Community',
    filmId: 'leica-x',
    recipe: {
      ...BASE_RECIPE,
      shiftR: 1,
      shiftB: -1,
      highlight: at(LEVELS, 0),
      shadow: at(LEVELS, 2),
      grain: 1,
      halation: 1,
    },
  },
  {
    slot: 'C3',
    name: 'TRI-X 400',
    author: 'FujiXWeekly',
    filmId: 'acros',
    recipe: {
      ...BASE_RECIPE,
      highlight: at(LEVELS, 1),
      shadow: at(LEVELS, 2),
      grain: 2,
      grainSize: 1,
      shiftR: 0,
      shiftB: 0,
    },
  },
];

/* ---- Sections & unified focus model ---------------------------------------------- */

export type TopSection =
  | 'raw'
  | 'crop'
  | 'recipe'
  | 'film'
  | 'light'
  | 'color'
  | 'detail'
  | 'effects';
export type RailId = TopSection | FilmTool;

/** A recipe's file rows. */
export type RecipeItem =
  | number // A layer's position in the stack.
  | 'combined'
  | 'stack'
  | 'quick'
  | 'name'
  | 'author'
  | 'auto'
  | 'move'
  | 'protect'
  | 'control'
  | 'save'
  | 'saveas'
  | 'reset'
  | 'open'
  | 'share'
  | FrameRecipeItem;
/** CUSTOM SETTINGS for a shot opened from playback: a row for each custom
 * setting, which shows it on the picture while focused and asks before
 * applying it, then SAVE TO C…, COPY FROM FRAME… and COPY FROM the frame
 * copied last. */
export type FrameRecipeItem = CustomSlot | 'saveto' | 'copyframe' | 'copylast';
export const isCustomSlot = (item: unknown): item is CustomSlot =>
  (CUSTOM_SLOTS as readonly unknown[]).includes(item);
/** A film's file rows. */
export type FilmFileItem = 'name' | 'author' | 'auto' | 'update' | 'saveas' | 'reset' | 'share';
export type RawItem =
  | 'version'
  | 'strip'
  | 'reflect'
  | 'create'
  | 'createAll'
  | 'createPicked'
  | 'newVersion'
  | CropItem
  | number;

/* Grids of menu rows, as they are laid out: LEFT and RIGHT move along a row, UP and DOWN
   between rows, and only OK changes anything. */
export const RECIPE_GRID: RecipeItem[][] = [
  ['name'],
  ['author', 'auto'],
  ['move', 'protect'],
  ['control'],
  ['save', 'saveas'],
  ['reset', 'open'],
  ['share'],
];
const frameRecipeGrid = (s: UnifiedState): RecipeItem[][] => [
  ...CUSTOM_SLOTS.map((slot) => [slot]),
  ['saveto'],
  ['copyframe'],
  ...(s.frame?.copied || s.copiedFrom !== undefined ? [['copylast' as const]] : []),
];
/** CUSTOM SETTINGS' rows: a frame's, or a custom setting's file. */
const recipeGridOf = (s: UnifiedState): RecipeItem[][] =>
  s.frame || s.versioned
    ? frameRecipeGrid(s)
    : (s.layerRows?.map(({ item }) => [item]) ?? RECIPE_GRID);
export const FILM_GRID: FilmFileItem[][] = [
  ['name'],
  ['author', 'auto'],
  ['update', 'saveas'],
  ['reset', 'share'],
];
export const STOCK_FILM_GRID: FilmFileItem[][] = [
  ['saveas', 'share'],
  ['auto', 'reset'],
];
export function filmGridFor(s: UnifiedState): FilmFileItem[][] {
  return activeFilmEntry(s).isCard ? FILM_GRID : STOCK_FILM_GRID;
}
export const RAW_GRID: RawItem[][] = [['strip'], [0, 1], [2, 3], [4, 5], ['reflect', 'create']];
export function rawGridFor(s: UnifiedState): RawItem[][] {
  const raws = stateRaws(s);
  const base: RawItem[][] = s.versioned
    ? raws.length > 1
      ? [['version'], ['strip'], [0, 1], [2, 3], [4, 5], ['reflect', 'newVersion']]
      : [['version'], [0, 1], [2, 3], [4, 5], ['reflect', 'newVersion']]
    : RAW_GRID;
  if (raws.length <= 1) return base;
  const pickedCount = raws.filter((r) => r.picked).length;
  if (pickedCount > 0 && pickedCount < raws.length) {
    return [...base, ['createPicked', 'createAll']];
  }
  return [...base, ['createAll']];
}
/** THIS FRAME AND VARIANTS, for a shot opened from playback: the frame, its
 * variants with + NEW VARIANT, REVERT TO AS SHOT, then how its JPEGs are
 * written. */
export const FRAME_GRID: RawItem[][] = [['strip'], ['version'], ['reflect'], [2, 3], [4, 1], [5]];

/** EXPOSURE's step for no push or pull. */
export const EXPOSURE_ZERO = EXPOSURE_STEPS.indexOf(0);

/** A frame's versions and the look being edited, as they stood before a
 * change. */
export interface EditSnapshot {
  versions: EditVersion[];
  activeVersion: number;
  filmId: string;
  film: Film;
  recipeName: string;
  slot: string;
  recipe: RecipeValues;
  filmOnly: boolean;
  shotCrop?: Crop;
}

export interface EditHistory {
  undo: EditSnapshot[];
  redo: EditSnapshot[];
}

export function snapshotOf(s: UnifiedState): EditSnapshot {
  return {
    versions: s.versions ?? [],
    activeVersion: s.activeVersion ?? 0,
    filmId: s.filmId,
    film: s.film,
    recipeName: s.recipeName,
    slot: s.slot,
    recipe: s.recipe,
    filmOnly: s.filmOnly,
    shotCrop: s.shotCrop,
  };
}

function restore(s: UnifiedState, snap: EditSnapshot, history: EditHistory): UnifiedState {
  return {
    ...s,
    ...snap,
    film: cloneFilm(snap.film),
    recipe: { ...snap.recipe },
    history,
    versionDirty: true,
    rawFrames: s.rawFrames?.map((f, i) =>
      i === s.crop - 1
        ? { ...f, versions: snap.versions, activeVersion: snap.activeVersion, edited: true }
        : f,
    ),
  };
}

export function undoEdit(s: UnifiedState): UnifiedState {
  const h = s.history;
  const last = h?.undo[h.undo.length - 1];
  if (!h || !last) return s;
  return restore(s, last, { undo: h.undo.slice(0, -1), redo: [...h.redo, snapshotOf(s)] });
}

export function redoEdit(s: UnifiedState): UnifiedState {
  const h = s.history;
  const next = h?.redo[h.redo.length - 1];
  if (!h || !next) return s;
  return restore(s, next, { undo: [...h.undo, snapshotOf(s)], redo: h.redo.slice(0, -1) });
}

/** OK on the frame's row: the edit's actions. */
export type FrameAction =
  | { id: 'undo' | 'redo' | 'as-shot' | 'group' }
  | { id: 'from'; version: number };

export interface FrameActionRow {
  action: FrameAction;
  label: string;
  /** At the row's right: how many frames the action reaches. */
  detail?: string;
  dim: boolean;
}

export function frameActions(s: UnifiedState): FrameActionRow[] {
  const at = s.activeVersion ?? 0;
  const group = s.groupFrames?.length ?? 0;
  const rows: FrameActionRow[] = [
    { action: { id: 'undo' }, label: 'UNDO', dim: !s.history?.undo.length },
    { action: { id: 'redo' }, label: 'REDO', dim: !s.history?.redo.length },
    { action: { id: 'as-shot' }, label: 'BACK TO AS SHOT', dim: at === 0 },
    {
      action: { id: 'group' },
      label: 'COPY EDIT TO GROUP',
      detail: group ? `${group} FRAME${group === 1 ? '' : 'S'}` : undefined,
      dim: !group,
    },
  ];
  (s.versions ?? []).forEach((v, i) => {
    if (i > 0)
      rows.push({
        action: { id: 'from', version: i },
        label: `EDIT FROM ${v.label}`,
        dim: i === at,
      });
  });
  return rows;
}

/** The frame's actions, the focus on the first that has something to do;
 * with nothing to do, none has it. */
export function openFrameActions(s: UnifiedState): UnifiedState {
  return {
    ...s,
    picker: { kind: 'frame-actions', at: frameActions(s).findIndex((r) => !r.dim) },
  };
}

/** EDIT FROM: the version being edited takes another version's look. */
function editFrom(s: UnifiedState, index: number): UnifiedState {
  const v = s.versions?.[index];
  if (!v || index === (s.activeVersion ?? 0)) return s;
  return {
    ...s,
    filmId: v.filmId,
    film: cloneFilm(v.film),
    recipeName: v.recipeName,
    slot: v.slot,
    recipe: { ...v.recipe },
    filmOnly: v.filmOnly,
    shotCrop: v.crop ?? FULL_CROP,
  };
}

export function runFrameAction(s: UnifiedState, row: FrameActionRow | undefined): UnifiedState {
  const done = { ...s, picker: null };
  if (!row || row.dim) return done;
  const a = row.action;
  if (a.id === 'undo') return undoEdit(done);
  if (a.id === 'redo') return redoEdit(done);
  if (a.id === 'as-shot') return revertToAsShot(done);
  if (a.id === 'group') return { ...done, copyToGroup: true };
  if (a.id === 'from') return editFrom(done, a.version);
  return done;
}

/** REVERT TO AS SHOT: the version being edited takes the shot's look as
 * taken, with no push or pull and no crop. AS SHOT itself stays as it is. */
export function revertToAsShot(s: UnifiedState): UnifiedState {
  const asShot = s.versions?.[0];
  if (!asShot || (s.activeVersion ?? 0) === 0) return s;
  return {
    ...s,
    filmId: asShot.filmId,
    film: cloneFilm(asShot.film),
    recipeName: asShot.recipeName,
    slot: asShot.slot,
    recipe: { ...asShot.recipe, exposure: EXPOSURE_ZERO },
    filmOnly: false,
    shotCrop: FULL_CROP,
  };
}

/** The grid a RAW row is in. */
const rawGridOf = (s: UnifiedState, item: RawItem): RawItem[][] =>
  isCropItem(item) ? CROP_GRID : s.frame ? FRAME_GRID : rawGridFor(s);

export type FocusTarget =
  | { kind: 'rail'; id: RailId }
  | { kind: 'raw'; item: RawItem }
  | { kind: 'recipe'; item: RecipeItem }
  | { kind: 'header'; section: TopSection }
  | { kind: 'film-tiles' }
  | { kind: 'film-action'; action: FilmFileItem }
  | { kind: 'film-tool-header'; tool: FilmTool }
  | { kind: 'film-curve' }
  | { kind: 'film-chroma'; row: 0 | 1 | 2 | 3 }
  | { kind: 'film-mix'; row: 'chips' | 0 | 1 | 'numbers' }
  | { kind: 'film-luma' }
  | { kind: 'setting'; id: string };

export type PickerState =
  | { kind: 'copy'; tool: FilmTool; at: number }
  | { kind: 'open-recipe'; at: number }
  | { kind: 'save-to'; at: number }
  | { kind: 'copy-frame'; at: number }
  | { kind: 'frame-actions'; at: number }
  | { kind: 'compare'; at: number }
  | { kind: 'setting-list'; settingId: string; at: number }
  | { kind: 'raw-option'; index: number; at: number }
  | { kind: 'auto-update'; of: 'recipe' | 'film'; at: number }
  | { kind: 'protect'; at: number }
  | { kind: 'move'; at: number }
  | { kind: 'control'; row: number; at: number };

export type TypingTarget =
  | 'recipe-name'
  | 'recipe-author'
  | 'recipe-saveas'
  | 'film-name'
  | 'film-author'
  | 'film-saveas';

export interface Typing {
  text: string;
  cursor: number;
  focus: number;
  shift: 'off' | 'once' | 'locked';
  digits: boolean;
  target: TypingTarget;
  /** When saving a new film from the film-switch prompt, switch to this film id after saving. */
  switchAfterId?: string;
}

export interface Pad {
  tool: 'chroma' | 'mix';
  cell?: number;
  scaleIndex?: number;
  text: string;
  fresh: boolean;
  at: number;
}

export interface FilmSwitchModalState {
  targetFilmId: string;
  focus: number;
}

/** The frame RAW CONVERSION opened the editor on: its file, its exposure,
 * and its picture. The editor has no frame strip of its own then. */
export interface OpenedFrame {
  name: string;
  info: string;
  photo: string;
  /** The frame COPY FROM FRAME copied last, which COPY FROM copies again. */
  copied?: string;
}

/** A frame on the SD card that COPY FROM FRAME can copy the look of. */
export interface CopySource {
  /** Its file number, like "100-0412". */
  name: string;
  recipeName: string;
  filmId: string;
  film: Film;
  recipe: RecipeValues;
}

export interface UnifiedState {
  /** The layered sidebar and its navigation share the same ordered rows. */
  layerRows?: { item: RecipeItem; label: string }[];
  /** Set when playback opened the editor on a frame. */
  frame?: OpenedFrame;
  /** Every frame on the SD card, for COPY FROM FRAME. */
  copySources?: CopySource[];
  /** The copySources index COPY FROM FRAME copied last. */
  copiedFrom?: number;
  /** Set when the look was saved into a custom setting; the host takes it. */
  savedSlot?: CustomSlot;
  /** The other frames of the opened frame's group, for COPY EDIT TO GROUP. */
  groupFrames?: RawFrame[];
  /** Set when COPY EDIT TO GROUP was chosen; the host takes it. */
  copyToGroup?: boolean;
  /** The frame's changes in this editor, for UNDO and REDO. */
  history?: EditHistory;
  /** The crop of the version being edited; CROP shows while it is set. */
  shotCrop?: Crop;
  /** CROP's framing guideline, as an index of GUIDES; the editor's, not a
   * version's. */
  cropGuide?: number;
  /** POSITION or SIZE has the whole frame, adjusting the crop: the pad
   * moves it, or resizes it. */
  cropAdjust?: 'move' | 'size';
  mode: 'live' | 'raw';
  /** Active RAW frame (1..stateRaws(s).length) when mode === 'raw'. */
  crop: number;
  /** Optional host-provided RAW frames (e.g. from Playback); defaults to RAWS. */
  rawFrames?: RawFrame[];
  /** Optional host-provided saved recipes (e.g. from Playback C1-C7); defaults to CARD_RECIPES. */
  savedRecipes?: SavedRecipe[];
  raw: number[];
  created: number;
  /** True after batch CREATE ALL / CREATE PICKED has been run for current edits. */
  createdAll?: boolean;
  /** Non-destructive Lightroom-style version history (embedded Playback mode). */
  versioned?: boolean;
  versions?: EditVersion[];
  activeVersion?: number;
  /** True once at least one version edit has been made in this session (for exit flush). */
  versionDirty?: boolean;

  /** Recipe metadata & values. */
  slot: string;
  recipeName: string;
  recipeAuthor: string;
  /** Changes are saved to the file as they are made. */
  recipeAutoUpdate: boolean;
  filmAutoUpdate: boolean;
  /** PROTECT: the file takes no name change and no save. */
  recipeProtected: boolean;
  /** SETTING CONTROL's choice for each of its rows, as an index into its choices. */
  settingControl: number[];
  /** The SETTING CONTROL menu over the screen, and the row its cursor is on. */
  control: { at: number } | null;
  recipe: RecipeValues;
  savedRecipe: RecipeValues;
  savedFilmId: string;

  /** Film simulation catalog & active film. */
  films: FilmEntry[];
  filmId: string;
  /** Local film simulation edits; compared against the active FilmEntry.film to detect dirty state. */
  film: Film;

  /** Section collapse/expand state. The recipe and the film's tools start collapsed. */
  collapsed: Record<TopSection, boolean>;

  /** Film ONLY isolation toggle: renders neutral recipe settings and dims Light/Color/Detail/Effects. */
  filmOnly: boolean;

  /** Film tool interactive state. */
  curveChannel: CurveChannel;
  knot: number;
  bend: boolean;
  band: number;
  inside: boolean;
  fullCurve: boolean;
  primary: number;

  /** Focus & overlays. */
  focus: FocusTarget;
  wbShift: { open: boolean; from?: [number, number] };
  numbers: { tool: 'mix' | 'chroma'; cell: number } | null;
  pad: Pad | null;
  picker: PickerState | null;
  keyboard: Typing | null;
  switchModal: FilmSwitchModalState | null;
  reflectModal: { focus: number } | null;
  /** APPLY C3? or SAVE TO C3?, asked before a custom setting changes the
   * shot or is replaced; `at` is the answer in focus. */
  ask?: CustomQuestion | null;
  /** The share code on screen, for the recipe or the film. */
  qr: 'recipe' | 'film' | null;

  /** Compare A|B; `split` is a fraction of the picture from its left edge. */
  compare: { b: 'opened' | number; split: number } | null;
  /** Optional scroll anchor for review states. */
  scrollTo?: RailId;
}

/* ---- Helpers on UnifiedState ----------------------------------------------------- */

export function activeFilmEntry(s: UnifiedState): FilmEntry {
  return s.films.find((f) => f.id === s.filmId) ?? s.films[0];
}

export function stateRaws(s: UnifiedState): RawFrame[] {
  return s.rawFrames && s.rawFrames.length > 0 ? s.rawFrames : RAWS;
}

export function activeRawFrame(s: UnifiedState): RawFrame {
  const list = stateRaws(s);
  return list[Math.max(0, Math.min(list.length - 1, s.crop - 1))] ?? list[0];
}

/** Another frame of the burst, by its number. With variants, the frame
 * brings its own: the one it shows, that variant's look and crop, and its
 * original for comparing. Without them, every frame shares one look. */
export function switchRawFrame(s: UnifiedState, frame: number): UnifiedState {
  const raws = stateRaws(s);
  const at = Math.max(1, Math.min(raws.length, frame));
  if (at === s.crop) return s;
  const moved = { ...s, crop: at, created: 0 };
  const versions = raws[at - 1].versions;
  if (!s.versioned || !versions?.length) return moved;
  const activeVersion = Math.max(0, Math.min(versions.length - 1, raws[at - 1].activeVersion ?? 0));
  const shown = versions[activeVersion];
  return {
    ...moved,
    versions,
    activeVersion,
    filmId: shown.filmId,
    film: cloneFilm(shown.film),
    recipeName: shown.recipeName,
    slot: shown.slot,
    recipe: { ...shown.recipe },
    filmOnly: shown.filmOnly,
    shotCrop: shown.crop ?? FULL_CROP,
    savedRecipe: { ...versions[0].recipe },
    savedFilmId: versions[0].filmId,
  };
}

export function stateSavedRecipes(s: UnifiedState): SavedRecipe[] {
  return s.savedRecipes && s.savedRecipes.length > 0 ? s.savedRecipes : CARD_RECIPES;
}

/** A look put on the shot keeps the shot's own EXPOSURE, and its crop. */
function withLook(
  s: UnifiedState,
  look: { filmId: string; film: Film; recipe: RecipeValues; recipeName: string; slot: string },
): UnifiedState {
  return {
    ...s,
    picker: null,
    filmOnly: false,
    filmId: look.filmId,
    film: cloneFilm(look.film),
    recipe: { ...look.recipe, exposure: s.recipe.exposure },
    recipeName: look.recipeName,
    slot: look.slot,
  };
}

export interface CustomQuestion {
  kind: 'apply' | 'save';
  slot: CustomSlot;
  at: number;
}

/** The question's words and answers; the last answer, CANCEL, is the safe one. */
export function customQuestion(s: UnifiedState, q: CustomQuestion) {
  const shot = s.frame?.name ?? '';
  const held = stateSavedRecipes(s).find((r) => r.slot === q.slot);
  if (q.kind === 'apply')
    return {
      title: `APPLY ${q.slot}?`,
      message: `${held?.name ?? ''}\nTO ${shot}`,
      answers: [{ label: 'APPLY' }, { label: 'CANCEL' }],
      safe: 1,
    };
  return {
    title: `SAVE TO ${q.slot}?`,
    message: held ? `REPLACES ${held.name}` : shot,
    answers: [{ label: 'SAVE', destroys: Boolean(held) }, { label: 'CANCEL' }],
    safe: 1,
  };
}

/** A question's answer given: APPLY or SAVE acts, CANCEL leaves the shot as it was. */
export function answerCustomQuestion(s: UnifiedState, at: number): UnifiedState {
  const q = s.ask;
  const closed = { ...s, ask: null };
  if (!q || at !== 0) return closed;
  return q.kind === 'apply' ? applyCustomSlot(closed, q.slot) : saveToCustomSlot(closed, q.slot);
}

/** The custom setting saved in a slot, applied to the shot. */
export function applyCustomSlot(s: UnifiedState, slot: CustomSlot): UnifiedState {
  const chosen = stateSavedRecipes(s).find((r) => r.slot === slot);
  if (!chosen) return s;
  const entry = s.films.find((f) => f.id === chosen.filmId) ?? s.films[0];
  return withLook(s, {
    filmId: entry.id,
    film: entry.film,
    recipe: chosen.recipe,
    recipeName: chosen.name,
    slot,
  });
}

/** The look of another frame on the SD card, applied to the shot. */
export function copyFromSource(s: UnifiedState, index: number): UnifiedState {
  const from = s.copySources?.[index];
  if (!from) return { ...s, picker: null };
  return {
    ...withLook(s, {
      filmId: from.filmId,
      film: from.film,
      recipe: from.recipe,
      recipeName: from.recipeName,
      slot: s.slot,
    }),
    copiedFrom: index,
  };
}

/** The shot's look saved into a custom setting. */
export function saveToCustomSlot(s: UnifiedState, slot: CustomSlot): UnifiedState {
  const saved: SavedRecipe = {
    slot,
    name: s.recipeName,
    author: s.recipeAuthor,
    filmId: s.filmId,
    recipe: { ...s.recipe },
  };
  const others = stateSavedRecipes(s).filter((r) => r.slot !== slot);
  const savedRecipes = CUSTOM_SLOTS.flatMap((c) =>
    c === slot ? [saved] : others.filter((r) => r.slot === c),
  );
  return { ...s, picker: null, savedRecipes, slot, savedSlot: slot };
}

export function isFilmDirty(s: UnifiedState): boolean {
  return !same(s.film, activeFilmEntry(s).film);
}

export function isRecipeDirty(s: UnifiedState): boolean {
  return !same(s.recipe, s.savedRecipe) || s.filmId !== s.savedFilmId || isFilmDirty(s);
}

export function isFilmToolEdited(s: UnifiedState, tool: FilmTool): boolean {
  return !same(FILM_GROUPS[tool](s.film), FILM_GROUPS[tool](activeFilmEntry(s).film));
}

export function isInFilmArea(focus: FocusTarget): boolean {
  switch (focus.kind) {
    case 'header':
      return focus.section === 'film';
    case 'film-tiles':
    case 'film-action':
    case 'film-tool-header':
    case 'film-curve':
    case 'film-chroma':
    case 'film-mix':
    case 'film-luma':
      return true;
    case 'rail':
      return focus.id === 'film' || FILM_TOOLS.includes(focus.id as FilmTool);
    default:
      return false;
  }
}

export function sectionOfFocus(focus: FocusTarget): RailId {
  switch (focus.kind) {
    case 'rail':
      return focus.id;
    case 'raw':
      return isCropItem(focus.item) ? 'crop' : 'raw';
    case 'recipe':
      return 'recipe';
    case 'header':
      return focus.section;
    case 'film-tiles':
    case 'film-action':
      return 'film';
    case 'film-tool-header':
      return focus.tool;
    case 'film-curve':
      return 'curve';
    case 'film-chroma':
      return 'chroma';
    case 'film-mix':
      return 'mix';
    case 'film-luma':
      return 'luma';
    case 'setting': {
      const setting = RECIPE_SETTINGS.find((r) => r.id === focus.id);
      return setting?.group ?? 'light';
    }
  }
}

export function visibleTopSections(s: UnifiedState): TopSection[] {
  const rest: TopSection[] = ['recipe', 'film', 'light', 'color', 'detail', 'effects'];
  if (s.mode !== 'raw') return rest;
  return s.shotCrop ? ['raw', 'crop', ...rest] : ['raw', ...rest];
}

export function visibleRailIds(s: UnifiedState): RailId[] {
  const list: RailId[] = [];
  for (const sec of visibleTopSections(s)) {
    list.push(sec);
    if (sec === 'film' && !s.collapsed.film) {
      list.push(...FILM_TOOLS);
    }
  }
  return list;
}

export function nextName(name: string): string {
  const match = /^(.*?)(?: (\d+))?$/.exec(name);
  return `${match?.[1] ?? name} ${Number(match?.[2] ?? 1) + 1}`;
}

export const typing = (text: string, target: TypingTarget, switchAfterId?: string): Typing => ({
  text,
  cursor: text.length,
  focus: 4,
  shift: 'off',
  digits: false,
  target,
  switchAfterId,
});

/* ---- Initial state & review presets ---------------------------------------------- */

export function createInitialState(over: Partial<UnifiedState> = {}): UnifiedState {
  const films = over.films ?? initialFilmCatalog();
  const filmId = over.filmId ?? 'classic-chrome';
  const entry = films.find((f) => f.id === filmId) ?? films[3];
  const recipe = over.recipe ? { ...over.recipe } : { ...BASE_RECIPE };
  return {
    mode: 'live',
    crop: 1,
    raw: [...RAW_DEFAULT],
    created: 0,
    slot: 'C1',
    recipeName: 'KODAK GOLD 200',
    recipeAuthor: 'FujiXWeekly',
    recipeAutoUpdate: false,
    filmAutoUpdate: false,
    recipeProtected: false,
    /* The camera starts FILM BORDERS, NEGATIVE and DATE STAMP as GLOBAL. */
    settingControl: SETTING_CONTROL.map((name) =>
      name === 'FILM BORDERS' || name === 'NEGATIVE' || name === 'DATE STAMP' ? 0 : 1,
    ),
    control: null,
    recipe,
    savedRecipe: { ...BASE_RECIPE },
    savedFilmId: filmId,
    films,
    filmId,
    film: over.film ? cloneFilm(over.film) : cloneFilm(entry.film),
    collapsed: {
      raw: false,
      crop: false,
      recipe: true,
      film: true,
      light: false,
      color: false,
      detail: false,
      effects: false,
    },
    filmOnly: false,
    curveChannel: 'all',
    knot: 4,
    bend: false,
    band: 1,
    inside: false,
    fullCurve: false,
    primary: 0,
    focus: { kind: 'film-tiles' },
    wbShift: { open: false },
    numbers: null,
    pad: null,
    picker: null,
    keyboard: null,
    switchModal: null,
    reflectModal: null,
    qr: null,
    compare: null,
    ...over,
  };
}

/** An edited LEICA X film with distinct R/G/B curve separation for review states. */
export function createEditedLeicaFilm(): Film {
  const films = initialFilmCatalog();
  const leica = films.find((f) => f.id === 'leica-x')!;
  const f = cloneFilm(leica.film);
  f.knots[1] += 0.03;
  f.knots[6] += 0.025;
  f.channelKnots.r[5] += 0.03;
  f.channelKnots.r[7] += 0.035;
  f.channelKnots.g[4] -= 0.012;
  f.channelKnots.b[2] += 0.032;
  f.channelKnots.b[7] -= 0.03;
  f.saturation = -14;
  return f;
}

/* ---- Film switching & file actions ----------------------------------------------- */

export function requestFilmSelect(s: UnifiedState, targetFilmId: string): UnifiedState {
  if (targetFilmId === s.filmId) return s;
  if (isFilmDirty(s)) {
    return { ...s, switchModal: { targetFilmId, focus: 0 } };
  }
  const entry = s.films.find((f) => f.id === targetFilmId);
  if (!entry) return s;
  return {
    ...s,
    filmId: entry.id,
    film: cloneFilm(entry.film),
    switchModal: null,
    inside: false,
  };
}

export function updateCardFilm(s: UnifiedState): UnifiedState {
  const entry = activeFilmEntry(s);
  if (!entry.isCard) return s;
  const films = s.films.map((f) => (f.id === entry.id ? { ...f, film: cloneFilm(s.film) } : f));
  return { ...s, films };
}

export function resetFilmEdits(s: UnifiedState): UnifiedState {
  const entry = activeFilmEntry(s);
  return { ...s, film: cloneFilm(entry.film), inside: false, bend: false };
}

export function openSaveFilmKeyboard(s: UnifiedState, switchAfterId?: string): UnifiedState {
  const entry = activeFilmEntry(s);
  const suggested = entry.isCard ? nextName(entry.short) : `${entry.short} 2`;
  return {
    ...s,
    switchModal: null,
    picker: null,
    keyboard: typing(suggested, 'film-saveas', switchAfterId),
  };
}

function commitNewFilm(s: UnifiedState, name: string, switchAfterId?: string): UnifiedState {
  const trimmed = name.trim() || 'CUSTOM FILM';
  const id = `card-${trimmed.toLowerCase().replace(/[^a-z0-9]+/g, '-')}-${s.films.length}`;
  const entry = activeFilmEntry(s);
  const created: FilmEntry = {
    id,
    name: trimmed,
    short: trimmed,
    icon: `text:${trimmed.replace(/\s+/g, '').slice(0, 3).toUpperCase()}`,
    isCard: true,
    from: entry.short,
    film: cloneFilm(s.film),
  };
  const films = [...s.films, created];
  if (switchAfterId) {
    const target = films.find((f) => f.id === switchAfterId) ?? created;
    return {
      ...s,
      films,
      filmId: target.id,
      film: cloneFilm(target.film),
      keyboard: null,
    };
  }
  return {
    ...s,
    films,
    filmId: created.id,
    film: cloneFilm(created.film),
    keyboard: null,
  };
}

export function switchModalOptions(
  s: UnifiedState,
): { id: 'update' | 'saveas' | 'discard' | 'cancel'; label: string }[] {
  const entry = activeFilmEntry(s);
  const opts: { id: 'update' | 'saveas' | 'discard' | 'cancel'; label: string }[] = [];
  if (entry.isCard) {
    opts.push({ id: 'update', label: 'SAVE' });
  }
  opts.push({ id: 'saveas', label: 'SAVE AS NEW' });
  opts.push({ id: 'discard', label: 'DISCARD' });
  opts.push({ id: 'cancel', label: 'CANCEL' });
  return opts;
}

export function applySwitchModalChoice(
  s: UnifiedState,
  choice: 'update' | 'saveas' | 'discard' | 'cancel',
): UnifiedState {
  const modal = s.switchModal;
  if (!modal) return s;
  if (choice === 'cancel') return { ...s, switchModal: null };
  if (choice === 'saveas') return openSaveFilmKeyboard(s, modal.targetFilmId);
  let next = s;
  if (choice === 'update') {
    next = updateCardFilm(s);
  }
  const target = next.films.find((f) => f.id === modal.targetFilmId);
  if (!target) return { ...next, switchModal: null };
  return {
    ...next,
    filmId: target.id,
    film: cloneFilm(target.film),
    switchModal: null,
    inside: false,
  };
}

function reflectTarget(s: UnifiedState): {
  recipe: RecipeValues;
  filmId: string;
  film: Film;
  recipeName: string;
  slot: string;
} {
  const frame = s.mode === 'raw' ? activeRawFrame(s) : undefined;
  const targetFilmId = frame?.filmId ?? s.filmId;
  const entry = s.films.find((f) => f.id === targetFilmId) ?? activeFilmEntry(s);
  return {
    recipe: frame?.recipe ? { ...frame.recipe } : { ...BASE_RECIPE },
    filmId: entry.id,
    film: cloneFilm(entry.film),
    recipeName: frame?.recipeName ?? s.recipeName,
    slot: frame?.slot !== undefined ? frame.slot : s.slot,
  };
}

export function requestReflectShootingCond(s: UnifiedState): UnifiedState {
  const hasRawEdits = s.raw.some((v, i) => v !== RAW_DEFAULT[i]);
  if (isRecipeDirty(s) || isFilmDirty(s) || hasRawEdits) {
    return { ...s, reflectModal: { focus: 0 } };
  }
  const target = reflectTarget(s);
  return {
    ...s,
    raw: [...RAW_DEFAULT],
    recipe: target.recipe,
    filmId: target.filmId,
    film: target.film,
    recipeName: target.recipeName,
    slot: target.slot,
    reflectModal: null,
  };
}

export function applyReflectModalChoice(s: UnifiedState, replace: boolean): UnifiedState {
  if (!replace) return { ...s, reflectModal: null };
  const target = reflectTarget(s);
  return {
    ...s,
    raw: [...RAW_DEFAULT],
    recipe: target.recipe,
    filmId: target.filmId,
    film: target.film,
    recipeName: target.recipeName,
    slot: target.slot,
    reflectModal: null,
  };
}

/* ---- Keyboard & NumberPad -------------------------------------------------------- */

export type KeyKind =
  | 'char'
  | 'shift'
  | 'delete'
  | 'layer'
  | 'space'
  | 'return'
  | 'caret-left'
  | 'caret-right';
export type KeyCap = { kind: KeyKind; row: number; left: number; width: number; label: string };

export function keyCaps(t: Typing): KeyCap[] {
  const rows = t.digits
    ? ['1234567890', "-/:;()&@'", '.,?!+#*']
    : ['qwertyuiop', 'asdfghjkl', 'zxcvbnm'];
  const caps: KeyCap[] = [
    { kind: 'caret-left', row: 0, left: 0, width: 15, label: '' },
    { kind: 'caret-right', row: 0, left: 85, width: 15, label: '' },
  ];
  rows.forEach((chars, r) => {
    const row = r + 1;
    const first =
      row === 2 ? 5 + (10 - chars.length) * 5 + (chars.length === 9 ? -5 : 0) : row === 3 ? 15 : 0;
    if (row === 3) caps.push({ kind: 'shift', row, left: 0, width: 15, label: '' });
    Array.from(chars).forEach((c, i) =>
      caps.push({
        kind: 'char',
        row,
        left: first + 10 * i,
        width: 10,
        label: !t.digits && t.shift !== 'off' ? c.toUpperCase() : c,
      }),
    );
    if (row === 3) caps.push({ kind: 'delete', row, left: 85, width: 15, label: '' });
  });
  caps.push({ kind: 'layer', row: 4, left: 0, width: 25, label: t.digits ? 'ABC' : '123' });
  caps.push({ kind: 'space', row: 4, left: 25, width: 50, label: 'space' });
  caps.push({ kind: 'return', row: 4, left: 75, width: 25, label: 'OK' });
  return caps;
}

export function typeKey(s: UnifiedState, t: Typing, cap: KeyCap): UnifiedState {
  const put = (next: Typing) => ({ ...s, keyboard: next });
  switch (cap.kind) {
    case 'return': {
      const value = t.text.trim();
      if (t.target === 'recipe-name')
        return { ...s, keyboard: null, recipeName: value || s.recipeName };
      if (t.target === 'recipe-author') return { ...s, keyboard: null, recipeAuthor: value };
      if (t.target === 'film-name' || t.target === 'film-author') {
        const films = s.films.map((entry) =>
          entry.id !== s.filmId
            ? entry
            : t.target === 'film-name'
              ? { ...entry, name: value || entry.name }
              : { ...entry, author: value },
        );
        return { ...s, keyboard: null, films };
      }
      if (t.target === 'recipe-saveas') {
        return {
          ...s,
          keyboard: null,
          recipeName: value || s.recipeName,
          savedRecipe: { ...s.recipe },
          savedFilmId: s.filmId,
        };
      }
      if (t.target === 'film-saveas') {
        return commitNewFilm(s, value, t.switchAfterId);
      }
      return { ...s, keyboard: null };
    }
    case 'delete':
      return t.cursor
        ? put({
            ...t,
            text: t.text.slice(0, t.cursor - 1) + t.text.slice(t.cursor),
            cursor: t.cursor - 1,
          })
        : s;
    case 'shift':
      return put({
        ...t,
        shift: t.shift === 'off' ? 'once' : t.shift === 'once' ? 'locked' : 'off',
      });
    case 'layer':
      return put({ ...t, digits: !t.digits });
    case 'caret-left':
      return put({ ...t, cursor: Math.max(0, t.cursor - 1) });
    case 'caret-right':
      return put({ ...t, cursor: Math.min(t.text.length, t.cursor + 1) });
  }
  const limit = 18;
  const c = cap.kind === 'space' ? ' ' : cap.label;
  if (t.text.length >= limit) return s;
  return put({
    ...t,
    text: t.text.slice(0, t.cursor) + c + t.text.slice(t.cursor),
    cursor: t.cursor + 1,
    shift: t.shift === 'once' ? 'off' : t.shift,
  });
}

function pressKeyboard(s: UnifiedState, t: Typing, key: CameraKey): UnifiedState {
  const caps = keyCaps(t);
  const at = caps[t.focus];
  const center = (c: KeyCap) => c.left + c.width / 2;
  const nearest = (row: number) => {
    let best = -1;
    caps.forEach((c, i) => {
      if (
        c.row === row &&
        (best < 0 || Math.abs(center(c) - center(at)) < Math.abs(center(caps[best]) - center(at)))
      )
        best = i;
    });
    return best;
  };
  const inRow = caps
    .map((c, i) => [c, i] as const)
    .filter(([c]) => c.row === at.row)
    .map(([, i]) => i);
  const k = inRow.indexOf(t.focus);
  switch (key) {
    case 'left':
      return { ...s, keyboard: { ...t, focus: inRow[(k + inRow.length - 1) % inRow.length] } };
    case 'right':
      return { ...s, keyboard: { ...t, focus: inRow[(k + 1) % inRow.length] } };
    case 'up':
      return at.row > 0 ? { ...s, keyboard: { ...t, focus: nearest(at.row - 1) } } : s;
    case 'down':
      return at.row < 4 ? { ...s, keyboard: { ...t, focus: nearest(at.row + 1) } } : s;
    case 'ok':
      return typeKey(s, t, at);
    case 'dial-':
      return typeKey(s, t, caps[0]);
    case 'dial+':
      return typeKey(s, t, caps[1]);
    case 'back':
      return { ...s, keyboard: null };
  }
  return s;
}

export const padText = (v: number, decimals: boolean) =>
  (decimals ? v.toFixed(2) : String(v)).replace('-', '−');

export function padTarget(
  s: UnifiedState,
  pad: Pad,
): {
  name: string;
  value: number;
  min: number;
  max: number;
  step: number;
  decimals: boolean;
  put: (f: Film, v: number) => Film;
} {
  if (pad.cell !== undefined) {
    const labels = pad.tool === 'mix' ? ['R', 'G', 'B'] : ['Cb', 'Cr'];
    const size = MATRIX_SIZE[pad.tool];
    const at = pad.cell;
    return {
      name: `${labels[Math.floor(at / size)]} FROM ${labels[at % size]}`,
      value: matrixCells(s.film, pad.tool)[at],
      min: -4,
      max: 4,
      step: 0.01,
      decimals: true,
      put: (f, v) => putMatrixCell(f, pad.tool, at, v),
    };
  }
  const scale =
    pad.tool === 'chroma'
      ? CHROMA_SCALES[pad.scaleIndex ?? 0]
      : mixScales(s.primary)[pad.scaleIndex ?? 0];
  return {
    name: scale.name,
    value: scale.get(s.film),
    min: scale.min,
    max: scale.max,
    step: scale.step,
    decimals: false,
    put: scale.put,
  };
}

export function openPad(
  s: UnifiedState,
  tool: 'chroma' | 'mix',
  opts: { cell?: number; scaleIndex?: number },
): UnifiedState {
  const pad: Pad = {
    tool,
    cell: opts.cell,
    scaleIndex: opts.scaleIndex,
    text: '',
    fresh: true,
    at: 13,
  };
  const target = padTarget(s, pad);
  return { ...s, pad: { ...pad, text: padText(target.value, target.decimals) } };
}

export function pressPad(
  s: UnifiedState,
  pad: Pad,
  key: CameraKey | { press: PadKey; at: number },
): UnifiedState {
  const target = padTarget(s, pad);
  if (typeof key === 'object' || key === 'ok') {
    const at = typeof key === 'object' ? key.at : pad.at;
    const k =
      typeof key === 'object'
        ? key.press
        : (['7', '8', '9', '4', '5', '6', '1', '2', '3', '±', '0', '.', '⌫', 'OK'] as PadKey[])[
            pad.at
          ];
    if (k === 'OK') {
      const v = padValue(pad.text);
      if (v === undefined) return { ...s, pad: null };
      const snapped =
        Math.round(Math.max(target.min, Math.min(target.max, v)) / target.step) * target.step;
      return { ...s, pad: null, film: target.put(s.film, +snapped.toFixed(2)) };
    }
    return {
      ...s,
      pad: { ...pad, at, text: padType(pad.text, pad.fresh, k, target.decimals), fresh: false },
    };
  }
  switch (key) {
    case 'up':
    case 'down':
    case 'left':
    case 'right':
      return { ...s, pad: { ...pad, at: padStep(pad.at, key) } };
    case 'dial-':
    case 'dial+':
      return {
        ...s,
        pad: { ...pad, at: Math.max(0, Math.min(13, pad.at + (key === 'dial+' ? 1 : -1))) },
      };
    case 'back':
      return { ...s, pad: null };
  }
  return s;
}

/* ---- Vertical focus order inside the scroller ------------------------------------ */

function linearStops(s: UnifiedState): FocusTarget[] {
  const stops: FocusTarget[] = [];
  if (s.mode === 'raw') stops.push({ kind: 'header', section: 'raw' });
  if (s.mode === 'raw' && !s.collapsed.raw) {
    for (const item of (s.frame ? FRAME_GRID : rawGridFor(s)).flat())
      stops.push({ kind: 'raw', item });
  }
  if (s.mode === 'raw' && s.shotCrop) {
    stops.push({ kind: 'header', section: 'crop' });
    if (!s.collapsed.crop) for (const item of CROP_GRID.flat()) stops.push({ kind: 'raw', item });
  }
  stops.push({ kind: 'header', section: 'recipe' });
  if (!s.collapsed.recipe) {
    for (const item of recipeGridOf(s).flat()) stops.push({ kind: 'recipe', item });
  }
  stops.push({ kind: 'header', section: 'film' });
  stops.push({ kind: 'film-tiles' });
  if (!s.collapsed.film) {
    stops.push({ kind: 'film-tool-header', tool: 'curve' }, { kind: 'film-curve' });
    stops.push(
      { kind: 'film-tool-header', tool: 'chroma' },
      { kind: 'film-chroma', row: 0 },
      { kind: 'film-chroma', row: 1 },
      { kind: 'film-chroma', row: 2 },
      { kind: 'film-chroma', row: 3 },
    );
    stops.push(
      { kind: 'film-tool-header', tool: 'mix' },
      { kind: 'film-mix', row: 'chips' },
      { kind: 'film-mix', row: 0 },
      { kind: 'film-mix', row: 1 },
      { kind: 'film-mix', row: 'numbers' },
    );
    stops.push({ kind: 'film-tool-header', tool: 'luma' }, { kind: 'film-luma' });
    for (const action of filmGridFor(s).flat()) stops.push({ kind: 'film-action', action });
  }
  for (const group of SETTING_GROUPS) {
    stops.push({ kind: 'header', section: group });
    if (!s.collapsed[group]) {
      for (const setting of settingsIn(group, !!s.frame))
        stops.push({ kind: 'setting', id: setting.id });
    }
  }
  return stops;
}

/** The grid of menu rows the focus is in, and where in it. */
function gridAt(
  s: UnifiedState,
  focus: FocusTarget,
):
  | { rows: unknown[][]; row: number; column: number; focus: (cell: unknown) => FocusTarget }
  | undefined {
  const locate = <T>(rows: T[][], cell: T, make: (cell: T) => FocusTarget) => {
    const row = rows.findIndex((r) => r.includes(cell));
    if (row < 0) return undefined;
    return {
      rows: rows as unknown[][],
      row,
      column: rows[row].indexOf(cell),
      focus: (c: unknown) => make(c as T),
    };
  };
  if (focus.kind === 'raw')
    return locate(rawGridOf(s, focus.item), focus.item, (item) => ({ kind: 'raw', item }));
  if (focus.kind === 'recipe')
    return locate(recipeGridOf(s), focus.item, (item) => ({ kind: 'recipe', item }));
  if (focus.kind === 'film-action')
    return locate(filmGridFor(s), focus.action, (action) => ({ kind: 'film-action', action }));
  return undefined;
}

/** LEFT or RIGHT inside a grid of menu rows: the cell beside, in the same row. */
function gridSide(s: UnifiedState, focus: FocusTarget, step: number): FocusTarget {
  const grid = gridAt(s, focus);
  if (!grid) return focus;
  const row = grid.rows[grid.row];
  return grid.focus(row[Math.max(0, Math.min(row.length - 1, grid.column + step))]);
}

function sameFocus(a: FocusTarget, b: FocusTarget): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

export function enterSection(s: UnifiedState, id: RailId): UnifiedState {
  if (id === 'raw')
    return {
      ...s,
      collapsed: { ...s.collapsed, raw: false },
      focus: { kind: 'raw', item: s.versioned && !s.frame ? 'version' : 'strip' },
      scrollTo: undefined,
    };
  if (id === 'crop')
    return {
      ...s,
      collapsed: { ...s.collapsed, crop: false },
      focus: { kind: 'raw', item: 'aspect' },
      scrollTo: undefined,
    };
  if (id === 'recipe')
    return {
      ...s,
      collapsed: { ...s.collapsed, recipe: false },
      focus: { kind: 'recipe', item: recipeGridOf(s)[0][0] },
      scrollTo: undefined,
    };
  if (id === 'film') return { ...s, focus: { kind: 'film-tiles' }, scrollTo: undefined };
  if (id === 'curve')
    return {
      ...s,
      collapsed: { ...s.collapsed, film: false },
      focus: { kind: 'film-curve' },
      scrollTo: undefined,
    };
  if (id === 'chroma')
    return {
      ...s,
      collapsed: { ...s.collapsed, film: false },
      focus: { kind: 'film-chroma', row: 0 },
      scrollTo: undefined,
    };
  if (id === 'mix')
    return {
      ...s,
      collapsed: { ...s.collapsed, film: false },
      focus: { kind: 'film-mix', row: 'chips' },
      scrollTo: undefined,
    };
  if (id === 'luma')
    return {
      ...s,
      collapsed: { ...s.collapsed, film: false },
      focus: { kind: 'film-luma' },
      scrollTo: undefined,
    };
  const first = settingsIn(id, !!s.frame)[0];
  return {
    ...s,
    filmOnly: false,
    collapsed: { ...s.collapsed, [id]: false },
    focus: first ? { kind: 'setting', id: first.id } : s.focus,
    scrollTo: undefined,
  };
}

/* ---- Main key handler ------------------------------------------------------------ */

/** The framing guideline CROP draws until another is chosen. */
const DEFAULT_GUIDE = Math.max(
  0,
  GUIDES.findIndex((g) => g.id === 'grid9'),
);
export const cropGuideOf = (s: UnifiedState) => s.cropGuide ?? DEFAULT_GUIDE;

/** CROP's rows: ◀▶ and the rear dial change the shape, the guideline and
 * the angle; OK acts on the rest. */
function pressCropRow(s: UnifiedState, crop: Crop, item: CropItem, key: CameraKey): UnifiedState {
  const by = key === 'right' || key === 'dial+' ? 1 : key === 'left' || key === 'dial-' ? -1 : 0;
  const set = (shotCrop: Crop) => ({ ...s, shotCrop });
  if (by && item === 'aspect') {
    const at = Math.max(
      0,
      ASPECTS.findIndex((a) => a.id === crop.aspect),
    );
    return set(withAspect(crop, ASPECTS[Math.max(0, Math.min(ASPECTS.length - 1, at + by))].id));
  }
  if (by && item === 'guide')
    return { ...s, cropGuide: Math.max(0, Math.min(GUIDES.length - 1, cropGuideOf(s) + by)) };
  if (by && item === 'angle') return set(straightened(crop, crop.angle + by * ANGLE_STEP));
  if (key === 'left' || key === 'right')
    return { ...s, focus: gridSide(s, { kind: 'raw', item }, by) };
  if (key !== 'ok') return s;
  switch (item) {
    case 'rotl':
    case 'rotr':
      return set(turned(crop, item === 'rotl' ? -1 : 1));
    case 'flip':
      return set({ ...crop, flip: !crop.flip });
    case 'position':
    case 'size':
      return { ...s, cropAdjust: item === 'size' ? 'size' : 'move' };
    case 'uncrop':
      return set(FULL_CROP);
    default:
      return s;
  }
}

/** POSITION and SIZE have the whole frame: OK turns the pad between moving
 * and resizing the crop, BACK is done. */
function pressCropAdjust(s: UnifiedState, crop: Crop, key: CameraKey): UnifiedState {
  if (key === 'ok') return { ...s, cropAdjust: s.cropAdjust === 'size' ? 'move' : 'size' };
  if (key === 'back') return { ...s, cropAdjust: undefined };
  const by =
    key === 'dial-'
      ? 'rear-'
      : key === 'dial+'
        ? 'rear+'
        : key === 'q' || key === 'fn'
          ? null
          : key;
  if (by === null || by === 'play') return s;
  return { ...s, shotCrop: adjusted(crop, by, s.cropAdjust === 'size') };
}

/** The front dial while the crop is adjusted: a FREE crop's height, or a
 * fixed one's angle. */
export function turnFrontDialOnCrop(s: UnifiedState, by: 1 | -1): UnifiedState {
  if (!s.cropAdjust || !s.shotCrop) return s;
  return { ...s, shotCrop: adjusted(s.shotCrop, by > 0 ? 'front+' : 'front-', false) };
}

export function press(s: UnifiedState, key: CameraKey): UnifiedState {
  if (s.keyboard) return pressKeyboard(s, s.keyboard, key);
  if (s.pad) return pressPad(s, s.pad, key);
  if (s.qr) return key === 'ok' || key === 'back' ? { ...s, qr: null } : s;
  if (s.cropAdjust && s.shotCrop) return pressCropAdjust(s, s.shotCrop, key);

  /* The SETTING CONTROL menu: OK opens the choice of the row under the cursor. */
  if (s.control && !s.picker) {
    const at = s.control.at;
    if (key === 'up' || key === 'dial-') return { ...s, control: { at: Math.max(0, at - 1) } };
    if (key === 'down' || key === 'dial+')
      return { ...s, control: { at: Math.min(SETTING_CONTROL.length - 1, at + 1) } };
    if (key === 'ok' || key === 'right')
      return { ...s, picker: { kind: 'control', row: at, at: s.settingControl[at] } };
    if (key === 'back' || key === 'left') return { ...s, control: null };
    return s;
  }

  /* Switch film confirmation modal. */
  if (s.switchModal) {
    const opts = switchModalOptions(s);
    if (key === 'back') return { ...s, switchModal: null };
    if (key === 'up' || key === 'dial-') {
      return {
        ...s,
        switchModal: { ...s.switchModal, focus: Math.max(0, s.switchModal.focus - 1) },
      };
    }
    if (key === 'down' || key === 'dial+') {
      return {
        ...s,
        switchModal: {
          ...s.switchModal,
          focus: Math.min(opts.length - 1, s.switchModal.focus + 1),
        },
      };
    }
    if (key === 'ok') {
      return applySwitchModalChoice(s, opts[s.switchModal.focus]?.id ?? 'cancel');
    }
    return s;
  }

  /* Reflect shooting conditions confirmation modal. */
  if (s.reflectModal) {
    if (key === 'back') return { ...s, reflectModal: null };
    if (key === 'up' || key === 'dial-') {
      return { ...s, reflectModal: { focus: Math.max(0, s.reflectModal.focus - 1) } };
    }
    if (key === 'down' || key === 'dial+') {
      return { ...s, reflectModal: { focus: Math.min(1, s.reflectModal.focus + 1) } };
    }
    if (key === 'ok') {
      return applyReflectModalChoice(s, s.reflectModal.focus === 0);
    }
    return s;
  }

  /* APPLY C3? and SAVE TO C3?: BACK gives the safe answer. */
  if (s.ask) {
    const n = customQuestion(s, s.ask).answers.length;
    if (key === 'up' || key === 'left' || key === 'dial-')
      return { ...s, ask: { ...s.ask, at: Math.max(0, s.ask.at - 1) } };
    if (key === 'down' || key === 'right' || key === 'dial+')
      return { ...s, ask: { ...s.ask, at: Math.min(n - 1, s.ask.at + 1) } };
    if (key === 'ok') return answerCustomQuestion(s, s.ask.at);
    if (key === 'back') return answerCustomQuestion(s, customQuestion(s, s.ask).safe);
    return s;
  }

  /* Pickers. */
  if (s.picker) {
    const p = s.picker;
    const count =
      p.kind === 'copy'
        ? copySources(s.film, p.tool).length
        : p.kind === 'open-recipe'
          ? stateSavedRecipes(s).length
          : p.kind === 'save-to'
            ? CUSTOM_SLOTS.length
            : p.kind === 'copy-frame'
              ? (s.copySources?.length ?? 0)
              : p.kind === 'frame-actions'
                ? frameActions(s).length
                : p.kind === 'compare'
                  ? BASES.length + 1
                  : p.kind === 'auto-update'
                    ? AUTO_UPDATE.length
                    : p.kind === 'protect'
                      ? PROTECT.length
                      : p.kind === 'move'
                        ? PLACES.length
                        : p.kind === 'control'
                          ? SETTING_CONTROL_CHOICES.length
                          : p.kind === 'raw-option'
                            ? (RAW_OPTIONS[p.index]?.values.length ?? 0)
                            : ((
                                RECIPE_SETTINGS.find((r) => r.id === p.settingId) as
                                  | ChoiceSetting
                                  | undefined
                              )?.choices.length ?? 0);
    if (p.kind === 'frame-actions') {
      /* Actions with nothing to do are dim and the focus passes over them. */
      const by = pickerStep(1, 3, key, 1);
      if (by !== undefined) {
        const rows = frameActions(s);
        let at = p.at + by - 1;
        while (at >= 0 && at < rows.length && rows[at].dim) at += by - 1;
        return at >= 0 && at < rows.length ? { ...s, picker: { ...p, at } } : s;
      }
    }
    const at = pickerStep(p.at, count, key, 1);
    if (at !== undefined) return { ...s, picker: { ...p, at } };
    if (key === 'back') return { ...s, picker: null };
    if (key === 'ok') {
      if (p.kind === 'copy') return { ...s, picker: null, film: copyChoice(s.film, p.tool, p.at) };
      if (p.kind === 'open-recipe') {
        const chosen = stateSavedRecipes(s)[p.at];
        if (!chosen) return { ...s, picker: null };
        const entry = s.films.find((f) => f.id === chosen.filmId) ?? s.films[0];
        return {
          ...s,
          picker: null,
          slot: chosen.slot,
          recipeName: chosen.name,
          recipeAuthor: chosen.author,
          recipe: { ...chosen.recipe },
          savedRecipe: { ...chosen.recipe },
          savedFilmId: entry.id,
          filmId: entry.id,
          film: cloneFilm(entry.film),
        };
      }
      if (p.kind === 'save-to')
        return { ...s, picker: null, ask: { kind: 'save', slot: CUSTOM_SLOTS[p.at], at: 1 } };
      if (p.kind === 'copy-frame') return copyFromSource(s, p.at);
      if (p.kind === 'frame-actions') {
        const row = frameActions(s)[p.at];
        return row && !row.dim ? runFrameAction(s, row) : s;
      }
      if (p.kind === 'compare') {
        return {
          ...s,
          picker: null,
          compare: { b: p.at === 0 ? 'opened' : p.at - 1, split: s.compare?.split ?? SPLIT },
        };
      }
      if (p.kind === 'raw-option') {
        const raw = [...s.raw];
        raw[p.index] = p.at;
        return { ...s, picker: null, raw };
      }
      if (p.kind === 'auto-update') return setAutoUpdate({ ...s, picker: null }, p.of, p.at === 1);
      if (p.kind === 'protect') return { ...s, picker: null, recipeProtected: p.at === 1 };
      if (p.kind === 'move') return moveTo({ ...s, picker: null }, p.at);
      if (p.kind === 'control') return setControl({ ...s, picker: null }, p.row, p.at);
      if (p.kind === 'setting-list') {
        return {
          ...s,
          picker: null,
          filmOnly: false,
          recipe: { ...s.recipe, [p.settingId]: p.at },
        };
      }
    }
    return s;
  }

  /* Numbers matrix sheet. */
  if (s.numbers) {
    const n = s.numbers;
    const size = MATRIX_SIZE[n.tool];
    const move = (dr: number, dc: number) => {
      let r = Math.floor(n.cell / size);
      let c = n.cell % size;
      for (let tries = 0; tries < size; tries++) {
        r = Math.max(0, Math.min(size - 1, r + dr));
        c = Math.max(0, Math.min(size - 1, c + dc));
        if (!fixedCell(n.tool, r * size + c))
          return { ...s, numbers: { ...n, cell: r * size + c } };
      }
      return s;
    };
    switch (key) {
      case 'left':
        return move(0, -1);
      case 'right':
        return move(0, 1);
      case 'up':
        return move(-1, 0);
      case 'down':
        return move(1, 0);
      case 'dial-':
      case 'dial+':
        return {
          ...s,
          film: putMatrixCell(
            s.film,
            n.tool,
            n.cell,
            matrixCells(s.film, n.tool)[n.cell] + (key === 'dial+' ? 0.01 : -0.01),
          ),
        };
      case 'ok':
        return fixedCell(n.tool, n.cell) ? s : openPad(s, n.tool, { cell: n.cell });
      case 'back':
        return { ...s, numbers: null };
    }
    return s;
  }

  /* WB SHIFT flyout. */
  if (s.wbShift.open) {
    const clamp = (v: number) => Math.max(-9, Math.min(9, v));
    if (key === 'left')
      return { ...s, recipe: { ...s.recipe, shiftR: clamp(s.recipe.shiftR - 1) } };
    if (key === 'right')
      return { ...s, recipe: { ...s.recipe, shiftR: clamp(s.recipe.shiftR + 1) } };
    if (key === 'up') return { ...s, recipe: { ...s.recipe, shiftB: clamp(s.recipe.shiftB + 1) } };
    if (key === 'down')
      return { ...s, recipe: { ...s.recipe, shiftB: clamp(s.recipe.shiftB - 1) } };
    if (key === 'ok') return { ...s, wbShift: { open: false } };
    if (key === 'back') {
      const [shiftR, shiftB] = s.wbShift.from ?? [s.recipe.shiftR, s.recipe.shiftB];
      return { ...s, recipe: { ...s.recipe, shiftR, shiftB }, wbShift: { open: false } };
    }
    return s;
  }

  /* Global shortcuts: Q = A|B compare, PLAY = RAW toggle, Fn = FILM ONLY or WB SHIFT. */
  if (key === 'q') {
    return { ...s, compare: s.compare ? null : { b: 'opened', split: SPLIT } };
  }
  if (key === 'play') {
    const nextMode = s.mode === 'raw' ? 'live' : 'raw';
    return {
      ...s,
      mode: nextMode,
      focus: nextMode === 'raw' ? { kind: 'raw', item: 'strip' } : { kind: 'film-tiles' },
      inside: false,
      scrollTo: nextMode === 'raw' ? 'raw' : undefined,
    };
  }
  if (key === 'fn') {
    if (s.focus.kind === 'setting' && s.focus.id === 'wb') {
      return {
        ...s,
        filmOnly: false,
        wbShift: { open: true, from: [s.recipe.shiftR, s.recipe.shiftB] },
      };
    }
    if (isInFilmArea(s.focus) || s.filmOnly) {
      return { ...s, filmOnly: !s.filmOnly };
    }
    return s;
  }

  const d = key === 'left' || key === 'down' || key === 'dial-' ? -1 : 1;
  const step = key === 'left' || key === 'dial-' ? -1 : 1;

  /* Inside Tone Curve or Luma Sat interactive graph. */
  if (s.inside) {
    if (key === 'back')
      return s.fullCurve ? { ...s, fullCurve: false } : { ...s, inside: false, bend: false };
    if (key === 'ok')
      return s.focus.kind === 'film-curve'
        ? { ...s, fullCurve: !s.fullCurve }
        : { ...s, inside: false };
    if (s.focus.kind === 'film-curve') {
      if (key === 'left' || key === 'right')
        return { ...s, knot: Math.max(0, Math.min(9, s.knot + d)), bend: false };
      if (key === 'dial-' || key === 'dial+') {
        const tilt = [...curveTilt(s.film, s.curveChannel)];
        tilt[s.knot] = Math.round((tilt[s.knot] + d * 0.1) * 10) / 10;
        return {
          ...s,
          bend: true,
          film: setCurveData(s.film, s.curveChannel, curveKnots(s.film, s.curveChannel), tilt),
        };
      }
      const knots = [...curveKnots(s.film, s.curveChannel)];
      knots[s.knot] = fromDisp(disp(knots[s.knot]) + d / 70);
      return {
        ...s,
        bend: false,
        film: setCurveData(s.film, s.curveChannel, knots, curveTilt(s.film, s.curveChannel)),
      };
    }
    if (s.focus.kind === 'film-luma') {
      if (key === 'left' || key === 'right')
        return { ...s, band: Math.max(0, Math.min(4, s.band + d)) };
      const bands = [...s.film.bands];
      bands[s.band] = Math.max(-100, Math.min(100, bands[s.band] + d * 5));
      return { ...s, film: { ...s.film, bands } };
    }
  }

  /* Quick-scroll rail navigation. */
  if (s.focus.kind === 'rail') {
    const list = visibleRailIds(s);
    const at = list.indexOf(s.focus.id);
    if (key === 'up' || key === 'dial-') {
      const next = list[Math.max(0, at - 1)];
      return { ...s, focus: { kind: 'rail', id: next }, scrollTo: next };
    }
    if (key === 'down' || key === 'dial+') {
      const next = list[Math.min(list.length - 1, at + 1)];
      return { ...s, focus: { kind: 'rail', id: next }, scrollTo: next };
    }
    if (key === 'right' || key === 'ok') {
      return enterSection(s, s.focus.id);
    }
    return s;
  }

  /* BACK returns to the quick-scroll rail on the current section. */
  if (key === 'back') {
    return {
      ...s,
      focus: { kind: 'rail', id: sectionOfFocus(s.focus) },
      inside: false,
      bend: false,
    };
  }

  /* UP / DOWN moves between vertical focus stops. */
  if (key === 'up' || key === 'down') {
    const stops = linearStops(s);
    const grid = gridAt(s, s.focus);
    if (grid) {
      const row = grid.rows[grid.row + (key === 'up' ? -1 : 1)];
      if (row) {
        const focus = grid.focus(row[Math.min(grid.column, row.length - 1)]);
        return { ...s, focus, scrollTo: undefined };
      }
    }
    /* Past a grid's first or last row, the stop before its first cell or after its last. */
    const edge = grid
      ? grid.focus(key === 'up' ? grid.rows[0][0] : grid.rows.at(-1)!.at(-1)!)
      : s.focus;
    const idx = stops.findIndex((t) => sameFocus(t, edge));
    const nextIdx = Math.max(
      0,
      Math.min(stops.length - 1, (idx < 0 ? 0 : idx) + (key === 'up' ? -1 : 1)),
    );
    const nextFocus = stops[nextIdx];
    const clearFilmOnly = nextFocus.kind === 'setting' ? false : s.filmOnly;
    return { ...s, focus: nextFocus, filmOnly: clearFilmOnly, scrollTo: undefined };
  }

  /* Horizontal / OK interactions per focused item. */
  const f = s.focus;
  if (f.kind === 'raw') {
    if (isCropItem(f.item)) return s.shotCrop ? pressCropRow(s, s.shotCrop, f.item, key) : s;
    if (f.item === 'strip') {
      /* A shot opened from playback names itself here; its editor opens
         the edit's actions from the row. */
      if (s.frame) return key === 'ok' ? openFrameActions(s) : s;
      if (key === 'ok') return { ...s, focus: { kind: 'raw', item: 'create' } };
      return switchRawFrame(s, s.crop + step);
    }
    if (key === 'left' || key === 'right') return { ...s, focus: gridSide(s, f, step) };
    if (key !== 'ok') return s;
    if (f.item === 'reflect') return s.frame ? revertToAsShot(s) : requestReflectShootingCond(s);
    if (f.item === 'create') return { ...s, created: s.crop };
    if (f.item === 'newVersion') return s;
    if (f.item === 'createAll' || f.item === 'createPicked') {
      return { ...s, created: s.crop, createdAll: true };
    }
    if (typeof f.item === 'number') {
      return { ...s, picker: { kind: 'raw-option', index: f.item, at: s.raw[f.item] ?? 0 } };
    }
    return s;
  }

  if (f.kind === 'recipe') {
    if (key === 'left' || key === 'right') return { ...s, focus: gridSide(s, f, step) };
    if (key !== 'ok') return s;
    switch (f.item) {
      case 'name':
        return s.recipeProtected ? s : { ...s, keyboard: typing(s.recipeName, 'recipe-name') };
      case 'author':
        return { ...s, keyboard: typing(s.recipeAuthor, 'recipe-author') };
      case 'auto':
        return {
          ...s,
          picker: { kind: 'auto-update', of: 'recipe', at: s.recipeAutoUpdate ? 1 : 0 },
        };
      case 'move':
        return {
          ...s,
          picker: { kind: 'move', at: Math.max(0, PLACES.indexOf(s.slot || 'LIBRARY')) },
        };
      case 'protect':
        return { ...s, picker: { kind: 'protect', at: s.recipeProtected ? 1 : 0 } };
      case 'control':
        return { ...s, control: { at: 0 } };
      case 'save':
        return s.recipeProtected
          ? s
          : { ...s, savedRecipe: { ...s.recipe }, savedFilmId: s.filmId };
      case 'reset':
        return resetRecipe(s);
      case 'saveas':
        return { ...s, keyboard: typing(nextName(s.recipeName), 'recipe-saveas') };
      case 'open':
        return { ...s, picker: { kind: 'open-recipe', at: 0 } };
      case 'share':
        return { ...s, qr: 'recipe' };
      default:
        if (!s.versioned) return s;
        if (isCustomSlot(f.item))
          return stateSavedRecipes(s).some((r) => r.slot === f.item)
            ? { ...s, ask: { kind: 'apply', slot: f.item, at: 1 } }
            : s;
        if (f.item === 'saveto') {
          return {
            ...s,
            picker: {
              kind: 'save-to',
              at: Math.max(0, CUSTOM_SLOTS.indexOf(s.slot as CustomSlot)),
            },
          };
        }
        if (f.item === 'copyframe')
          return { ...s, picker: { kind: 'copy-frame', at: s.copiedFrom ?? 0 } };
        if (f.item === 'copylast' && s.copiedFrom !== undefined) {
          return copyFromSource(s, s.copiedFrom);
        }
        /* A frame's rows act through its editor. */
        return s;
    }
  }

  if (f.kind === 'header') {
    if (
      s.layerRows &&
      f.section === 'recipe' &&
      (key === 'right' || (key === 'ok' && s.collapsed.recipe))
    )
      return enterSection(s, 'recipe');
    if (key === 'ok' || key === 'left' || key === 'right') {
      return { ...s, collapsed: { ...s.collapsed, [f.section]: !s.collapsed[f.section] } };
    }
    return s;
  }

  if (f.kind === 'film-tiles') {
    if (key === 'ok') {
      return { ...s, collapsed: { ...s.collapsed, film: !s.collapsed.film } };
    }
    if (key === 'left' || key === 'right' || key === 'dial-' || key === 'dial+') {
      const idx = s.films.findIndex((entry) => entry.id === s.filmId);
      const nextIdx = Math.max(0, Math.min(s.films.length - 1, idx + step));
      return requestFilmSelect(s, s.films[nextIdx].id);
    }
    return s;
  }

  if (f.kind === 'film-action') {
    if (key === 'left' || key === 'right') return { ...s, focus: gridSide(s, f, step) };
    if (key !== 'ok') return s;
    const entry = activeFilmEntry(s);
    switch (f.action) {
      case 'name':
        return entry.isCard ? { ...s, keyboard: typing(entry.name, 'film-name') } : s;
      case 'author':
        return entry.isCard ? { ...s, keyboard: typing(entry.author ?? '', 'film-author') } : s;
      case 'auto':
        return { ...s, picker: { kind: 'auto-update', of: 'film', at: s.filmAutoUpdate ? 1 : 0 } };
      case 'update':
        return updateCardFilm(s);
      case 'saveas':
        return openSaveFilmKeyboard(s);
      case 'reset':
        return resetFilmEdits(s);
      case 'share':
        return { ...s, qr: 'film' };
    }
  }

  if (f.kind === 'film-tool-header') {
    if (key === 'ok') {
      const src = groupSource(s.film, f.tool) ?? 0;
      return { ...s, picker: { kind: 'copy', tool: f.tool, at: src } };
    }
    return s;
  }

  if (f.kind === 'film-curve') {
    if (key === 'ok') return { ...s, inside: true };
    if (key === 'left' || key === 'right') {
      const channels: CurveChannel[] = ['all', 'r', 'g', 'b'];
      const ci = channels.indexOf(s.curveChannel);
      return {
        ...s,
        curveChannel: channels[Math.max(0, Math.min(channels.length - 1, ci + step))],
      };
    }
    return s;
  }

  if (f.kind === 'film-chroma') {
    if (f.row === 3) {
      return key === 'ok' ? { ...s, numbers: { tool: 'chroma', cell: 0 } } : s;
    }
    const scale = CHROMA_SCALES[f.row];
    if (key === 'ok') return openPad(s, 'chroma', { scaleIndex: f.row });
    if (key === 'left' || key === 'right' || key === 'dial-' || key === 'dial+') {
      const nextVal = Math.max(
        scale.min,
        Math.min(scale.max, scale.get(s.film) + step * scale.step),
      );
      return { ...s, film: scale.put(s.film, nextVal) };
    }
    return s;
  }

  if (f.kind === 'film-mix') {
    if (f.row === 'chips') {
      if (key === 'left' || key === 'right' || key === 'dial-' || key === 'dial+') {
        return { ...s, primary: Math.max(0, Math.min(2, s.primary + step)) };
      }
      return s;
    }
    if (f.row === 'numbers') {
      return key === 'ok' ? { ...s, numbers: { tool: 'mix', cell: 1 } } : s;
    }
    const scale = mixScales(s.primary)[f.row];
    if (key === 'ok') return openPad(s, 'mix', { scaleIndex: f.row });
    if (key === 'left' || key === 'right' || key === 'dial-' || key === 'dial+') {
      const nextVal = Math.max(
        scale.min,
        Math.min(scale.max, scale.get(s.film) + step * scale.step),
      );
      return { ...s, film: scale.put(s.film, nextVal) };
    }
    return s;
  }

  if (f.kind === 'film-luma') {
    if (key === 'ok') return { ...s, inside: true };
    return s;
  }

  if (f.kind === 'setting') {
    const setting = RECIPE_SETTINGS.find((r) => r.id === f.id);
    if (!setting) return s;
    if (key === 'ok' && setting.kind === 'choice') {
      return {
        ...s,
        filmOnly: false,
        picker: { kind: 'setting-list', settingId: setting.id, at: s.recipe[setting.id] ?? 0 },
      };
    }
    if (key === 'left' || key === 'right' || key === 'dial-' || key === 'dial+') {
      const count = setting.kind === 'slider' ? setting.steps.length : setting.choices.length;
      const cur = s.recipe[setting.id] ?? 0;
      const nextVal = Math.max(0, Math.min(count - 1, cur + step));
      return { ...s, filmOnly: false, recipe: { ...s.recipe, [setting.id]: nextVal } };
    }
  }

  return s;
}
