/* The size of the screen a kit page draws on, in screen pixels: the camera's
   720 by 480, or a pane of a larger display. ThemedScreen provides it. */
import { createContext, useContext } from 'solid-js';

export interface ScreenSize {
  w: number;
  h: number;
}

export const CAMERA_SCREEN: ScreenSize = { w: 720, h: 480 };

export const Screen = createContext<() => ScreenSize>(() => CAMERA_SCREEN);

export const useScreen = () => useContext(Screen);
