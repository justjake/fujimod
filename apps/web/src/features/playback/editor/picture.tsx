import PHOTO from '../../../engine/assets/default-scene.png';
import { Show, createEffect, createSignal } from 'solid-js';
import type { JSX } from '@solidjs/web';
import { PHOTO_H, PHOTO_W, cropView, isFullFrame, type Crop } from './crop';
import { useScreen, type ScreenSize } from '../../../design/kit/screen';
import { editorLayout, splitAt } from './screen';

import {
  CLARITY_STEPS,
  LEVELS,
  NEUTRAL_KNOTS,
  RAWS,
  ZERO_TILT,
  axis,
  bandGains,
  chromaMatrix,
  curveEval,
  decode,
  handlesOf,
  mixMatrix,
  stateRaws,
  type Film,
  type RawFrame,
  type RecipeValues,
  type UnifiedState,
} from './model';

export interface Source {
  pixels: Uint8ClampedArray;
  /** The pixels' size: the photo's PHOTO_W by PHOTO_H at a resolution. */
  w: number;
  h: number;
  /** Input brightness on the stops axis, 64 bins. */
  histogram: number[];
}

export const DECODE = Array.from({ length: 256 }, (_, v) => decode(v / 255));

/** The picture the editor develops: a photo, and the part of it in view
 * (zoomed in around x and y, or the whole frame). */
export interface Shot {
  photo: string;
  zoom: number;
  x: number;
  y: number;
}

/** A RAW frame's shot: its own photo, or a part of the sample scene. */
export function shotOfFrame(raw: RawFrame): Shot {
  return { photo: raw.src ?? PHOTO, zoom: raw.zoom ?? 1, x: raw.x ?? 0.5, y: raw.y ?? 0.5 };
}

/** What the editor shows: the frame it was opened on, a RAW frame, or live
 * view. */
export function shotOf(s: UnifiedState): Shot {
  if (s.frame) return { photo: s.frame.photo, zoom: 1, x: 0.5, y: 0.5 };
  const raw = s.mode === 'raw' ? stateRaws(s)[s.crop - 1] : undefined;
  return raw ? shotOfFrame(raw) : { photo: PHOTO, zoom: 1, x: 0.5, y: 0.5 };
}

const sources = new Map<string, Promise<Source>>();

/** The resolution the editor's picture develops at: the sample photos'
 * own, 960 by 640, so a larger screen shows every pixel they have. */
export const SHARP = 4 / 3;

/** A shot's pixels at `resolution` times PHOTO_W by PHOTO_H. */
export function source(shot: Shot, resolution = 1): Promise<Source> {
  const key = `${JSON.stringify(shot)}@${resolution}`;
  const cached = sources.get(key);
  if (cached) return cached;
  const promise = new Promise<Source>((resolve) => {
    const image = new Image();
    image.crossOrigin = 'anonymous';
    image.onload = () => {
      const W = Math.round(PHOTO_W * resolution);
      const H = Math.round(PHOTO_H * resolution);
      const canvas = document.createElement('canvas');
      canvas.width = W;
      canvas.height = H;
      const context = canvas.getContext('2d');
      if (!context) throw new Error('No 2D context');
      context.imageSmoothingQuality = 'high';
      const scale = Math.max(W / image.width, H / image.height) * shot.zoom;
      const w = image.width * scale;
      const h = image.height * scale;
      const x = Math.min(0, Math.max(W - w, W / 2 - shot.x * w));
      const y = Math.min(0, Math.max(H - h, H / 2 - shot.y * h));
      context.drawImage(image, x, y, w, h);
      const pixels = context.getImageData(0, 0, W, H).data;
      const histogram = Array.from({ length: 64 }, () => 0);
      for (let p = 0; p < pixels.length; p += 4) {
        const l =
          0.2126 * DECODE[pixels[p]] +
          0.7152 * DECODE[pixels[p + 1]] +
          0.0722 * DECODE[pixels[p + 2]];
        histogram[Math.min(63, Math.floor(axis(l * 4096) * 64))]++;
      }
      const peak = Math.max(1, ...histogram);
      resolve({ pixels, w: W, h: H, histogram: histogram.map((n) => Math.sqrt(n / peak)) });
    };
    image.src = shot.photo;
  });
  sources.set(key, promise);
  return promise;
}

