import { describe, expect, it } from 'vite-plus/test';

import { PlaybackEngine } from '../engine';
import { dayOf } from '../sample-card';
import {
  chosenFrames,
  collection,
  erase,
  folders,
  moveTo,
  nextFolder,
  pick,
  placeCount,
  recentEdits,
  reject,
  select,
} from './library';

const library = () => new PlaybackEngine();

describe('collection', () => {
  it('shows every frame once, newest session first, with groups stacked', () => {
    const lib = library();
    const bands = collection(lib, { kind: 'all' }, 'newest');
    const tiles = bands.flatMap((b) => b.tiles);
    const frames = tiles.flatMap((t) => t.frames);
    expect(new Set(frames).size).toBe(lib.live().length);
    expect(tiles.some((t) => t.stack)).toBe(true);
    expect(bands.every((b) => b.head)).toBe(true);
    const oldest = collection(lib, { kind: 'all' }, 'oldest');
    expect(oldest[0].head).toBe(bands.at(-1)?.head);
  });

  it('sorts by file number without headers', () => {
    const [band] = collection(library(), { kind: 'all' }, 'number');
    expect(band.head).toBeNull();
    const nos = band.tiles.map((t) => t.photo.no);
    expect(nos).toEqual([...nos].sort((a, b) => a - b));
  });

  it('groups by rating, highest first, frame by frame', () => {
    const lib = library();
    lib.live()[0].rating = 5;
    const bands = collection(lib, { kind: 'all' }, 'rating');
    expect(bands[0].head).toBe('★★★★★');
    expect(bands.flatMap((b) => b.tiles).every((t) => !t.stack)).toBe(true);
  });

  it('shows a group frame by frame when flat', () => {
    const lib = library();
    const flat = collection(lib, { kind: 'all' }, 'newest', true).flatMap((b) => b.tiles);
    expect(flat.every((t) => !t.stack)).toBe(true);
    expect(flat).toHaveLength(lib.live().length);
  });

  it('holds a day and the rejects', () => {
    const lib = library();
    const day = dayOf(lib.live()[0].abs);
    const photos = lib.live().filter((p) => dayOf(p.abs) === day);
    expect(placeCount(lib, { kind: 'day', day })).toBe(photos.length);
    expect(placeCount(lib, { kind: 'rejects' })).toBe(lib.live().filter((p) => p.rejected).length);
  });

  it('PICKS holds the picked frames', () => {
    const lib = library();
    const picked = lib.live().filter((p) => p.picked).length;
    expect(placeCount(lib, { kind: 'picks' })).toBe(picked);
    const tiles = collection(lib, { kind: 'picks' }, 'newest').flatMap((b) => b.tiles);
    expect(tiles.every((t) => t.photo.picked)).toBe(true);
  });

  it('moves frames to a new folder', () => {
    const lib = library();
    const next = nextFolder(lib, []);
    expect(next).toBe(101);
    const [a, b] = lib.live();
    moveTo([a, b], next);
    expect(folders(lib, []).find((f) => f.folder === 101)?.count).toBe(2);
    expect(placeCount(lib, { kind: 'folder', folder: 101 })).toBe(2);
    expect(folders(lib, [102]).map((f) => f.folder)).toEqual([100, 101, 102]);
  });

  it('lists saved versions, the latest edit first', () => {
    const lib = library();
    const [a, b] = lib.live();
    const version = (editedAt?: number) => ({ ...a.versions?.[0], editedAt }) as never;
    a.versions = [version(), version(10)];
    b.versions = [version(), version(20), version(30)];
    expect(recentEdits(lib).map((t) => [t.photo.no, t.version])).toEqual([
      [b.no, 2],
      [b.no, 1],
      [a.no, 1],
    ]);
    /* The JPEG an edit wrote is not listed again. */
    const [, , c] = lib.live();
    c.versions = b.versions;
    c.sourcePhotoNo = b.no;
    expect(recentEdits(lib)).toHaveLength(3);
  });
});

describe('selection', () => {
  const tiles = collection(library(), { kind: 'all' }, 'number')[0].tiles;
  const keys = tiles.map((t) => t.key);

  it('chooses one, extends a range and toggles', () => {
    const one = select(tiles, new Set(), null, keys[1], 'one');
    expect([...one]).toEqual([keys[1]]);
    const range = select(tiles, one, keys[1], keys[4], 'range');
    expect([...range].sort()).toEqual(keys.slice(1, 5).sort());
    const less = select(tiles, range, keys[1], keys[2], 'toggle');
    expect(less.has(keys[2])).toBe(false);
    expect(less.size).toBe(3);
  });

  it('acts on every frame of a chosen stack', () => {
    const stack = tiles.find((t) => t.stack);
    if (!stack) throw new Error('no stack');
    expect(chosenFrames(tiles, new Set([stack.key]))).toHaveLength(stack.frames.length);
  });
});

describe('actions', () => {
  it('picks, then clears the pick when all are picked', () => {
    const [a, b] = library().live();
    a.picked = true;
    b.picked = false;
    pick([a, b]);
    expect([a.picked, b.picked]).toEqual([true, true]);
    pick([a, b]);
    expect([a.picked, b.picked]).toEqual([false, false]);
  });

  it('a reject clears the pick', () => {
    const [a] = library().live();
    a.picked = true;
    reject([a]);
    expect([a.rejected, a.picked]).toEqual([true, false]);
  });

  it('erases all but protected frames', () => {
    const [a, b] = library().live();
    a.protect = true;
    b.protect = false;
    expect(erase([a, b])).toEqual({ erased: 1, kept: 1 });
    expect([a.erased, b.erased]).toEqual([false, true]);
  });
});
