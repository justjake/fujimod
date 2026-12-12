import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  createApplicationCamera,
  createCamera,
  parseEmulatorManifest,
  instantiateEmulatorModule,
} from '../../dist/emulator/index.js';

await test('application startup passes the selected catalog run and update without a ROM', async () => {
  const update = new Uint8Array([1, 2, 3]);
  const settings = { setup: 'done', language: 'en' };
  class Camera {
    static fromPrepared(request: string, bytes: Uint8Array, rom: Uint8Array) {
      assert.equal(bytes, update);
      assert.equal(rom.length, 0);
      assert.deepEqual(JSON.parse(JSON.parse(request).document), {
        schema: 1,
        prepared: { application: { configurationId: 'xt3-511', overlays: ['input'], settings } },
        browser: {},
      });
      return new Camera();
    }
  }
  const module = await instantiateEmulatorModule(
    async () => ({ configure: async () => {}, Camera }),
    new ArrayBuffer(0),
    () => '',
  );
  assert.ok(
    createApplicationCamera(module, 'xt3-511', update, ['input'], settings) instanceof Camera,
  );
  const session = { configurationId: 'xt3-511', overlays: ['input'], settings };
  const manifest = parseEmulatorManifest({
    schema: 1,
    abi: 1,
    module: 'camera.mjs',
    wasm: 'camera.wasm',
    construction: 'application',
    session,
    ticksPerSecond: 54_000_000,
    bootTicks: 100_000,
    output: 0,
  });
  assert.ok(
    createCamera(module, manifest.session, update, manifest.construction) instanceof Camera,
  );
  assert.throws(() => createCamera(module, {}, update, 'application'), /Invalid application/);
  assert.throws(
    () => createCamera(module, session, update, 'application', { bootRom: update }),
    /only the firmware update/,
  );
  for (const invalid of [
    {},
    { ...session, plan: 'file' },
    { ...session, overlays: [5] },
    { ...session, settings: [] },
    { ...session, settings: { setup: true } },
  ]) {
    assert.throws(() => parseEmulatorManifest({ ...manifest, session: invalid }), /Unsupported/);
  }
});
