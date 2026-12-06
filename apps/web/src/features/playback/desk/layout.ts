/* Where a phone, tablet or desktop window puts the Collection, the camera's
   screens drawn larger, the editor and the keys. Rectangles are in the
   window's CSS pixels; each pane draws in screen pixels at `scale`. */
import type { ScreenSize } from '../../../design/kit/screen';
import type { Rect } from '../editor/screen';

export type Device = 'phone' | 'tablet' | 'desktop';

/** Each device's window, in CSS pixels, for showing it in a window of
 * another kind. */
export const DEVICE_WINDOW: Record<Device, ScreenSize> = {
  phone: { w: 393, h: 852 },
  tablet: { w: 1180, h: 820 },
  desktop: { w: 1440, h: 900 },
};

/** The kind of device a window belongs to. */
export function windowDevice(window: ScreenSize): Device {
  if (Math.min(window.w, window.h) < 600) return 'phone';
  return Math.max(window.w, window.h) <= 1400 ? 'tablet' : 'desktop';
}

/** An upright window's width in screen pixels: a phone's text a little
 * smaller than iOS's body text. */
const UPRIGHT_WIDTH = 480;

/** Screen pixels to a window's CSS pixels: the camera's proportions
 * enlarged. An upright window is UPRIGHT_WIDTH screen pixels wide. */
export function textScale(window: ScreenSize): number {
  return window.h > window.w
    ? window.w / UPRIGHT_WIDTH
    : Math.max(1, Math.min(2, window.h / 640, window.w / 1080));
}

/** A device's window in the room a browser window leaves: the room itself
 * when it is that kind of device, otherwise the device's own window, shrunk
 * to fit by `fit`. */
export function deviceWindow(device: Device, room: ScreenSize): { size: ScreenSize; fit: number } {
  const size = windowDevice(room) === device ? room : DEVICE_WINDOW[device];
  return { size, fit: Math.min(1, room.w / size.w, room.h / size.h) };
}

/** The Collection's width beside the picture, in screen pixels. */
export const COLLECTION_W = 320;
/** The key bar's height, in CSS pixels: a row of touch targets. */
export const KEY_BAR = 52;

export interface DeskLayout {
  scale: number;
  collection: Rect | null;
  /** Playback's screens: the camera's, drawn larger. */
  picture: Rect | null;
  editor: Rect | null;
  keys: Rect;
}

/** The panes of a device's window. An upright window shows the picture over
 * the Collection and gives the editor the window; a desktop keeps the
 * Collection beside the editor; a tablet's editor slides in over it. */
export function deskLayout(device: Device, window: ScreenSize, editing: boolean): DeskLayout {
  const scale = textScale(window);
  const { w, h } = window;
  if (h > w) {
    if (editing)
      return {
        scale,
        collection: null,
        picture: null,
        editor: { x: 0, y: 0, w, h: h - KEY_BAR },
        keys: { x: 0, y: h - KEY_BAR, w, h: KEY_BAR },
      };
    const ph = Math.round((w * 2) / 3);
    return {
      scale,
      collection: { x: 0, y: ph + KEY_BAR, w, h: h - ph - KEY_BAR },
      picture: { x: 0, y: 0, w, h: ph },
      editor: null,
      keys: { x: 0, y: ph, w, h: KEY_BAR },
    };
  }
  const c = Math.round(COLLECTION_W * scale);
  const main = { x: c, y: 0, w: w - c, h: h - KEY_BAR };
  const keys = { x: c, y: h - KEY_BAR, w: w - c, h: KEY_BAR };
  const collection = { x: 0, y: 0, w: c, h };
  if (!editing) return { scale, collection, picture: main, editor: null, keys };
  if (device === 'desktop') return { scale, collection, picture: null, editor: main, keys };
  return {
    scale,
    collection: null,
    picture: null,
    editor: { x: 0, y: 0, w, h: h - KEY_BAR },
    keys: { x: 0, y: h - KEY_BAR, w, h: KEY_BAR },
  };
}

/** A pane's size in screen pixels. */
export const paneScreen = (pane: Rect, scale: number): ScreenSize => ({
  w: Math.round(pane.w / scale),
  h: Math.round(pane.h / scale),
});
