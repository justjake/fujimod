/* The screen the editor draws on, in screen pixels: the camera's 720 by 480,
   or a pane of a larger display. The rail and the tools column keep their
   widths; the picture takes the rest. */
import { createContext, useContext } from 'solid-js';

import { PICTURE_LEFT } from './model';

export interface ScreenSize {
  w: number;
  h: number;
}

export const CAMERA_SCREEN: ScreenSize = { w: 720, h: 480 };

export const EditorScreen = createContext<() => ScreenSize>(() => CAMERA_SCREEN);

export const useScreen = () => useContext(EditorScreen);

/** The picture's width beside the column. */
export const pictureWidth = (screen: ScreenSize) => screen.w - PICTURE_LEFT;

/** Where a compare split, a fraction of the picture from its left edge, falls
 * on the screen. */
export const splitX = (screen: ScreenSize, left: number, split: number) =>
  left + split * (screen.w - left);
