import { expect, test } from 'vite-plus/test';
import { actualScreenSize } from './screen-size';

test('a 3-inch 3:2 screen is about 2.5 by 1.66 inches', () => {
  const { width, height } = actualScreenSize(100, 3 / 2, 3);
  expect(width).toBeCloseTo(249.6, 1);
  expect(height).toBeCloseTo(166.4, 1);
  expect(Math.hypot(width, height)).toBeCloseTo(300, 6);
});
