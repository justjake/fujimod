/** Run from a clean consumer directory after installing the distribution tarball. */
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
const packageName = 'fujimod';
const { initialize, usb, catalog } = (await import(packageName)) as {
  initialize: (options: { module_or_path: Uint8Array }) => Promise<unknown>;
  usb: Record<string, unknown>;
  catalog: { selections(): unknown[] };
};
const { loadBundledEmulatorModule } = (await import(`${packageName}/emulator`)) as Record<
  string,
  unknown
>;
const buffers: unknown = await import(`${packageName}/emulator/buffers`);
const { loadNodeModule } = (await import(`${packageName}/emulator/node`)) as {
  loadNodeModule: (
    path: string,
    options: { dmpCpuRenderer: boolean },
  ) => Promise<{ Camera: unknown }>;
};

const packageRoot = new URL('../../', import.meta.resolve('fujimod'));
const manifest = JSON.parse(await readFile(new URL('package.json', packageRoot), 'utf8')) as {
  gitHead: string;
  version: string;
};
assert.equal(manifest.gitHead, process.argv[2]);
assert.ok(manifest.version.endsWith(`-dev.${process.argv[2]}`));
const evidence = JSON.parse(
  await readFile(new URL('pkg/distribution-sbom.json', packageRoot), 'utf8'),
) as {
  schema: number;
  components: unknown[];
};
assert.equal(evidence.schema, 1);
assert.ok(evidence.components.length > 0);
const runtime = JSON.parse(
  await readFile(new URL('dist/emulator/build.json', packageRoot), 'utf8'),
) as { perf: boolean };
assert.equal(runtime.perf, true);
await initialize({
  module_or_path: await readFile(new URL(import.meta.resolve('fujimod/wasm'))),
});
assert.equal(typeof usb.requestDevice, 'function');
assert.equal('TestScript' in usb, false);
assert.ok(catalog.selections().length > 0);
assert.equal(typeof loadBundledEmulatorModule, 'function');
assert.ok(buffers !== null && typeof buffers === 'object' && Object.keys(buffers).length > 0);
for (const backend of ['webgl2', 'webgpu']) {
  const name = `fujimod/simulation/${backend}`;
  const module: unknown = await import(name);
  assert.ok(module !== null && typeof module === 'object' && 'default' in module);
  assert.equal(typeof module.default, 'function');
  const wasm = await readFile(new URL(import.meta.resolve(`fujimod/simulation/${backend}/wasm`)));
  assert.ok(WebAssembly.validate(wasm));
}
const emulator = await loadNodeModule(
  fileURLToPath(import.meta.resolve('fujimod/emulator/runtime')),
  { dmpCpuRenderer: true },
);
assert.equal(typeof emulator.Camera, 'function');
console.log('Installed JavaScript package smoke passed.');
// Emscripten's two persistent worker threads live for the module lifetime.
process.exit(0);