/** Render a developed 720x480 JPEG data URL for exporting back to Playback:
 * the frame developed, then cut by its crop and fitted to the 720 by 480
 * frame over black, as the editor shows it. */
export async function developFrameToDataUrl(
  film: Film,
  recipe: RecipeValues,
  filmOnly: boolean,
  frameNo: number,
  frame?: RawFrame,
  crop?: Crop,
): Promise<string> {
  const raw = frame ?? (frameNo > 0 ? RAWS[frameNo - 1] : undefined);
  const src = await source(raw ? shotOfFrame(raw) : { photo: PHOTO, zoom: 1, x: 0.5, y: 0.5 });
  const canvas = document.createElement('canvas');
  canvas.width = PHOTO_W;
  canvas.height = PHOTO_H;
  const context = canvas.getContext('2d');
  if (!context) return frame?.src ?? PHOTO;
  const out = context.createImageData(PHOTO_W, PHOTO_H);
  develop(film, recipe, filmOnly, src, out);
  context.putImageData(out, 0, 0);
  drawOverlays(context, recipe, filmOnly);
  const shown = crop && !isFullFrame(crop) ? cropped(canvas, crop) : canvas;
  try {
    return shown.toDataURL('image/jpeg', 0.92);
  } catch {
    return frame?.src ?? PHOTO;
  }
}

/** The developed frame as its crop shows it: the same geometry as Cropped,
 * drawn onto a black 720 by 480 canvas. */
function cropped(full: HTMLCanvasElement, crop: Crop): HTMLCanvasElement {
  const canvas = document.createElement('canvas');
  canvas.width = PHOTO_W;
  canvas.height = PHOTO_H;
  const context = canvas.getContext('2d');
  if (!context) return full;
  const g = cropView(crop, PHOTO_W, PHOTO_H);
  context.fillStyle = '#000';
  context.fillRect(0, 0, PHOTO_W, PHOTO_H);
  /* The window: centered, turned and mirrored about its center. */
  context.translate(PHOTO_W / 2, PHOTO_H / 2);
  context.rotate((crop.turns * Math.PI) / 2);
  context.scale(crop.flip ? -1 : 1, 1);
  context.translate(-g.w / 2, -g.h / 2);
  context.beginPath();
  context.rect(0, 0, g.w, g.h);
  context.clip();
  /* The photo's frame in it: moved, scaled and straightened about the
     frame's center. */
  context.translate(PHOTO_W / 2 + g.tx, PHOTO_H / 2 + g.ty);
  context.scale(g.k, g.k);
  context.rotate((crop.angle * Math.PI) / 180);
  context.translate(-PHOTO_W / 2, -PHOTO_H / 2);
  context.imageSmoothingQuality = 'high';
  context.drawImage(full, 0, 0);
  return canvas;
}

const NEUTRAL_LUT = (() => {
  const hs = handlesOf(NEUTRAL_KNOTS, ZERO_TILT);
  const lut = new Float32Array(4097);
  for (let x = 0; x <= 4096; x++) lut[x] = curveEval(NEUTRAL_KNOTS, hs, axis(x));
  return lut;
})();

