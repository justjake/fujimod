/* Where the editor puts its picture and its tools on a screen of any size.
   The rail and the tools column keep their widths; the picture takes the
   rest: beside the column on a wide screen, above it on a tall one. */
import type { ScreenSize } from '../../../design/kit/screen';
import { PHOTO_H, PHOTO_W } from './crop';
import { PICTURE_LEFT } from './model';

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface EditorLayout {
  /** The picture above the tools, on a screen taller than it is wide. */
  stacked: boolean;
  /** The picture the tools leave in view. */
  view: Rect;
  /** Where the whole photo fits. On a screen whose room beside the column is
   * half the screen or less, as on the camera's, the photo fills the screen
   * and the column floats over it. */
  fit: Rect;
  /** The rail and the tools column: their top and height. */
  tools: { y: number; h: number };
}

/** The editor's layout; with the column hidden the picture takes the screen. */
export function editorLayout(screen: ScreenSize, columnHidden: boolean): EditorLayout {
  const whole = { x: 0, y: 0, w: screen.w, h: screen.h };
  if (screen.h > screen.w) {
    const h = columnHidden ? screen.h : Math.round((screen.w * PHOTO_H) / PHOTO_W);
    const view = { x: 0, y: 0, w: screen.w, h };
    return { stacked: true, view, fit: view, tools: { y: h, h: screen.h - h } };
  }
  const left = columnHidden ? 0 : PICTURE_LEFT;
  const view = { x: left, y: 0, w: screen.w - left, h: screen.h };
  return {
    stacked: false,
    view,
    fit: view.w > screen.w / 2 ? view : whole,
    tools: { y: 0, h: screen.h },
  };
}

/** Where a compare split, a fraction of the view from its left edge, falls. */
export const splitAt = (view: Rect, split: number) => view.x + split * view.w;
