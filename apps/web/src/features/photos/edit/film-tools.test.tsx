// @vitest-environment jsdom
import { createSignal, flush } from 'solid-js';
import { expect, test } from 'vite-plus/test';

import { createScreens } from '../../../design/kit/screens';
import type { Film } from './develop/model';
import { filmToolScreen, toolEdited, type FilmToolContext } from './film-tools';
import { filmOf } from './picture';

const stock = filmOf('provia');

function context(): [FilmToolContext, () => Film] {
  const [film, setFilm] = createSignal<Film>(stock);
  return [
    {
      screens: undefined as never,
      film,
      stock: () => stock,
      set: setFilm,
      shot: () => ({ photo: '', zoom: 1, x: 0.5, y: 0.5 }),
    },
    film,
  ];
}

test('OK on the color wheel adjusts it: ◀▶ turn hue, ▲▼ saturation; OK is done', () => {
  const [c, film] = context();
  const screens = createScreens((s) => filmToolScreen('color', { ...c, screens: s }));
  expect(toolEdited('color', film(), stock)).toBe(false);
  const press = (key: Parameters<typeof screens.press>[0]) => {
    screens.press(key);
    flush();
  };
  press('ok');
  screens.press('right');
  flush();
  expect(film().hue).toBe((stock.hue + 5) % 360);
  screens.press('up');
  flush();
  expect(film().saturation).toBe(Math.min(100, stock.saturation + 5));
  expect(toolEdited('color', film(), stock)).toBe(true);
  /* Done: ▼ leaves the wheel for the SATURATION row, and ▶ steps it. */
  press('ok');
  press('down');
  press('right');
  expect(film().saturation).toBe(Math.min(100, stock.saturation + 10));
  /* Other tools' values are untouched. */
  expect(toolEdited('curve', film(), stock)).toBe(false);
  expect(toolEdited('mix', film(), stock)).toBe(false);
  expect(toolEdited('bands', film(), stock)).toBe(false);
});

test('each tool opens as a narrow sheet', () => {
  for (const tool of ['curve', 'color', 'mix', 'bands'] as const) {
    const [c] = context();
    const screens = createScreens((s) => filmToolScreen(tool, { ...c, screens: s }));
    expect(screens.top().width).toBe(360);
  }
});