function buildChannelLuts(f: Film): [Float32Array, Float32Array, Float32Array] {
  const hsAll = handlesOf(f.knots, f.tilt);
  const hsR = handlesOf(f.channelKnots.r, f.channelTilt.r);
  const hsG = handlesOf(f.channelKnots.g, f.channelTilt.g);
  const hsB = handlesOf(f.channelKnots.b, f.channelTilt.b);
  const lutR = new Float32Array(4097);
  const lutG = new Float32Array(4097);
  const lutB = new Float32Array(4097);
  for (let x = 0; x <= 4096; x++) {
    const u = axis(x);
    const base = curveEval(f.knots, hsAll, u);
    const neutral = NEUTRAL_LUT[x];
    lutR[x] = Math.min(1, Math.max(0, base + (curveEval(f.channelKnots.r, hsR, u) - neutral)));
    lutG[x] = Math.min(1, Math.max(0, base + (curveEval(f.channelKnots.g, hsG, u) - neutral)));
    lutB[x] = Math.min(1, Math.max(0, base + (curveEval(f.channelKnots.b, hsB, u) - neutral)));
  }
  return [lutR, lutG, lutB];
}

function numericLevel(recipe: RecipeValues, id: string): number {
  const v = LEVELS[recipe[id] ?? 2];
  return typeof v === 'number' ? v : 0;
}

function clarityLevel(recipe: RecipeValues): number {
  const v = CLARITY_STEPS[recipe.clarity ?? 5];
  return typeof v === 'number' ? v : 0;
}

/* A film's tone tables, kept while the film object lives: a recipe change does not rebuild them. */
const filmLuts = new WeakMap<Film, [Float32Array, Float32Array, Float32Array]>();
function channelLuts(f: Film) {
  let luts = filmLuts.get(f);
  if (!luts) {
    luts = buildChannelLuts(f);
    filmLuts.set(f, luts);
  }
  return luts;
}

