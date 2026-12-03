/* An edit: everything that turns a shot's RAW into a picture. It is a
   lasting property of the shot, kept as it changes; a saved version is a
   frozen copy of one. */
import {
  ASPECTS,
  BASE_RECIPE,
  CLARITY_STEPS,
  LEVELS,
  NR_LEVELS,
  RAW_OPTIONS,
  type AspectId,
  type Film,
  type RecipeValues,
} from './develop/model';
import type { Photo } from '../playback/types';

/** A crop, in the frame of the straightened photo: its center and size as
 * fractions of the photo's width and height, the straightening angle in
 * degrees, quarter turns and a mirror. */
export interface Crop {
  aspect: AspectId;
  x: number;
  y: number;
  w: number;
  h: number;
  angle: number;
  turns: 0 | 1 | 2 | 3;
  flip: boolean;
}

/** How saved JPEGs are written, each a choice of RAW CONVERSION's options. */
export interface Output {
  type: number;
  size: number;
  quality: number;
  space: number;
  lmo: number;
}

/** Push/pull processing's own setting: none. */
export const PUSH_ZERO = RAW_OPTIONS[0].start;

export interface Edit {
  /** The film simulation, by the film catalog's id. */
  film: string;
  /** The film as its tools adjusted it; the simulation as it is when
   * unset. */
  look?: Film;
  recipe: RecipeValues;
  /** Push/pull processing, as a step of RAW CONVERSION's PUSH/PULL. */
  push: number;
  crop: Crop;
  output: Output;
}

export const FULL_CROP: Crop = {
  aspect: 'original',
  x: 0.5,
  y: 0.5,
  w: 1,
  h: 1,
  angle: 0,
  turns: 0,
  flip: false,
};

const OUTPUT_DEFAULT: Output = { type: 0, size: 0, quality: 0, space: 0, lmo: 0 };

const FILM_IDS: Record<Photo['film'], string> = {
  'CLASSIC CHROME': 'classic-chrome',
  PROVIA: 'provia',
  VELVIA: 'velvia',
  ACROS: 'acros',
};

const at = (steps: (number | string)[], value: number) => steps.indexOf(value);

/** The recipes the sample shots were taken with. */
const SHOT_RECIPES: Record<string, Record<string, number>> = {
  'Kodachrome 64': {},
  'Nostalgic Neg.': {
    highlight: at(LEVELS, 1),
    shadow: at(LEVELS, -1),
    color: at(LEVELS, 2),
    chrome: 2,
    shiftR: 3,
    shiftB: -4,
  },
  'Night Neutral': {
    highlight: at(LEVELS, -2),
    color: at(LEVELS, -1),
    nr: at(NR_LEVELS, -1),
    shiftR: 0,
    shiftB: 0,
  },
  'Portra 400': { highlight: at(LEVELS, -1), shadow: at(LEVELS, -1), grain: 1, shiftR: 2 },
  'Velvia Sunset': { color: at(LEVELS, 2), clarity: at(CLARITY_STEPS, 2), shiftR: 4 },
};

/** The edit a shot was taken with: its film simulation and recipe, the
 * whole frame. */
export function asShot(photo: Photo): Edit {
  return {
    film: FILM_IDS[photo.film],
    recipe: { ...BASE_RECIPE, ...SHOT_RECIPES[photo.recipe] },
    push: PUSH_ZERO,
    crop: FULL_CROP,
    output: OUTPUT_DEFAULT,
  };
}

/** The picture of a shot. */
export const photoUrl = (photo: Photo) => `/features/playback/img/${photo.img}.webp`;

/** A value with its objects' keys in order and unset keys left out, so
 * equal edits compare equal however they were built. */
function canonical(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(canonical);
  if (value === null || typeof value !== 'object') return value;
  const entries = Object.entries(value as Record<string, unknown>)
    .filter(([, v]) => v !== undefined)
    .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
  return Object.fromEntries(entries.map(([k, v]) => [k, canonical(v)]));
}

export const sameEdit = (a: Edit, b: Edit) =>
  JSON.stringify(canonical(a)) === JSON.stringify(canonical(b));

/* ---- crop geometry ---- */

/** The photo's frame, in pixels of the picture it is drawn at. */
export const PHOTO_W = 720;
export const PHOTO_H = 480;

