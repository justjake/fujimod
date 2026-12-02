import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'vite-plus/test';
import { useInstalledBindings } from '../scripts/build-bindings.ts';

test('web hooks reuse explicitly selected package outputs and reject mismatched links', () => {
  const directory = mkdtempSync(join(tmpdir(), 'fujimod-web-bindings-'));
  try {
    const installed = join(directory, 'installed'),
      source = join(directory, 'source');
    mkdirSync(source);
    assert.equal(useInstalledBindings(undefined, source), false);
    assert.equal(useInstalledBindings(join(directory, 'absent'), source), false);
    for (const name of ['dist/index.js', 'pkg/fujimod_bg.wasm', 'pkg/distribution-sbom.json']) {
      const [folder] = name.split('/');
      mkdirSync(join(installed, folder!), { recursive: true });
      writeFileSync(join(installed, name), 'present');
    }
    for (const folder of ['dist', 'pkg'])
      symlinkSync(join(installed, folder), join(source, folder), 'dir');
    assert.throws(
      () => useInstalledBindings(undefined, source),
      /explicit FUJIMOD_JAVASCRIPT_PACKAGE/,
    );
    assert.equal(useInstalledBindings(installed, source), true);
    const other = join(directory, 'other');
    mkdirSync(join(other, 'dist'), { recursive: true });
    mkdirSync(join(other, 'pkg'));
    assert.throws(() => useInstalledBindings(other, source), /does not match/);
    writeFileSync(join(installed, 'pkg/distribution-sbom.json'), '');
    assert.throws(() => useInstalledBindings(installed, source), /Empty JavaScript package asset/);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});