export function develop(
  f: Film,
  recipe: RecipeValues,
  filmOnly: boolean,
  src: Source,
  out: ImageData,
) {
  const [lutR, lutG, lutB] = channelLuts(f);
  const m = mixMatrix(f);
  const [a00, a01, a10, a11] = chromaMatrix(f);
  const band = bandGains(f);

  /* Recipe adjustments (neutralized when FILM ONLY is active). */
  const wbPresetWarm = [0, 0, 0.03, 0, 0.06, -0.05, -0.04, -0.03, -0.1, 0.02][recipe.wb ?? 0] ?? 0;
  const wbR = filmOnly ? 1 : 1 + recipe.shiftR * 0.018 + wbPresetWarm;
  const wbB = filmOnly ? 1 : 1 + recipe.shiftB * 0.018 - wbPresetWarm;
  const wbG = filmOnly ? 1 : 1 - recipe.shiftR * 0.005 - recipe.shiftB * 0.004;

  const hiTone = filmOnly ? 0 : numericLevel(recipe, 'highlight') * 0.045;
  const shTone = filmOnly ? 0 : numericLevel(recipe, 'shadow') * 0.045;
  const colorMul = filmOnly ? 1 : 1 + numericLevel(recipe, 'color') * 0.14;
  const chrome = filmOnly ? 0 : (recipe.chrome ?? 0) * 0.07;
  const fxBlue = filmOnly ? 0 : (recipe.fxblue ?? 0) * 0.09;
  // Approximate the camera controls on the decoded sample. Range compresses
  // highlights, while priority also lifts shadows. Neither can recover clipped data.
  const range = [0.5, 0, 1, 2][recipe.dr] ?? 0;
  const priority = [0, 1, 2, 1.5][recipe.priority] ?? 0;
  const clarity = filmOnly ? 0 : clarityLevel(recipe) * 0.11;
  const sharpness = filmOnly ? 0 : numericLevel(recipe, 'sharp') * 0.42;
  // OFF, speckle, chroma, luma and five progressively stronger levels.
  const nr = filmOnly ? 0 : recipe.nr;
  const smoothing = [0, 0.8, 0, 0.55, 0.08, 0.17, 0.26, 0.42, 0.64][nr] ?? 0;
  const chromaSmoothing = nr === 2 ? 0.75 : nr === 3 ? 0 : smoothing;

  const grainAmp = filmOnly ? 0 : (recipe.grain ?? 0) * 0.032;
  const grainLarge = (recipe.grainSize ?? 0) === 1;
  const halation = filmOnly ? 0 : (recipe.halation ?? 0) * 0.08;
  const mist = filmOnly ? 0 : (recipe.mist ?? 0) * 0.045;
  const leaks = filmOnly ? 0 : (recipe.leaks ?? 0) * 0.12;

  const px = src.pixels;
  const o = out.data;
  const W = src.w;
  /* Grain and leaks keep their size on the photo at any resolution. */
  const k = W / PHOTO_W;

  const radius = Math.max(2, Math.round(6 * k));
  // A four-neighbor high pass, with mirrored center samples at the frame edge.
  function detail(p: number, x: number, y: number, d: number) {
    const left = x >= d ? p - 4 * d : p,
      right = x + d < W ? p + 4 * d : p;
    const up = y >= d ? p - 4 * d * W : p,
      down = y + d < src.h ? p + 4 * d * W : p;
    return (px[p] - (px[left] + px[right] + px[up] + px[down]) / 4) / 255;
  }
  for (let y = 0; y < src.h; y++) {
    for (let x = 0; x < W; x++) {
      const p = (y * W + x) * 4;
      const r = DECODE[px[p]] * wbR;
      const g = DECODE[px[p + 1]] * wbG;
      const b = DECODE[px[p + 2]] * wbB;

      const R =
        lutR[Math.min(4096, Math.max(0, Math.round((m[0] * r + m[1] * g + m[2] * b) * 4096)))];
      const G =
        lutG[Math.min(4096, Math.max(0, Math.round((m[3] * r + m[4] * g + m[5] * b) * 4096)))];
      const B =
        lutB[Math.min(4096, Math.max(0, Math.round((m[6] * r + m[7] * g + m[8] * b) * 4096)))];

      let Y = 0.299 * R + 0.587 * G + 0.114 * B;
      const cb = (B - Y) * 0.564;
      const cr = (R - Y) * 0.713;

      const gain = band[Math.min(255, Math.max(0, Math.round(Y * 255)))] * colorMul;
      let cb2 = (a00 * cb + a01 * cr) * gain;
      let cr2 = (a10 * cb + a11 * cr) * gain;

      if (!filmOnly) {
        if (sharpness || smoothing || chromaSmoothing) {
          const dr = detail(p, x, y, 1),
            dg = detail(p + 1, x, y, 1),
            db = detail(p + 2, x, y, 1);
          const luma = 0.299 * dr + 0.587 * dg + 0.114 * db;
          // Preserve strong edges except in the isolated speckle mode.
          const weight = nr === 1 ? Number(Math.abs(luma) > 0.16) : 1 / (1 + 80 * luma * luma);
          Y += luma * (sharpness - smoothing * weight);
          cb2 -= (db - luma) * 0.564 * chromaSmoothing * weight;
          cr2 -= (dr - luma) * 0.713 * chromaSmoothing * weight;
        }
        if (clarity)
          Y +=
            clarity *
            (0.299 * detail(p, x, y, radius) +
              0.587 * detail(p + 1, x, y, radius) +
              0.114 * detail(p + 2, x, y, radius));
        Y +=
          priority * 0.18 * Y * (1 - Y) -
          Math.max(range, priority) * 0.12 * Math.max(0, Y - 0.45) ** 2;

        if (Y > 0.5) Y += hiTone * (Y - 0.5) * 2;
        else Y -= shTone * (0.5 - Y) * 2;

        if (chrome > 0) {
          const chromaMag = Math.hypot(cb2, cr2);
          Y -= chrome * chromaMag * 0.7;
        }
        if (fxBlue > 0 && cb2 > 0.05) {
          Y -= fxBlue * cb2 * 0.85;
        }
        if (mist > 0) {
          Y = Y * (1 - mist * 0.45) + mist * 0.42;
        }
      }

      let R2 = Y + 1.402 * cr2;
      let B2 = Y + 1.773 * cb2;
      let G2 = (Y - 0.299 * R2 - 0.114 * B2) / 0.587;

      if (!filmOnly) {
        if (halation > 0 && Y > 0.72) {
          const glow = (Y - 0.72) * halation * 2.2;
          R2 += glow;
          G2 += glow * 0.35;
        }
        if (leaks > 0) {
          const edge = Math.max(0, (x / W - 0.62) / 0.38);
          const fall = edge * edge * (0.65 + 0.35 * Math.sin((y / k) * 0.015));
          R2 += leaks * fall * 1.4;
          G2 += leaks * fall * 0.52;
          B2 += leaks * fall * 0.1;
        }
        if (grainAmp > 0) {
          const gx = Math.floor(x / k) >> (grainLarge ? 1 : 0);
          const gy = Math.floor(y / k) >> (grainLarge ? 1 : 0);
          const h = ((gx * 374761393 + gy * 668265263) ^ (gx * 1274126177)) & 0xff;
          const n = (h / 255 - 0.5) * 2 * grainAmp;
          R2 += n;
          G2 += n;
          B2 += n;
        }
      }

      o[p] = Math.min(255, Math.max(0, R2 * 255));
      o[p + 1] = Math.min(255, Math.max(0, G2 * 255));
      o[p + 2] = Math.min(255, Math.max(0, B2 * 255));
      o[p + 3] = 255;
    }
  }
}

