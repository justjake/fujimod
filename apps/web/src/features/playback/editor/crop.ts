/* CROP: a version's crop of its photo, its rows, and the geometry that keeps
   the crop on the photo. */

/** A crop's shape: the frame's own, any, or a fixed ratio. */
export type AspectId =
  | 'original'
  | 'free'
  | '17:6'
  | '65:24'
  | '2.35:1'
  | '16:9'
  | '3:2'
  | '4:3'
  | '5:4'
  | '7:6'
  | '1:1';

/** The frame's own shape and FREE, then the aspect ratio mod's ratios in
 * its order, widest first. A tall crop is a wide one turned. */
export const ASPECTS: { id: AspectId; name: string; ratio: number | null }[] = [
  { id: 'original', name: 'AS SHOT', ratio: 3 / 2 },
  { id: 'free', name: 'FREE', ratio: null },
  { id: '17:6', name: '17:6', ratio: 17 / 6 },
  { id: '65:24', name: '65:24', ratio: 65 / 24 },
  { id: '2.35:1', name: '2.35:1', ratio: 2.35 },
  { id: '16:9', name: '16:9', ratio: 16 / 9 },
  { id: '3:2', name: '3:2', ratio: 3 / 2 },
  { id: '4:3', name: '4:3', ratio: 4 / 3 },
  { id: '5:4', name: '5:4', ratio: 5 / 4 },
  { id: '7:6', name: '7:6', ratio: 7 / 6 },
  { id: '1:1', name: '1:1', ratio: 1 },
];

/** CROP's rows: the shape, the framing guideline drawn over the crop (the
 * editor's, not the version's), POSITION and SIZE, the angle, a row of a
 * quarter turn left, a mirror and a quarter turn right, and RESET CROP,
 * which undoes all but the guideline. */
export type CropItem =
  | 'aspect'
  | 'position'
  | 'size'
  | 'angle'
  | 'rotl'
  | 'flip'
  | 'rotr'
  | 'uncrop'
  | 'guide';

export const CROP_GRID: CropItem[][] = [
  ['aspect'],
  ['guide'],
  ['position', 'size'],
  ['angle'],
  ['rotl', 'flip', 'rotr'],
  ['uncrop'],
];

export const isCropItem = (item: unknown): item is CropItem =>
  CROP_GRID.some((row) => (row as unknown[]).includes(item));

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

export const ANGLE_MAX = 45;
export const ANGLE_STEP = 0.5;

/** The photo's frame, in pixels of the picture it is drawn at. */
export const PHOTO_W = 720;
export const PHOTO_H = 480;

const ratioOf = (aspect: AspectId, crop: Crop): number => {
  const fixed = ASPECTS.find((a) => a.id === aspect)?.ratio;
  return fixed ?? (crop.w * PHOTO_W) / (crop.h * PHOTO_H);
};

export const aspectIndex = (crop: Crop) =>
  Math.max(
    0,
    ASPECTS.findIndex((a) => a.id === crop.aspect),
  );

/** The crop's shape is FREE: its width and height change apart. */
export const isFree = (crop: Crop) => ASPECTS[aspectIndex(crop)].ratio === null;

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

/** The largest crop of an aspect about the photo's center. */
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
  if (!isFree(crop)) return scaled(crop, kw !== 1 ? kw : kh);
  const [kx, ky] = crop.turns % 2 ? [kh, kw] : [kw, kh];
  const size = (v: number, k: number) => Math.max(0.08, Math.min(1, v * k));
  return fitted({ ...crop, w: size(crop.w, kx), h: size(crop.h, ky) });
}

/** The crop turned a quarter: 1 to the right, −1 to the left. */
export const turned = (crop: Crop, by: 1 | -1): Crop => ({
  ...crop,
  turns: ((crop.turns + by + 4) % 4) as Crop['turns'],
});

/** The crop moved by `dx` and `dy`, each as far as the photo allows: it
 * stops at an edge and still slides along it. */
export function moved(crop: Crop, dx: number, dy: number): Crop {
  if (!inside(crop)) return crop;
  const along = (from: Crop, ax: number, ay: number): Crop => {
    const at = (t: number) => ({ ...from, x: from.x + ax * t, y: from.y + ay * t });
    if (inside(at(1))) return at(1);
    let lo = 0;
    let hi = 1;
    for (let i = 0; i < 24; i++) {
      const mid = (lo + hi) / 2;
      if (inside(at(mid))) lo = mid;
      else hi = mid;
    }
    return at(lo);
  };
  return along(along(crop, dx, 0), 0, dy);
}

export function straightened(crop: Crop, angle: number): Crop {
  return fitted({ ...crop, angle: Math.max(-ANGLE_MAX, Math.min(ANGLE_MAX, angle)) });
}

/** The crop's shape on screen: width over height, after its quarter turns. */
export function cropRatio(crop: Crop): number {
  const r = (crop.w * PHOTO_W) / (crop.h * PHOTO_H);
  return crop.turns % 2 ? 1 / r : r;
}

export const isFullFrame = (crop: Crop) =>
  crop.angle === 0 && crop.turns === 0 && !crop.flip && crop.w === 1 && crop.h === 1;

/** The keys that adjust a crop's rectangle: the pad, and the rear and front
 * dials. */
export type AdjustKey = 'up' | 'down' | 'left' | 'right' | 'rear-' | 'rear+' | 'front-' | 'front+';

const SIZE_STEP = 1.03;
const MOVE_STEP = 0.01;

/** POSITION and SIZE: the pad moves the crop, or with `resizing` sets its
 * height (▲▼) and width (◀▶); the rear dial sizes it, or sets its width when
 * its shape is FREE; the front dial sets a FREE crop's height and
 * straightens a fixed one. */
export function adjusted(crop: Crop, key: AdjustKey, resizing: boolean): Crop {
  const grow = key === 'up' || key === 'right' || key.endsWith('+') ? SIZE_STEP : 1 / SIZE_STEP;
  switch (key) {
    case 'up':
    case 'down':
      return resizing
        ? resized(crop, 1, grow)
        : moved(crop, 0, key === 'up' ? -MOVE_STEP : MOVE_STEP);
    case 'left':
    case 'right':
      return resizing
        ? resized(crop, grow, 1)
        : moved(crop, key === 'left' ? -MOVE_STEP : MOVE_STEP, 0);
    case 'rear-':
    case 'rear+':
      return isFree(crop) ? resized(crop, grow, 1) : scaled(crop, grow);
    case 'front-':
    case 'front+':
      return isFree(crop)
        ? resized(crop, 1, grow)
        : straightened(crop, crop.angle + (key === 'front+' ? ANGLE_STEP : -ANGLE_STEP));
  }
}

/** The cropped result in a `width` by `height` window: the window's size,
 * and where the photo's 720 by 480 frame lies in it. */
export function cropView(crop: Crop, width: number, height: number) {
  const cw = crop.w * PHOTO_W;
  const ch = crop.h * PHOTO_H;
  const odd = crop.turns % 2 === 1;
  const k = odd ? Math.min(width / ch, height / cw) : Math.min(width / cw, height / ch);
  const w = cw * k;
  const h = ch * k;
  /* The photo's frame, scaled about its center and straightened, moved so
     the crop's center lands on the window's. */
  const tx = w / 2 - PHOTO_W / 2 - k * (crop.x * PHOTO_W - PHOTO_W / 2);
  const ty = h / 2 - PHOTO_H / 2 - k * (crop.y * PHOTO_H - PHOTO_H / 2);
  return { w, h, k, tx, ty };
}
