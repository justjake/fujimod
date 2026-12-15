// From apps/web, run node scripts/camera-illustrations/generate.ts
import { mkdir, writeFile } from 'node:fs/promises';
import { cameraIllustrations } from './draw.ts';

const output = new URL('../../src/ui/camera-illustrations/', import.meta.url);
await mkdir(output, { recursive: true });
for (const { filename, svg } of cameraIllustrations())
  await writeFile(new URL(filename, output), svg);
