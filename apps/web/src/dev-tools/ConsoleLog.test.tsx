import { readFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { render } from '@solidjs/web';
import { flush } from 'solid-js';
import { expect, test } from 'vite-plus/test';
import type { CameraLogEntry } from './camera-model';
import { ConsoleLog } from './ConsoleLog';
import { Direction, Layer, Level } from './log';

test('large logs keep every row while containing offscreen rendering', async () => {
  const host = document.createElement('div');
  const entries: CameraLogEntry[] = Array.from({ length: 2000 }, (_, id) => ({
    id,
    time: 0,
    camera: 'X100V',
    layer: Layer.Ff80,
    level: Level.Debug,
    direction: Direction.In,
    message: `Read memory ${id}`,
  }));
  const dispose = render(
    () => <ConsoleLog entries={entries} cameras={[]} onClear={() => {}} />,
    host,
  );
  try {
    flush();
    expect(host.querySelectorAll('.cl-entry')).toHaveLength(2000);
    const styles = await readFile(resolve('src/dev-tools/workbench.css'), 'utf8');
    const rowStyles = styles.match(/\.cl-entry\s*\{([^}]*)\}/)?.[1] ?? '';
    expect(rowStyles).toContain('content-visibility: auto;');
    expect(rowStyles).toContain('contain-intrinsic-size: auto 19px;');
  } finally {
    dispose();
  }
});