export function drawOverlays(
  context: CanvasRenderingContext2D,
  recipe: RecipeValues,
  filmOnly: boolean,
) {
  if (filmOnly) return;
  /* Drawn in the photo's PHOTO_W by PHOTO_H, at the canvas's resolution. */
  context.save();
  const k = context.canvas.width / PHOTO_W;
  context.scale(k, k);
  drawPhotoOverlays(context, recipe);
  context.restore();
}

function drawPhotoOverlays(context: CanvasRenderingContext2D, recipe: RecipeValues) {
  const borders = recipe.borders ?? 0;
  if (borders > 0) {
    const pad = borders === 1 ? 10 : 20;
    context.strokeStyle = '#08080a';
    context.lineWidth = pad * 2;
    context.strokeRect(0, 0, PHOTO_W, PHOTO_H);
    if (borders === 2) {
      context.strokeStyle = 'rgba(255,255,255,0.22)';
      context.lineWidth = 1;
      context.strokeRect(pad + 0.5, pad + 0.5, PHOTO_W - pad * 2 - 1, PHOTO_H - pad * 2 - 1);
    }
  }
  if ((recipe.dateStamp ?? 0) === 1) {
    context.save();
    context.font = '700 22px monospace';
    context.fillStyle = 'rgba(255, 138, 36, 0.92)';
    context.shadowColor = 'rgba(255, 80, 10, 0.75)';
    context.shadowBlur = 6;
    context.textAlign = 'right';
    context.fillText("'26 11 26", PHOTO_W - 24, PHOTO_H - 24);
    context.restore();
  }
}

function Canvas(props: {
  film: Film;
  recipe: RecipeValues;
  filmOnly: boolean;
  shot: Shot;
  style?: JSX.CSSProperties;
}) {
  let canvas: HTMLCanvasElement | undefined;
  const W = Math.round(PHOTO_W * SHARP);
  const H = Math.round(PHOTO_H * SHARP);
  const [src, setSrc] = createSignal<{ shot: Shot; source: Source }>();
  let frame = 0;
  /* One output buffer for the canvas's life, and what was last developed into it: moving the
     focus or opening a section changes neither, and develops nothing. */
  let out: ImageData | undefined;
  let last: readonly unknown[] = [];

  /* A new Shot with the same values is the same picture: nothing reloads. */
  let shotKey = '';
  createEffect(
    () => JSON.stringify(props.shot),
    (key) => {
      if (key === shotKey) return;
      shotKey = key;
      const shot = JSON.parse(key) as Shot;
      void source(shot, SHARP).then((s) => {
        if (key === shotKey && src()?.source !== s) setSrc({ shot, source: s });
      });
    },
  );

  createEffect(
    () => [props.film, props.recipe, props.filmOnly, src()] as const,
    ([film, recipe, filmOnly, s]) => {
      if (!s || !canvas) return;
      const next = [film, recipe, filmOnly, s.source] as const;
      if (next.every((value, i) => value === last[i])) return;
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        const context = canvas?.getContext('2d');
        if (!context) return;
        last = next;
        out ??= context.createImageData(W, H);
        develop(film, recipe, filmOnly, s.source, out);
        context.putImageData(out, 0, 0);
        drawOverlays(context, recipe, filmOnly);
      });
    },
  );

  return (
    <canvas
      ref={(element) => (canvas = element)}
      width={W}
      height={H}
      class="absolute inset-0"
      style={{ width: `${PHOTO_W}px`, height: `${PHOTO_H}px`, ...props.style }}
    />
  );
}

