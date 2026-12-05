import { expect, test } from 'vite-plus/test';

import {
  FULL_CROP,
  PHOTO_H,
  PHOTO_W,
  adjusted,
  cropRatio,
  inside,
  isFullFrame,
  moved,
  scaled,
  straightened,
  withAspect,
} from './crop';

test('an aspect takes the largest crop of its shape on the photo', () => {
  const square = withAspect(FULL_CROP, '1:1');
  expect(cropRatio(square)).toBeCloseTo(1, 5);
  expect(square.h).toBeCloseTo(1, 5);
  expect(square.w * PHOTO_W).toBeCloseTo(PHOTO_H, 3);
  const pano = withAspect(FULL_CROP, '65:24');
  expect(cropRatio(pano)).toBeCloseTo(65 / 24, 5);
  expect(pano.w).toBeCloseTo(1, 5);
  expect(isFullFrame(square)).toBe(false);
  expect(isFullFrame(FULL_CROP)).toBe(true);
});

test('a crop never leaves the photo: moves stop at the edge, scaling and straightening shrink it', () => {
  const square = withAspect(FULL_CROP, '1:1');
  /* A square on a 3:2 photo moves sideways but not up. */
  expect(moved(square, 0.1, 0).x).toBeCloseTo(0.6, 5);
  expect(moved(square, 0, 0.1).y).toBeCloseTo(square.y, 4);
  /* A drag past an edge goes up to it and keeps the move along it. */
  const past = moved(square, 0.5, 0.1);
  expect(past.x).toBeCloseTo(0.5 + (1 - square.w) / 2, 4);
  expect(past.y).toBeCloseTo(square.y, 4);
  expect(scaled(square, 2)).toEqual(square);
  const smaller = scaled(square, 0.5);
  expect(smaller.w).toBeCloseTo(square.w / 2, 5);
  expect(cropRatio(smaller)).toBeCloseTo(1, 5);

  const tilted = straightened(FULL_CROP, 10);
  expect(tilted.angle).toBe(10);
  expect(inside(tilted)).toBe(true);
  expect(tilted.w).toBeLessThan(1);
  expect(cropRatio(tilted)).toBeCloseTo(3 / 2, 5);
  expect(straightened(FULL_CROP, 80).angle).toBe(45);
});

test('a quarter turn turns the shape of the crop', () => {
  expect(cropRatio({ ...FULL_CROP, turns: 1 })).toBeCloseTo(2 / 3, 5);
  expect(cropRatio({ ...FULL_CROP, turns: 2 })).toBeCloseTo(3 / 2, 5);
});

test('the front dial straightens a fixed shape and sets a FREE crop’s height', () => {
  expect(adjusted(FULL_CROP, 'front+', false).angle).toBe(0.5);
  const free = { ...scaled(FULL_CROP, 0.5), aspect: 'free' as const };
  const taller = adjusted(free, 'front+', false);
  expect(taller.angle).toBe(0);
  expect(taller.h).toBeGreaterThan(free.h);
  expect(taller.w).toBeCloseTo(free.w, 5);
});
