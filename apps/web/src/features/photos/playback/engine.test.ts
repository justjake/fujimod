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

/** Where single view stands. */
const level = (e: PlaybackEngine) =>
  e.st.view === 'qpage'
    ? e.st.qRateOnly
      ? 'rating'
      : 'actions'
    : e.st.view === 'stack'
      ? 'burst grid'
      : e.st.disp === 2
        ? `info ${e.st.infoPage + 1}`
        : e.st.disp === 1
          ? 'clean'
          : e.st.inGroup
            ? 'strip'
            : 'photo';

const press = (e: PlaybackEngine, k: Parameters<PlaybackEngine['press']>[0], n: number) => {
  const seen: string[] = [];
  for (let i = 0; i < n; i++) {
    e.press(k);
    seen.push(level(e));
  }
  return seen;
};

const burstCover = (e: PlaybackEngine) => {
  const cover = e.live().find((p) => p.type !== 'movie' && p.group && e.gOn(p.group));
  if (!cover?.group) throw new Error('the sample shots hold no burst');
  return cover;
};

test('▲ opens a burst: its strip, then its grid; ▼ and DISP/BACK step back out', () => {
  const e = make();
  e.st.photo = burstCover(e);
  expect(press(e, 'up', 2)).toEqual(['strip', 'burst grid']);
  expect(press(e, 'back', 2)).toEqual(['strip', 'photo']);
  press(e, 'up', 2);
  /* ▼ leaves the grid from its last row. */
  for (let i = 0; i < 8; i++) e.press('down');
  expect(press(e, 'down', 1)).toEqual(['photo']);
});

test('in a burst ◀▶ stop at its first and last frame', () => {
  const e = make();
  const cover = burstCover(e);
  const frames = e.gFrames(cover.group!);
  e.st.photo = frames[0];
  e.press('up');
  e.press('left');
  expect(e.st.photo).toBe(frames[0]);
  for (let i = 0; i < frames.length + 2; i++) e.press('right');
  expect(e.st.photo).toBe(frames.at(-1));
});

test('DISP/BACK cycles as stock: photo, clean, info, rating, photo; ▲▼ turn the info pages', () => {
  const e = make();
  const p = e.live().find((x) => x.type !== 'movie' && !x.group);
  if (!p) throw new Error('the sample shots hold no single photo');
  e.st.photo = p;
  p.rating = 0;
  expect(press(e, 'back', 2)).toEqual(['clean', 'info 1']);
  expect(press(e, 'up', 3)).toEqual(['info 2', 'info 3', 'info 3']);
  expect(press(e, 'down', 1)).toEqual(['info 2']);
  expect(press(e, 'back', 1)).toEqual(['rating']);
  e.press('right');
  e.press('right');
  expect(p.rating).toBe(2);
  expect(press(e, 'back', 1)).toEqual(['photo']);
});

test('MENU/OK raises THIS FRAME, on a burst too; MENU in it opens the playback menu', () => {
  const e = make();
  e.st.photo = burstCover(e);
  e.press('ok');
  expect(level(e)).toBe('actions');
  expect(e.drawerGroup()).toBe(e.st.photo?.group);
  const menu = e.qRows(e.st.photo!).findIndex((r) => r.a === 'menu');
  for (let i = 0; i < menu; i++) e.press('right');
  e.press('ok');
  expect(e.st.view).toBe('lib');
  expect(e.st.lib.tab).toBe(4);
});

test('the front dial changes the picture, also with the drawer up', () => {
  const e = make();
  const first = e.st.photo;
  e.press('fr');
  const second = e.st.photo;
  expect(second).not.toBe(first);
  e.press('fl');
  expect(e.st.photo).toBe(first);
  e.press('ok');
  expect(e.st.view).toBe('qpage');
  e.press('fr');
  expect(e.st.view).toBe('qpage');
  expect(e.st.photo).toBe(second);
});

test('zooming out of an open burst shows its grid before the library', () => {
  const e = make();
  e.st.photo = burstCover(e);
  e.press('up');
  e.press('rl');
  expect(e.st.view).toBe('stack');
  e.press('rl');
  expect(e.st.view).toBe('lib');
});

test('Q opens the editor on the frame', () => {
  const e = make();
  const edited: string[] = [];
  e.onEdit = (p) => edited.push(String(p.no));
  e.press('q');
  expect(edited).toEqual([String(e.st.photo?.no)]);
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
