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

/** The legend's height on an upright window, in CSS pixels: a row of touch
 * targets. */
export const KEY_BAR = 52;

/** The frame's parts in the concept's pixels, at 1600 wide. */
const CONCEPT = { w: 1600, title: 38, legend: 34, sidebar: 206, inspector: 325, center: 560 };

export interface DeskLayout {
  /** Upright: the picture over the Collection, as on a phone. */
  stacked: boolean;
  /** The concept's pixels to CSS pixels, for the frame's own parts. */
  k: number;
  /** Screen pixels to CSS pixels, for the editor and the upright Collection. */
  scale: number;
  title: Rect | null;
  sidebar: Rect | null;
  /** The grid, the photo or the calendar; on an upright window, the photo. */
  center: Rect | null;
  inspector: Rect | null;
  /** The upright window's Collection under the photo. */
  collection: Rect | null;
  editor: Rect | null;
  legend: Rect;
}

/** The parts of a device's window. A landscape window is the concepts'
 * frame: a title bar, the places at the left, the grid, photo or calendar,
 * the inspector at the right when there is room, and the legend along the
 * foot. Editing, a desktop keeps the places beside the editor; a tablet's
 * editor takes the frame. An upright window shows the photo over the
 * Collection and gives the editor the window. */
export function deskLayout(device: Device, window: ScreenSize, editing: boolean): DeskLayout {
  const { w, h } = window;
  if (h > w) {
    const base = {
      stacked: true,
      k: 1,
      scale: textScale(window),
      title: null,
      sidebar: null,
      inspector: null,
    };
    if (editing)
      return {
        ...base,
        center: null,
        collection: null,
        editor: { x: 0, y: 0, w, h: h - KEY_BAR },
        legend: { x: 0, y: h - KEY_BAR, w, h: KEY_BAR },
      };
    const ph = Math.round((w * 2) / 3);
    return {
      ...base,
      center: { x: 0, y: 0, w, h: ph },
      collection: { x: 0, y: ph + KEY_BAR, w, h: h - ph - KEY_BAR },
      editor: null,
      legend: { x: 0, y: ph, w, h: KEY_BAR },
    };
  }
  const k = Math.max(0.9, w / CONCEPT.w);
  const t = Math.round(CONCEPT.title * k);
  const l = Math.max(40, Math.round(CONCEPT.legend * k));
  const side = Math.round(CONCEPT.sidebar * k);
  const body = h - t - l;
  const base = {
    stacked: false,
    k,
    scale: Math.max(1, w / 1440),
    title: { x: 0, y: 0, w, h: t },
    collection: null,
    legend: { x: 0, y: h - l, w, h: l },
  };
  if (editing) {
    const keep = device === 'desktop';
    return {
      ...base,
      sidebar: keep ? { x: 0, y: t, w: side, h: body } : null,
      center: null,
      inspector: null,
      editor: keep ? { x: side, y: t, w: w - side, h: body } : { x: 0, y: t, w, h: body },
    };
  }
  const insp = Math.round(CONCEPT.inspector * k);
  const room = w - side - insp >= CONCEPT.center * k;
  return {
    ...base,
    sidebar: { x: 0, y: t, w: side, h: body },
    center: { x: side, y: t, w: w - side - (room ? insp : 0), h: body },
    inspector: room ? { x: w - insp, y: t, w: insp, h: body } : null,
    editor: null,
  };
}

/** A pane's size in screen pixels. */
export const paneScreen = (pane: Rect, scale: number): ScreenSize => ({
  w: Math.round(pane.w / scale),
  h: Math.round(pane.h / scale),
});
