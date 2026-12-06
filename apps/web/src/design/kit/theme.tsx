import { createContext, useContext } from 'solid-js';
import type { JSX } from '@solidjs/web';

import {
  GLASS_DEFAULT,
  THEMES,
  themeDeclarations,
  type GlassDials,
  type Theme,
  type ThemeId,
} from '../themes';
import { CAMERA_SCREEN, Screen } from './screen';
import './kit.css';

/** The theme the kit's drawings read. */
const KitTheme = createContext<() => Theme>(() => THEMES.black);

export const useTheme = () => useContext(KitTheme);

/** The camera's 720 by 480 screen in a theme, with the accent of the mode in
 * use. Every drawing inside reads the theme's values. */
export function ThemedScreen(props: {
  theme: ThemeId;
  accent: string;
  glass?: GlassDials;
  class?: string;
  /** The screen's size in screen pixels; the camera's 720 by 480 when absent. */
  size?: { w: number; h: number };
  children: JSX.Element;
}) {
  const theme = () => THEMES[props.theme];
  const screen = () => props.size ?? CAMERA_SCREEN;
  const size = () => (props.size ? `width: ${props.size.w}px; height: ${props.size.h}px;` : '');
  return (
    <KitTheme value={theme}>
      <div
        class={`fm-screen k-screen k-theme-${props.theme} ${theme().square ? 'k-square' : ''} ${props.class ?? ''}`}
        style={`${themeDeclarations(props.theme, props.accent, props.glass ?? GLASS_DEFAULT)} ${size()}`}
      >
        <Screen value={screen}>{props.children}</Screen>
      </div>
    </KitTheme>
  );
}

/** A pane of a larger display in a theme: the room its parent gives it,
 * drawn with the same table as the camera's screen. */
export function ThemedPane(props: {
  theme: ThemeId;
  accent: string;
  class?: string;
  children: JSX.Element;
}) {
  const theme = () => THEMES[props.theme];
  return (
    <KitTheme value={theme}>
      <div
        class={`fm-screen k-pane k-theme-${props.theme} ${theme().square ? 'k-square' : ''} ${props.class ?? ''}`}
        style={themeDeclarations(props.theme, props.accent, GLASS_DEFAULT)}
      >
        {props.children}
      </div>
    </KitTheme>
  );
}
