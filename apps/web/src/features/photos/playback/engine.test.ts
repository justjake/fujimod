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

/** Where single view stands in the ▲▼ stack. */
const level = (e: PlaybackEngine) =>
  e.st.view === 'qpage'
    ? 'actions'
    : e.st.disp === 2
      ? `info ${e.st.infoPage + 1}`
      : e.st.disp === 1
        ? 'clean'
        : e.st.inGroup
          ? 'burst'
          : 'photo';

test('▲▼ walk the stack: info pages, burst, photo, clean photo, actions', () => {
  const e = make();
  const cover = e.live().find((p) => p.type !== 'movie' && p.group && e.gOn(p.group));
  if (!cover?.group) throw new Error('the sample shots hold no burst');
  e.st.photo = cover;
  const walk = (k: 'up' | 'down', n: number) => {
    const seen: string[] = [];
    for (let i = 0; i < n; i++) {
      e.press(k);
      seen.push(level(e));
    }
    return seen;
  };
  expect(walk('up', 5)).toEqual(['burst', 'info 1', 'info 2', 'info 3', 'info 3']);
  expect(walk('down', 6)).toEqual(['info 2', 'info 1', 'burst', 'photo', 'clean', 'actions']);
  expect(walk('up', 2)).toEqual(['clean', 'photo']);

  /* A photo outside a burst goes straight from the photo to its info. */
  const single = e.live().find((p) => p.type !== 'movie' && !p.group);
  if (!single) throw new Error('the sample shots hold no single photo');
  e.st.photo = single;
  expect(walk('up', 1)).toEqual(['info 1']);

  /* DISP/BACK pops one level toward the photo. */
  e.press('back');
  expect(level(e)).toBe('photo');
});

test('MENU/OK enters a burst, then opens the playback menu; DISP/BACK leaves the burst', () => {
  const e = make();
  const cover = e.live().find((p) => p.type !== 'movie' && p.group && e.gOn(p.group));
  if (!cover?.group) throw new Error('the sample shots hold no burst');
  e.st.photo = cover;
  e.press('ok');
  expect(e.st.inGroup).toBe(cover.group);
  e.press('back');
  expect(e.st.inGroup).toBeNull();
  e.press('ok');
  e.press('ok');
  expect(e.st.view).toBe('lib');
  expect(e.st.lib.tab).toBe(4);
});

test('DISP/BACK on the photo opens the drawer on its stars; OK lowers it', () => {
  const e = make();
  const p = e.live().find((x) => x.type !== 'movie' && !x.group);
  if (!p) throw new Error('the sample shots hold no single photo');
  e.st.photo = p;
  p.rating = 0;
  e.press('back');
  expect(e.st.view).toBe('qpage');
  expect(e.st.qRate).toBe(true);
  e.press('up');
  e.press('up');
  e.press('right');
  e.press('down');
  expect(p.rating).toBe(2);
  e.press('ok');
  expect(e.st.view).toBe('single');
  expect(e.st.photo).toBe(p);
});

test('the front dial changes the picture, also with the drawer up', () => {
  const e = make();
  const first = e.st.photo;
  e.press('fr');
  const second = e.st.photo;
  expect(second).not.toBe(first);
  e.press('fl');
  expect(e.st.photo).toBe(first);
  e.press('down');
  e.press('down');
  expect(e.st.view).toBe('qpage');
  e.press('fr');
  expect(e.st.view).toBe('qpage');
  expect(e.st.photo).toBe(second);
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
