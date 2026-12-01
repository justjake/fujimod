/* A version's picture as a JPEG would hold it: developed, pushed, cropped,
   straightened, turned and mirrored. Playback draws versions from these;
   each is made once, off screen, and kept while its edit is the same. */
import { develop, drawOverlays, source } from '../../../docs/design/custom-settings-editor/picture';
import type { Photo } from '../playback/types';
import { PHOTO_H, PHOTO_W, PUSH_ZERO, photoUrl, type Edit } from './edit';
import { filmOf } from './picture';

const made = new Map<string, string>();
const making = new Set<string>();
const listeners = new Set<() => void>();
let queue: Promise<void> = Promise.resolve();

/** Calls `listener` whenever another version's picture is ready. */
export function onVersionImage(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

const keyOf = (photo: Photo, edit: Edit) =>
  JSON.stringify([photo.img, edit.film, edit.look ?? null, edit.recipe, edit.push, edit.crop]);

/** The version's picture as an image URL, or undefined while it is made. */
export function versionImage(photo: Photo, edit: Edit): string | undefined {
  if (photo.img === undefined || typeof document === 'undefined') return undefined;
  const key = keyOf(photo, edit);
  const url = made.get(key);
  if (url || making.has(key)) return url;
  making.add(key);
  /* One at a time, so a page of thumbnails does not stall a frame. */
  queue = queue.then(async () => {
    made.set(key, await render(photo, edit));
    making.delete(key);
    for (const listener of listeners) listener();
  });
  return undefined;
}

async function render(photo: Photo, edit: Edit): Promise<string> {
  const src = await source({ photo: photoUrl(photo), zoom: 1, x: 0.5, y: 0.5 });
  const film = edit.look ?? filmOf(edit.film);
  const developed = document.createElement('canvas');
  developed.width = PHOTO_W;
  developed.height = PHOTO_H;
  const dc = developed.getContext('2d');
  if (!dc) throw new Error('No 2D context');
  const pixels = dc.createImageData(PHOTO_W, PHOTO_H);
  develop(film, edit.recipe, false, src, pixels);
  dc.putImageData(pixels, 0, 0);
  drawOverlays(dc, edit.recipe, false);

  const { crop } = edit;
  const cw = crop.w * PHOTO_W;
  const ch = crop.h * PHOTO_H;
  const odd = crop.turns % 2 === 1;
  /* The picture at the size it fills the screen. */
  const k = odd ? Math.min(PHOTO_W / ch, PHOTO_H / cw) : Math.min(PHOTO_W / cw, PHOTO_H / ch);
  const out = document.createElement('canvas');
  out.width = Math.round((odd ? ch : cw) * k);
  out.height = Math.round((odd ? cw : ch) * k);
  const c = out.getContext('2d');
  if (!c) throw new Error('No 2D context');
  c.filter = `brightness(${2 ** (((edit.push - PUSH_ZERO) / 3) * 0.6)})`;
  c.translate(out.width / 2, out.height / 2);
  c.rotate((crop.turns * Math.PI) / 2);
  c.scale(crop.flip ? -1 : 1, 1);
  c.scale(k, k);
  /* The straightened photo, moved so the crop's center is at the middle. */
  c.translate(-crop.x * PHOTO_W, -crop.y * PHOTO_H);
  c.translate(PHOTO_W / 2, PHOTO_H / 2);
  c.rotate((crop.angle * Math.PI) / 180);
  c.translate(-PHOTO_W / 2, -PHOTO_H / 2);
  c.drawImage(developed, 0, 0);
  return out.toDataURL('image/jpeg', 0.9);
}
