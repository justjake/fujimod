import { bodyPages } from '../bodies/routes';
import { render } from '@solidjs/web';
import { flush } from 'solid-js';
import { afterEach, expect, test } from 'vite-plus/test';
import generations from '../../devices/generations.generated.json';
import releaseBodies from '../../devices/release-bodies.generated.json';
import { started } from './camera-progress';
import { cameraProgress, progressDocuments } from './catalog-progress';
import { CameraTable } from './cameras';

let dispose: (() => void) | undefined;
afterEach(() => {
  dispose?.();
  document.body.replaceChildren();
});

function homepageTable() {
  const host = document.createElement('div');
  document.body.append(host);
  dispose = render(
    () => (
      <CameraTable
        columns={generations}
        allBodies
        progress={cameraProgress}
        nextRelease={new Set(releaseBodies)}
      />
    ),
    host,
  );
  flush();
  return host;
}

test('the homepage reads every progress document in the catalog', () => {
  expect(progressDocuments.length).toBeGreaterThan(0);
  for (const document of progressDocuments)
    expect(cameraProgress[document.model], document.firmware_id).toBeDefined();
});

test('the homepage draws a progress row for every started model in the catalog', () => {
  const host = homepageTable();
  const rows = new Set(
    [...host.querySelectorAll('.progress-row .name')].map((name) => name.textContent),
  );
  const notStarted = new Set(
    [...host.querySelectorAll('.rest span')].map((name) => name.textContent),
  );
  const startedModels = Object.values(cameraProgress)
    .filter(started)
    .map((document) => document.model);
  expect(startedModels.length).toBeGreaterThan(0);
  for (const model of startedModels) {
    expect(rows, model).toContain(model);
    expect(notStarted, model).not.toContain(model);
  }
});

test('X-Processor 5 bodies with recorded progress are listed as started', () => {
  const xp5 = generations.flat().find((group) => group.name === 'X-Processor 5')!;
  const host = homepageTable();
  const recorded = xp5.models.filter((model) => cameraProgress[model]);
  expect(recorded).toEqual(expect.arrayContaining(['X-T5', 'X100VI', 'X-M5']));
  for (const model of recorded) {
    expect(started(cameraProgress[model]!), model).toBe(true);
    expect(host.querySelector(`[aria-label="${model} progress"]`), model).not.toBeNull();
  }
});

test('GFX bodies are grouped by their catalog processor', () => {
  const group = (name: string) => generations.flat().find((entry) => entry.name === name)!;
  expect(group('X-Processor Pro').models).toEqual(expect.arrayContaining(['GFX 50R', 'GFX 50S']));
  expect(group('X-Processor 4').models).toContain('GFX100S');
  expect(group('X-Processor 5').models).toContain('GFX100RF');
});

test('every started model is listed, under its processor group or Other cameras', () => {
  const host = homepageTable();
  for (const document of Object.values(cameraProgress).filter(started))
    expect(
      host.querySelector(`[aria-label^="${document.model} progress"]`),
      document.model,
    ).not.toBeNull();
});

test('every body the next release ships is outlined in the homepage table', () => {
  const shipped = Object.values(cameraProgress).filter((document) =>
    releaseBodies.includes(document.firmware_id),
  );
  expect(shipped.map((document) => document.firmware_id).sort()).toEqual([...releaseBodies].sort());
  const host = homepageTable();
  const outlined = [...host.querySelectorAll('.progress-row.next-release .name')].map(
    (name) => name.textContent,
  );
  expect(outlined.sort()).toEqual(shipped.map((document) => document.model).sort());
});

test('every listed camera gets its own decorative drawing, including models with spaces', () => {
  const host = homepageTable();
  for (const model of generations.flat().flatMap((group) => group.models)) {
    const filename = model.replaceAll(' ', '-') + '.generated.svg';
    const image = host.querySelector<HTMLImageElement>(`img[src*="/${filename}"]`);
    expect(image?.getAttribute('alt'), model).toBe('');
    expect(image?.closest('a')?.getAttribute('href'), model).toBe(
      '/bodies/' + model.toLowerCase().replaceAll(' ', '-') + '/',
    );
    expect(image?.closest('.progress-row, .rest span')?.textContent, model).toContain(model);
  }
});

test('all illustrated bodies are discoverable from the homepage including ungrouped models', () => {
  const host = homepageTable();
  const links = [...host.querySelectorAll('a.camera-illustration')].map(
    (a) => a.getAttribute('href') ?? '',
  );
  expect(links.sort()).toEqual(bodyPages.map((b) => b.path).sort());
});
