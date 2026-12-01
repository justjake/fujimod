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
  children: JSX.Element;
}) {
  const theme = () => THEMES[props.theme];
  return (
    <KitTheme value={theme}>
      <div
        class={`fm-screen k-screen k-theme-${props.theme} ${theme().square ? 'k-square' : ''} ${props.class ?? ''}`}
        style={themeDeclarations(props.theme, props.accent, props.glass ?? GLASS_DEFAULT)}
      >
        {props.children}
      </div>
    </KitTheme>
  );
}
