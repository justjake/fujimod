import { expect, test } from 'vite-plus/test';
import firmwareVersions from '../../../../catalog/firmware-versions.generated.json';
import generations from '../../devices/generations.generated.json';
import { manualPageAt } from '../docs/manual-data';
import { pageMetadata } from '../page-metadata';
import {
  bodyAt,
  bodyPages,
  bodyPath,
  latestReleasePath,
  requestedBodies,
  setReleaseBodies,
} from './routes';
import { features, bodyFeatures } from './features';

test('every firmware and camera group has a unique illustrated body route', () => {
  expect(new Set(bodyPages.map((b) => b.path)).size).toBe(bodyPages.length);
  for (const model of [
    ...firmwareVersions.releases.map((r) => r.product),
    ...generations.flat().flatMap((g) => g.models),
  ]) {
    const path = bodyPath(model);
    const release = new URL(latestReleasePath(model), 'https://fujimod.com');
    expect(release.pathname).toBe('/releases/latest/');
    expect(
      requestedBodies(
        release.searchParams,
        bodyPages.map((b) => b.model),
      ),
    ).toEqual([model]);
    expect(bodyAt(path)?.model).toBe(model);
    expect(bodyAt(path.slice(0, -1))).toBe(bodyAt(path));
    expect(pageMetadata(path).title).toBe(model + ' · Fujimod');
  }
  expect(bodyAt('/bodies/x70')?.model).toBe('X70');
  expect(bodyAt('/bodies/x-t5/')?.model).toBe('X-T5');
  expect(bodyAt('/bodies/x-t30-ii')?.model).toBe('X-T30 II');
  expect(bodyAt('/bodies/xq1')).not.toBe(bodyAt('/bodies/xq2'));
  expect(bodyAt('/bodies/unknown')).toBeUndefined();
  expect(bodyAt('/bodies/x70/settings')).toBeUndefined();
});

test('release links round trip multiple models, reject partial matches and preserve other parameters', () => {
  const models = ['X70', 'X-E2S'];
  expect(latestReleasePath(...models)).toBe('/releases/latest/?body=x70&body=xe2s');
  const params = new URLSearchParams('body=x70&body=x70&body=xe2s&view=notes');
  expect(requestedBodies(params, models)).toEqual(models);
  expect(requestedBodies(params, ['X70'])).toBeUndefined();
  setReleaseBodies(params, ['X-E2S']);
  expect(params.toString()).toBe('view=notes&body=xe2s');
  expect(latestReleasePath()).toBe('/releases/latest/');
});

test('each feature leads to an existing chapter and any named section exists', () => {
  for (const feature of features) {
    expect(feature.href, feature.id).toBeTruthy();
    const [page, anchor] = feature.href!.split('#');
    const chapter = manualPageAt(page);
    expect(chapter, feature.id).toBeDefined();
    if (anchor)
      expect(
        chapter?.sections.some((s) => s.anchor === anchor),
        feature.id,
      ).toBe(true);
  }
});

test('the download list follows the release manifest, independently of development progress', () => {
  const rows = bodyFeatures(['film-sims', 'clarity', 'sd-boot-v2-runtime'], {
    firmware_id: 'example',
    model: 'Example',
    version: '1.00',
    facts: null,
    boot_rom: null,
    stock: {},
    mods: { 'film-sims': 'pass', halation: 'pass', 'software-nd': 'not-run' },
    tracks: [
      {
        id: 'fujimod',
        title: 'Fujimod',
        phase: 'mods',
        stages: [],
        steps: [
          {
            id: 'mod-build/film-grain',
            label: 'Film Grain',
            stage: 'mod-build',
            result: 'pass',
            passed: 1,
            total: 1,
          },
          {
            id: 'mod-build/recipes',
            label: 'Recipes',
            stage: 'mod-build',
            result: 'fail',
            passed: 0,
            total: 1,
          },
        ],
      },
    ],
  });
  expect(
    rows
      .filter((f) => f.released)
      .map((f) => f.id)
      .sort(),
  ).toEqual(['boot_confirmation', 'clarity', 'film_simulation']);
  expect(
    rows
      .filter((f) => !f.released)
      .map((f) => f.id)
      .sort(),
  ).toEqual(['film_grain', 'halation']);
  expect(bodyFeatures([])).toEqual([]);
});
