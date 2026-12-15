import { readdir, readFile } from 'node:fs/promises';
import { expect, test } from 'vite-plus/test';
import { cameraIllustrations } from '../scripts/camera-illustrations/draw';
import generations from '../devices/generations.generated.json';

test('the camera drawings match their sources and cover every processor group', async () => {
  const output = new URL('../src/ui/camera-illustrations/', import.meta.url);
  const drawings = [...cameraIllustrations()];
  const models = new Set(drawings.map((item) => item.model));
  for (const group of generations.flat())
    for (const model of group.models) expect(models, model).toContain(model);
  expect((await readdir(output)).filter((name) => name.endsWith('.svg')).sort()).toEqual(
    drawings.map((item) => item.filename).sort(),
  );
  for (const { filename, svg } of drawings) {
    expect(
      await readFile(new URL(filename, output), 'utf8'),
      'Run node scripts/camera-illustrations/generate.ts to refresh ' + filename,
    ).toBe(svg);
  }
});
