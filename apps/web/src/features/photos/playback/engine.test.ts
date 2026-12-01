// @vitest-environment jsdom
import { afterEach, expect, test } from 'vite-plus/test';

import { PlaybackEngine } from './engine';

let engine: PlaybackEngine | null = null;
afterEach(() => {
  engine?.unmount();
  engine = null;
});

const make = () => {
  engine = new PlaybackEngine();
  return engine;
};

test('a movie takes the stock keys: ▼ plays, ◀▶ set speed, MENU/OK shows volume, ▲ stops', () => {
  const e = make();
  const movie = e.live().find((p) => p.type === 'movie');
  if (!movie) throw new Error('the sample shots hold no movie');
  e.st.photo = movie;
  e.press('down');
  expect(e.st.movie.playing).toBe(true);
  e.press('right');
  expect(e.st.movie.speed).toBe(1);
  e.press('ok');
  expect(e.st.movie).toMatchObject({ playing: false, volume: true });
  const vol = e.st.movie.vol;
  e.press('down');
  expect(e.st.movie.vol).toBe(vol - 1);
  e.press('ok');
  expect(e.st.movie).toMatchObject({ playing: true, volume: false });
  e.press('down');
  expect(e.st.movie.playing).toBe(false);
  e.press('up');
  expect(e.st.movie).toMatchObject({ playing: false, t: 0, speed: 0 });
  expect(e.st.view).toBe('single');
});

test('▲ steps the photo information; ▼ opens and closes a burst; MENU/OK is always the menu', () => {
  const e = make();
  const steps: string[] = [];
  for (let i = 0; i < 5; i++) {
    e.press('up');
    steps.push(`${e.st.disp}${e.st.disp === 2 ? `:${e.st.infoPage}` : ''}`);
  }
  expect(steps).toEqual(['1', '2:0', '2:1', '2:2', '0']);

  const cover = e.live().find((p) => p.type !== 'movie' && p.group && e.gOn(p.group));
  if (!cover?.group) throw new Error('the sample shots hold no burst');
  e.st.photo = cover;
  e.press('down');
  expect(e.st.inGroup).toBe(cover.group);
  e.press('down');
  expect(e.st.inGroup).toBeNull();
  e.press('ok');
  expect(e.st.inGroup).toBe(cover.group);
  e.press('back');
  expect(e.st.inGroup).toBeNull();
  e.press('ok');
  e.press('ok');
  expect(e.st.view).toBe('lib');
  expect(e.st.lib.tab).toBe(4);
});

test('zooming out steps down the magnification before it reaches the grid', () => {
  const e = make();
  const photo = e.live().find((p) => p.type !== 'movie' && !p.group);
  if (!photo) throw new Error('the sample shots hold no single photo');
  e.st.photo = photo;
  e.press('rr');
  e.press('rr');
  e.press('rr');
  expect(e.st.zoom?.z).toBe(8);
  const seen: string[] = [];
  for (let i = 0; i < 4; i++) {
    e.press('rl');
    seen.push(e.st.view === 'zoom' ? `×${e.st.zoom?.z}` : e.st.view);
  }
  expect(seen).toEqual(['×4', '×2', 'single', 'lib']);
});

test('the rear dial zooms out from a photo to the grid and on to the calendar, and back in', () => {
  const e = make();
  e.press('rl');
  expect(e.st.view).toBe('lib');
  for (let i = 0; i < 8 && e.st.lib.tab === 0; i++) e.press('rl');
  expect(e.st.lib.tab).toBe(3);
  e.press('rr');
  expect(e.st.lib.tab).toBe(0);
  expect(e.st.view).toBe('lib');
});