/** Where the whole photo sits on a screen: fitted to the layout's fit. */
export function photoPlacement(screen: ScreenSize, panelHidden: boolean) {
  const { fit } = editorLayout(screen, panelHidden);
  const scale = Math.min(fit.w / PHOTO_W, fit.h / PHOTO_H);
  return {
    scale,
    tx: fit.x + (fit.w - PHOTO_W * scale) / 2,
    ty: fit.y + (fit.h - PHOTO_H * scale) / 2,
  };
}

/** The point a zoomed photo centers on: the middle of the view. */
export function viewCenter(screen: ScreenSize, panelHidden: boolean) {
  const { view } = editorLayout(screen, panelHidden);
  return { x: view.x + view.w / 2, y: view.y + view.h / 2 };
}

/** A zoomed photo's center, kept so the photo still covers the fit. */
export function clampPreviewPan(
  screen: ScreenSize,
  pan: readonly [number, number],
  zoom: number,
  panelHidden: boolean,
): [number, number] {
  if (zoom <= 1) return [0.5, 0.5];
  const { fit } = editorLayout(screen, panelHidden);
  const c = viewCenter(screen, panelHidden);
  const scale = photoPlacement(screen, panelHidden).scale * zoom;
  const pw = PHOTO_W * scale;
  const ph = PHOTO_H * scale;
  const minCx = (c.x - fit.x) / pw;
  const maxCx = 1 - (fit.x + fit.w - c.x) / pw;
  const minCy = (c.y - fit.y) / ph;
  const maxCy = 1 - (fit.y + fit.h - c.y) / ph;
  return [Math.max(minCx, Math.min(maxCx, pan[0])), Math.max(minCy, Math.min(maxCy, pan[1]))];
}

export function previewTransformMetrics(
  screen: ScreenSize,
  zoom: number,
  pan: readonly [number, number],
  panelHidden: boolean,
): { scale: number; tx: number; ty: number; cx: number; cy: number } {
  const z = Math.max(1, zoom);
  const place = photoPlacement(screen, panelHidden);
  const [cx, cy] = clampPreviewPan(screen, pan, z, panelHidden);
  if (z <= 1) return { scale: place.scale, tx: place.tx, ty: place.ty, cx: 0.5, cy: 0.5 };
  const scale = place.scale * z;
  const c = viewCenter(screen, panelHidden);
  return { scale, tx: c.x - cx * PHOTO_W * scale, ty: c.y - cy * PHOTO_H * scale, cx, cy };
}

