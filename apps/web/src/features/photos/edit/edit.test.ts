import { expect, test } from 'vite-plus/test';

import {
  FULL_CROP,
  asShot,
  sameEdit,
  PHOTO_H,
  PHOTO_W,
  cropRatio,
  inside,
  isFullFrame,
  moved,
  scaled,
  straightened,
  withAspect,
} from './edit';
import { buildSampleCard } from '../playback/sample-card';

const FULL_EDIT = asShot(buildSampleCard().photos[0]);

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
  expect(moved(square, 0, 0.1)).toEqual(square);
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

test('equal edits are the same however their fields were ordered', () => {
  const a = { ...FULL_EDIT, look: undefined };
  const b = {
    output: { lmo: 0, space: 0, quality: 0, size: 0, type: 0 },
    crop: FULL_CROP,
    push: FULL_EDIT.push,
    recipe: FULL_EDIT.recipe,
    film: FULL_EDIT.film,
  };
  expect(sameEdit(a, b)).toBe(true);
  expect(sameEdit(a, { ...b, push: b.push + 1 })).toBe(false);
});
