import { bodyId } from '../../src/ui/camera-views/specs.ts';
/** Export self-contained SVGs for use outside the website. */
import { readFile, mkdir, writeFile } from 'node:fs/promises';
import type { PhysicalControls } from 'fujimod';
import {
  chordViews,
  drawings,
  markup,
  models,
  viewNames,
  type Drawing,
} from '../../src/ui/camera-views/library.ts';
import { drawingStyle } from './draw.ts';

const root = new URL('../../build/camera-illustrations/', import.meta.url);
const catalog = new URL('../../../../catalog/bodies/', import.meta.url);

for (const model of models) {
  const dir = new URL(model.replaceAll(' ', '-') + '/', root);
  await mkdir(dir, { recursive: true });
  const views = drawings(model);
  const source = new URL(bodyId(model) + '/controls.json', catalog);
  const doc = await readFile(source, 'utf8').catch((error: NodeJS.ErrnoException) => {
    if (error.code !== 'ENOENT') throw error;
    return undefined;
  });
  const controls: PhysicalControls | undefined = doc ? JSON.parse(doc) : undefined;
  const hold = controls?.boot?.sd?.hold ?? [];
  const chord = chordViews(views, hold);
  if (hold.length && !chord.length) throw new Error('Incomplete boot illustration for ' + model);

  async function write(drawing: Drawing, highlight: string[] = []) {
    const prefix = highlight.length ? 'sd-card-boot-' : '';
    const name = prefix + drawing.view;
    const title =
      'Fujifilm ' + model + ' · ' + (prefix ? 'SD card boot · ' : '') + viewNames[drawing.view];
    const w = drawing.width + 12,
      h = drawing.height + 6;
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" class="camera-drawing" width="${w}mm" height="${h}mm" viewBox="-6 -3 ${w} ${h}" role="img" aria-label="${title}">
<title>${title}</title>
<style>${drawingStyle}</style>
${markup(drawing, highlight, name).replaceAll('><', '>\n<')}
</svg>\n`;
    await writeFile(new URL(name + '.svg', dir), svg);
  }
  for (const drawing of views) await write(drawing);
  for (const { drawing, ids } of chord) await write(drawing, ids);
}