export function Picture(props: {
  film: Film;
  recipe: RecipeValues;
  filmOnly: boolean;
  shot: Shot;
  previewZoom?: number;
  previewPan?: readonly [number, number];
  /** Disable transform easing during active touch pinch/drag for 1:1 responsiveness. */
  interacting?: boolean;
  /** Full-screen peek mode (affects zoom anchor & pan bounds). */
  panelHidden?: boolean;
  compare?: { film: Film; recipe: RecipeValues; split: number };
  /** The version's crop, drawn as it cuts the photo. */
  crop?: Crop;
}) {
  const screen = useScreen();
  const previewSrc = () => props.shot.photo;
  const metrics = () =>
    previewTransformMetrics(
      screen(),
      props.previewZoom ?? 1,
      props.previewPan ?? [0.5, 0.5],
      Boolean(props.panelHidden),
    );

  const stageStyle = (): JSX.CSSProperties => {
    const m = metrics();
    return {
      '--stage-tx': `${m.tx}px`,
      '--stage-ty': `${m.ty}px`,
      'transform-origin': '0 0',
      transform: `translate(${m.tx}px, ${m.ty}px) scale(${m.scale})`,
      transition: props.interacting ? 'none' : 'transform 220ms cubic-bezier(0.2, 0.85, 0.25, 1)',
    };
  };

  /* The compare split, a fraction of the visible picture, in the photo's
     own coordinates. */
  const compareClipX = (split: number): number => {
    const m = metrics();
    const x = splitAt(editorLayout(screen(), Boolean(props.panelHidden)).view, split);
    return Math.max(0, Math.min(PHOTO_W, (x - m.tx) / m.scale));
  };

  return (
    <div class="absolute inset-0 overflow-hidden bg-black">
      <div
        class="absolute top-0 left-0"
        style={{
          width: `${PHOTO_W}px`,
          height: `${PHOTO_H}px`,
          ...stageStyle(),
        }}
      >
        <Cropped crop={props.crop}>
          <img
            src={previewSrc()}
            alt=""
            draggable={false}
            class="pointer-events-none absolute inset-0 h-full w-full object-cover"
          />
          <Canvas
            film={props.film}
            recipe={props.recipe}
            filmOnly={props.filmOnly}
            shot={props.shot}
          />
        </Cropped>
        <Show when={props.compare}>
          {(c) => (
            <div
              class="absolute inset-0"
              style={{ 'clip-path': `inset(0 0 0 ${compareClipX(c().split)}px)` }}
            >
              <Cropped crop={props.crop}>
                <Canvas
                  film={c().film}
                  recipe={c().recipe}
                  filmOnly={props.filmOnly}
                  shot={props.shot}
                />
              </Cropped>
            </div>
          )}
        </Show>
      </div>
    </div>
  );
}

/** The photo's 720 by 480 frame as its crop shows it, fitted to the same
 * frame: straightened, cut, turned and mirrored. */
function Cropped(props: { crop?: Crop; children: JSX.Element }) {
  const view = () => (props.crop && !isFullFrame(props.crop) ? props.crop : undefined);
  return (
    <Show when={view()} fallback={props.children}>
      {(crop) => {
        const g = () => cropView(crop(), PHOTO_W, PHOTO_H);
        return (
          <div
            class="absolute overflow-hidden"
            style={{
              width: `${g().w}px`,
              height: `${g().h}px`,
              left: `${(PHOTO_W - g().w) / 2}px`,
              top: `${(PHOTO_H - g().h) / 2}px`,
              transform: `rotate(${crop().turns * 90}deg) scaleX(${crop().flip ? -1 : 1})`,
            }}
          >
            <div
              class="absolute top-0 left-0"
              style={{
                width: `${PHOTO_W}px`,
                height: `${PHOTO_H}px`,
                'transform-origin': `${PHOTO_W / 2}px ${PHOTO_H / 2}px`,
                transform: `translate(${g().tx}px, ${g().ty}px) scale(${g().k}) rotate(${crop().angle}deg)`,
              }}
            >
              {props.children}
            </div>
          </div>
        );
      }}
    </Show>
  );
}

/** The input histogram of the whole frame the editor develops. */
export function useHistogram(shot: () => Shot) {
  const [histogram, setHistogram] = createSignal<number[]>([]);
  createEffect(
    () => shot().photo,
    (photo) => {
      void source({ photo, zoom: 1, x: 0.5, y: 0.5 }).then((src) => setHistogram(src.histogram));
    },
  );
  return histogram;
}
