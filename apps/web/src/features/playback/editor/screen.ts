/* Where the editor puts its picture and its tools on a screen of any size.
   On a wide screen the rail and the tools column keep the camera's widths
   and the picture takes the rest beside them; on a tall one the picture
   sits above them and the column takes the width. */
import type { ScreenSize } from '../../../design/kit/screen';
import { PHOTO_H, PHOTO_W } from './crop';
import { PICTURE_LEFT, RAIL, SCROLLER } from './model';

/** A sheet's left edge on the camera's screen. */
const SHEET_LEFT = 100;

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface EditorLayout {
  /** The picture above the tools, on a screen taller than it is wide. */
  stacked: boolean;
  /** The tools column's width right of the rail: the camera's beside the
   * picture, the screen's width when stacked. */
  column: number;
  /** The picture the tools leave in view. */
  view: Rect;
  /** Where the whole photo fits. On a screen whose room beside the column is
   * half the screen or less, as on the camera's, the photo fills the screen
   * and the column floats over it. */
  fit: Rect;
  /** The rail and the tools column: their top and height. */
  tools: { y: number; h: number };
}

/** The editor's layout; with the column hidden the picture takes the screen.
 * On a tall screen the picture grows by `foot` to keep a band below the
 * photo clear, as the crop keeps the chips off its handles. */
export function editorLayout(screen: ScreenSize, columnHidden: boolean, foot = 0): EditorLayout {
  const whole = { x: 0, y: 0, w: screen.w, h: screen.h };
  if (screen.h > screen.w) {
    const h = columnHidden ? screen.h : Math.round((screen.w * PHOTO_H) / PHOTO_W) + foot;
    const view = { x: 0, y: 0, w: screen.w, h };
    return {
      stacked: true,
      column: screen.w - RAIL,
      view,
      fit: view,
      tools: { y: h, h: screen.h - h },
    };
  }
  const left = columnHidden ? 0 : PICTURE_LEFT;
  const view = { x: left, y: 0, w: screen.w - left, h: screen.h };
  return {
    stacked: false,
    column: SCROLLER,
    view,
    fit: view.w > screen.w / 2 ? view : whole,
    tools: { y: 0, h: screen.h },
  };
}

/** Where the editor's sheets slide in: from the camera's left margin to
 * the screen's right edge while the column floats over the photo, else over
 * the tools column, beside the rail, leaving the picture in view. */
export function sheetArea(screen: ScreenSize): Rect {
  const l = editorLayout(screen, false);
  if (sheetPushesBack(screen))
    return { x: SHEET_LEFT, y: 0, w: screen.w - SHEET_LEFT, h: screen.h };
  return { x: RAIL, y: l.tools.y, w: l.column, h: l.tools.h };
}

/** Whether a sheet pushes the editor back, as the camera's menus do: only
 * where it covers the photo, while the column floats over it. */
export function sheetPushesBack(screen: ScreenSize): boolean {
  const l = editorLayout(screen, false);
  return !l.stacked && l.fit.x === 0 && l.fit.w === screen.w;
}

/** Where a compare split, a fraction of the view from its left edge, falls. */
export const splitAt = (view: Rect, split: number) => view.x + split * view.w;