const ratioOf = (aspect: AspectId, crop: Crop): number => {
  const fixed = ASPECTS.find((a) => a.id === aspect)?.ratio;
  return fixed ?? (crop.w * PHOTO_W) / (crop.h * PHOTO_H);
};

/** Whether a crop's corners all lie on the photo once it is straightened by
 * the crop's angle. */
export function inside(crop: Crop): boolean {
  const t = (-crop.angle * Math.PI) / 180;
  const cos = Math.cos(t);
  const sin = Math.sin(t);
  const cx = (crop.x - 0.5) * PHOTO_W;
  const cy = (crop.y - 0.5) * PHOTO_H;
  const hw = (crop.w * PHOTO_W) / 2;
  const hh = (crop.h * PHOTO_H) / 2;
  for (const [dx, dy] of [
    [-hw, -hh],
    [hw, -hh],
    [hw, hh],
    [-hw, hh],
  ]) {
    /* The corner, turned back into the photo's own frame. */
    const x = (cx + dx) * cos - (cy + dy) * sin;
    const y = (cx + dx) * sin + (cy + dy) * cos;
    if (Math.abs(x) > PHOTO_W / 2 + 0.01 || Math.abs(y) > PHOTO_H / 2 + 0.01) return false;
  }
  return true;
}

/** The crop moved and scaled as little as it must to lie on the photo. */
export function fitted(crop: Crop): Crop {
  let next = { ...crop };
  if (inside(next)) return next;
  /* First pull the center in, then shrink about it. */
  for (let i = 0; i < 24 && !inside(next); i++)
    next = { ...next, x: 0.5 + (next.x - 0.5) * 0.85, y: 0.5 + (next.y - 0.5) * 0.85 };
  let lo = 0;
  let hi = 1;
  for (let i = 0; i < 30; i++) {
    const mid = (lo + hi) / 2;
    if (inside({ ...next, w: crop.w * mid, h: crop.h * mid })) lo = mid;
    else hi = mid;
  }
  return { ...next, w: crop.w * lo, h: crop.h * lo };
}

/** The largest crop of an aspect about the current center. */
export function withAspect(crop: Crop, aspect: AspectId): Crop {
  const ratio = ratioOf(aspect, crop);
  /* The widest rectangle of that ratio on the photo, then fitted. */
  let w = 1;
  let h = (PHOTO_W / ratio / PHOTO_H) * w;
  if (h > 1) {
    w /= h;
    h = 1;
  }
  return fitted({ ...crop, aspect, w, h, x: 0.5, y: 0.5 });
}

/** The crop scaled about its center by `by`, keeping its aspect. */
export function scaled(crop: Crop, by: number): Crop {
  const k = Math.max(0.1, Math.min(1 / Math.max(crop.w, crop.h), by));
  return fitted({ ...crop, w: crop.w * k, h: crop.h * k });
}

/** The crop's width and height as they show, after its quarter turns,
 * scaled by `kw` and `kh` about its center. A fixed shape keeps its ratio:
 * it scales by whichever of the two changes. */
export function resized(crop: Crop, kw: number, kh: number): Crop {
  if (ASPECTS.find((a) => a.id === crop.aspect)?.ratio) return scaled(crop, kw !== 1 ? kw : kh);
  const [kx, ky] = crop.turns % 2 ? [kh, kw] : [kw, kh];
  const size = (v: number, k: number) => Math.max(0.08, Math.min(1, v * k));
  return fitted({ ...crop, w: size(crop.w, kx), h: size(crop.h, ky) });
}

/** The crop turned a quarter: 1 to the right, −1 to the left. */
export const turned = (crop: Crop, by: 1 | -1): Crop => ({
  ...crop,
  turns: ((crop.turns + by + 4) % 4) as Crop['turns'],
});

export function moved(crop: Crop, dx: number, dy: number): Crop {
  const next = { ...crop, x: crop.x + dx, y: crop.y + dy };
  return inside(next) ? next : crop;
}

export function straightened(crop: Crop, angle: number): Crop {
  return fitted({ ...crop, angle: Math.max(-45, Math.min(45, angle)) });
}

/** The crop's shape on screen: width over height, after its quarter turns. */
export function cropRatio(crop: Crop): number {
  const r = (crop.w * PHOTO_W) / (crop.h * PHOTO_H);
  return crop.turns % 2 ? 1 / r : r;
}

export const isFullFrame = (crop: Crop) =>
  crop.angle === 0 && crop.turns === 0 && !crop.flip && crop.w === 1 && crop.h === 1;
