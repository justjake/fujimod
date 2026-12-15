import { existsSync } from 'node:fs';
import { join } from 'node:path';
import { expect, test } from 'vite-plus/test';
import { destination, study } from './study';

test('the companion walkthrough links to local screens and complete captures', () => {
  const assets = join(import.meta.dirname, '../../../../public/docs/design/app');
  const sheets = new Set<string>();
  for (const { sheet, count, rows } of Object.values(study.images)) {
    expect(sheet).toMatch(/^[0-9a-f]{12}$/);
    sheets.add(sheet);
    expect(rows).toHaveLength(19);
    expect(rows.every((n) => Number.isInteger(n) && n >= 0 && n < count)).toBe(true);
  }
  for (const sheet of sheets) expect(existsSync(join(assets, sheet + '.webp'))).toBe(true);
  for (const screen of Object.values(study.screens)) {
    for (const panel of Object.values(screen)) expect(study.regions[panel]).toBeDefined();
  }
  for (const region of study.regions) {
    for (const { image, left, top, height } of region.captures) {
      expect(study.images[image]).toBeDefined();
      expect(top >= 0 && top + height <= 874 && left >= 0 && left + region.width <= 402).toBe(true);
    }
    for (const { to } of region.links) {
      const target = destination(to);
      expect(to).toBe(target.mode ? target.mode + '-' + target.key : target.key);
      if (target.mode === 'models' || target.mode === 'halation') expect(target.menu).toBeDefined();
    }
  }
});

test('the main tabs and shared custom settings can be opened directly', () => {
  for (const key of ['camera', 'rec', 'review', 'settings', 'library', 'look7', 'diff00']) {
    expect(study.screens[key]).toBeDefined();
    expect(destination(key).key).toBe(key);
  }
  expect(destination('models-create').menu).toBe(study.screens.create.models);
  expect(destination('unknown').key).toBe('camera');
});
