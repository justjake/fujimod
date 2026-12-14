import { createHash } from 'node:crypto';
import { gunzipSync } from 'node:zlib';
import { test } from 'vite-plus/test';
import assert from 'node:assert/strict';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { stageSite, runtimeBundleFiles, flashReaderImage } from '../scripts/stage-site.ts';
import { parseSdkDocs, sdkDocsFiles, sdkDocsPath } from '../scripts/sdk-docs.ts';
import type { Catalog } from '../src/catalog';
import { cameraApi, validateRuntimeApi } from '../scripts/runtime-api';

test('runtime API validation distinguishes static methods and rejects missing boot release', () => {
  const declarations =
    'declare class Camera { static fromPrepared(): Camera; releaseBootInputs(): void; }';
  assert.throws(
    () => validateRuntimeApi('class Camera { static fromPrepared() {} }', declarations),
    /missing: releaseBootInputs/,
  );
  assert.throws(
    () =>
      validateRuntimeApi('class Camera { fromPrepared() {} releaseBootInputs() {} }', declarations),
    /missing: static fromPrepared/,
  );
  validateRuntimeApi(
    'function factory() { const Camera = class Camera { static fromPrepared() {} releaseBootInputs() {} }; }',
    declarations,
  );
});

test('flash reader image names are validated and metadata-only readers have none', () => {
  assert.equal(flashReaderImage({ image: 'flash-reader.bin' }), 'flash-reader.bin');
  assert.equal(flashReaderImage({ payload: {} }), null);
  assert.equal(flashReaderImage({ image: null }), null);
  assert.throws(() => flashReaderImage({ image: '../escape.bin' }), /invalid image filename/);
  assert.throws(() => flashReaderImage({ image: 4 }), /invalid image filename/);
  assert.throws(() => flashReaderImage(null), /not an object/);
});

test('local preparation gates qualification and stages complete runtime bundles', async () => {
  const root = await mkdtemp(join(tmpdir(), 'site-assets-'));
  const runtime = join(root, 'input'),
    destination = join(root, 'public');
  const catalog: Catalog = {
    schema: 1,
    firmwares: [
      {
        id: 'test-100',
        body: 'test',
        model: 'Test',
        version: '1.00',
        sha256: '1'.repeat(64),
        bytes: 42,
        release_date: '',
        download_url: 'https://example.org/firmware',
        emulate: {
          bundle: 'runtime/test-100/',
          sceneInput: false,
        },
      },
    ],
  };
  try {
    await mkdir(join(destination, 'runtime'), { recursive: true });
    await writeFile(join(destination, 'runtime/catalog.json'), 'installed');
    await mkdir(join(runtime, 'test-100'), { recursive: true });
    const inputs = { runtime, media: join(root, 'media'), sdkDocs: join(root, 'sdk') };
    await writeFile(join(runtime, 'sbom-components.json'), '[]');
    await writeFile(join(runtime, 'catalog.json'), JSON.stringify({ schema: 1, firmwares: [] }));
    await assert.rejects(stageSite(inputs, destination), /requires runnable emulators/);
    await writeFile(join(runtime, 'catalog.json'), JSON.stringify(catalog));
    await assert.rejects(stageSite(inputs, destination), /qualification.json/);
    await writeFile(
      join(runtime, 'test-100/qualification.json'),
      JSON.stringify({
        firmware_sha256: '1'.repeat(64),
        execution_mode: 'strict',
        counts_as_boot: true,
        menu: true,
        failure: null,
      }),
    );
    await writeFile(
      join(runtime, 'test-100/browser-qualification.json'),
      JSON.stringify({ sha256: '2'.repeat(64), passed: true }),
    );
    await assert.rejects(stageSite(inputs, destination), /qualification failed/);
    await writeFile(
      join(runtime, 'test-100/browser-qualification.json'),
      JSON.stringify({ sha256: '1'.repeat(64), passed: true }),
    );
    await writeFile(
      join(runtime, 'test-100/wasm.json'),
      JSON.stringify({ construction: 'session' }),
    );
    await assert.rejects(stageSite(inputs, destination), /camera.wasm/);
    for (const name of ['camera.wasm', 'camera.mjs', 'wasm.json', 'runtime-NOTICES.txt'])
      if (name !== 'wasm.json') await writeFile(join(runtime, 'test-100', name), 'test');
    await assert.rejects(stageSite(inputs, destination), /Runtime Camera API is missing/);
    const declarations = await readFile(
      new URL('../../../bindings/javascript/emulator/camera.generated.ts', import.meta.url),
      'utf8',
    );
    const loader = `class Camera { ${[...cameraApi(declarations)].map((method) => `${method}() {}`).join(' ')} }`;
    await writeFile(join(runtime, 'test-100/camera.mjs'), loader);
    await assert.rejects(stageSite(inputs, destination), /licenses/);
    await mkdir(join(runtime, 'test-100/licenses'));
    await writeFile(join(runtime, 'test-100/licenses/COPYING.txt'), 'license');
    catalog.firmwares[0].service_workflow = 'runtime/test-100/service-workflow.generated.json';
    catalog.firmwares[0].flash_reader = 'runtime/test-100/flash-reader.json';
    await writeFile(join(runtime, 'catalog.json'), JSON.stringify(catalog));
    await assert.rejects(stageSite(inputs, destination), /service-workflow.generated.json/);
    await writeFile(join(runtime, 'test-100/service-workflow.generated.json'), '{"schema":1}');
    await assert.rejects(stageSite(inputs, destination), /flash-reader.json/);
    const readerBytes = 'reader';
    const readerMetadata = JSON.stringify({
      payload: { sha256: createHash('sha256').update(readerBytes).digest('hex') },
      image: 'flash-reader.bin',
    });
    await writeFile(join(runtime, 'test-100/flash-reader.json'), readerMetadata);
    await assert.rejects(stageSite(inputs, destination), /flash-reader.bin/);
    await writeFile(join(runtime, 'test-100/flash-reader.bin'), 'wrong');
    await assert.rejects(stageSite(inputs, destination), /differs from its declared hash/);
    // An image without a declared hash must not be staged unchecked (#1329 review).
    await writeFile(
      join(runtime, 'test-100/flash-reader.json'),
      JSON.stringify({ image: 'flash-reader.bin' }),
    );
    await assert.rejects(stageSite(inputs, destination), /no declared hash/);
    await writeFile(join(runtime, 'test-100/flash-reader.json'), readerMetadata);
    await writeFile(join(runtime, 'test-100/flash-reader.bin'), readerBytes);
    await assert.rejects(stageSite(inputs, destination), /media.json/);
    catalog.firmwares.push({
      id: 'physical-100',
      body: 'physical',
      model: 'Physical',
      version: '1.00',
      sha256: '3'.repeat(64),
      bytes: 42,
      release_date: '',
      download_url: 'https://example.org/physical',
      service_workflow: 'runtime/physical-100/service-workflow.generated.json',
      flash_reader: 'runtime/physical-100/flash-reader.json',
    });
    await mkdir(join(runtime, 'physical-100'));
    await writeFile(
      join(runtime, 'physical-100/service-workflow.generated.json'),
      '{"schema":1,"physical":true}',
    );
    await writeFile(join(runtime, 'physical-100/flash-reader.json'), '{"payload":{"schema":1}}');
    await writeFile(join(runtime, 'catalog.json'), JSON.stringify(catalog));
    const prepared = {
      document: 'document.json',
      bootRom: 'boot-rom.bin',
      nand: 'browser-nand.bin.gz',
      settings: 'mcu-settings.bin',
    };
    await writeFile(
      join(runtime, 'test-100/wasm.json'),
      JSON.stringify({ construction: 'prepared', prepared }),
    );
    await assert.rejects(stageSite(inputs, destination), /document.json/);
    for (const name of Object.values(prepared))
      await writeFile(join(runtime, 'test-100', name), 'input');
    await assert.rejects(stageSite(inputs, destination), /media.json/);
    assert.equal(await readFile(join(destination, 'runtime/catalog.json'), 'utf8'), 'installed');
    const video = 'a'.repeat(24) + '.mp4',
      still = 'a'.repeat(24) + '.webp';
    await mkdir(inputs.media);
    await writeFile(join(inputs.media, video), 'video');
    await writeFile(join(inputs.media, still), 'still');
    await writeFile(
      join(inputs.media, 'media.json'),
      JSON.stringify({
        schema: 1,
        cards: { shape_aspect_item: { video, still, clips: {} } },
      }),
    );
    catalog.firmwares[0].emulate!.usb = { bundle: 'runtime/test-100-usb/' };
    await writeFile(join(runtime, 'catalog.json'), JSON.stringify(catalog));
    await mkdir(join(runtime, 'test-100-usb/licenses'), { recursive: true });
    for (const name of ['camera.wasm', 'camera.mjs', 'runtime-NOTICES.txt', 'licenses/COPYING.txt'])
      await writeFile(join(runtime, 'test-100-usb', name), 'usb ' + name);
    await writeFile(join(runtime, 'test-100-usb/camera.mjs'), loader);
    await writeFile(join(runtime, 'test-100-usb/wasm.json'), '{"construction":"session"}');
    const sdk = JSON.stringify({
      schema: 1,
      components: [
        {
          slug: 'group',
          declarations: [],
          previews: [
            {
              slug: 'rows',
              page: '/docs/sdk/focal/group/rows/preview.html',
              photo: true,
              assets: ['preview-initial.webp', 'preview-aurora.webp', 'preview-aurora-dark.webp'],
            },
          ],
        },
      ],
    });
    await mkdir(join(inputs.sdkDocs, 'group/rows'), { recursive: true });
    await writeFile(join(inputs.sdkDocs, 'manifest.json'), sdk);
    await assert.rejects(stageSite(inputs, destination), /preview.html/);
    assert.equal(await readFile(join(destination, 'runtime/catalog.json'), 'utf8'), 'installed');
    const sdkFiles = sdkDocsFiles(parseSdkDocs(sdk));
    for (const name of sdkFiles.slice(1)) await writeFile(join(inputs.sdkDocs, name), name);
    await stageSite(inputs, destination);
    for (const [name, expected] of [
      [`${sdkDocsPath}/manifest.json`, sdk],
      [`${sdkDocsPath}/group/rows/preview.wasm`, 'group/rows/preview.wasm'],
      [`${sdkDocsPath}/group/rows/preview-initial.webp`, 'group/rows/preview-initial.webp'],
      [`${sdkDocsPath}/group/rows/preview-aurora.webp`, 'group/rows/preview-aurora.webp'],
      [`${sdkDocsPath}/group/rows/preview-aurora-dark.webp`, 'group/rows/preview-aurora-dark.webp'],
      ['runtime/sbom-components.json', '[]'],
      ['runtime/test-100/service-workflow.generated.json', '{"schema":1}'],
      ['runtime/test-100/flash-reader.json', readerMetadata],
      ['runtime/test-100/flash-reader.bin', readerBytes],
      ['runtime/physical-100/service-workflow.generated.json', '{"schema":1,"physical":true}'],
      ['runtime/physical-100/flash-reader.json', '{"payload":{"schema":1}}'],
      ['runtime/test-100/licenses/COPYING.txt', 'license'],
      ['runtime/test-100-usb/licenses/COPYING.txt', 'usb licenses/COPYING.txt'],
    ])
      assert.equal(await readFile(join(destination, name), 'utf8'), expected);
    assert.ok(!sdkFiles.includes('group/rows/preview-photo.webp'));
    await assert.rejects(readFile(join(destination, 'artifacts/patches.json')), /ENOENT/);
    assert.equal(
      gunzipSync(
        await readFile(join(destination, 'runtime/test-100-usb/camera.wasm.gz')),
      ).toString(),
      'usb camera.wasm',
    );
    await assert.rejects(readFile(join(destination, 'runtime/test-100-usb/camera.wasm')), /ENOENT/);
    assert.deepEqual(
      JSON.parse(await readFile(join(destination, 'runtime/test-100-usb/wasm.json'), 'utf8')),
      { construction: 'session', wasm: 'camera.wasm.gz', wasmEncoding: 'gzip' },
    );
    const manifest = JSON.parse(await readFile(join(destination, 'site-assets.json'), 'utf8')) as {
      files: { path: string }[];
    };
    assert.ok(manifest.files.some((file) => file.path === 'runtime/test-100/flash-reader.json'));
    assert.ok(manifest.files.some((file) => file.path === 'runtime/test-100/flash-reader.bin'));
    assert.ok(
      manifest.files.some((file) => file.path === 'runtime/physical-100/flash-reader.json'),
    );
    assert.ok(
      manifest.files.some(
        (file) => file.path === 'runtime/test-100/service-workflow.generated.json',
      ),
    );
    assert.ok(
      manifest.files.some((file) => file.path === 'runtime/test-100-usb/licenses/COPYING.txt'),
    );
    assert.ok(manifest.files.some((file) => file.path === 'runtime/sbom-components.json'));
    for (const name of sdkFiles)
      assert.ok(manifest.files.some((file) => file.path === `${sdkDocsPath}/${name}`));
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});

test('prepared runtime staging follows declared cold input filenames and refuses traversal', () => {
  assert.deepEqual(runtimeBundleFiles({ construction: 'resolved', dmpCpuRenderer: false }), [
    'camera.wasm',
    'camera.mjs',
    'wasm.json',
    'runtime-NOTICES.txt',
    'dmp_webgpu.js',
    'dmp_webgpu_bg.wasm',
  ]);
  assert.throws(
    () => runtimeBundleFiles({ construction: 'resolved', dmpCpuRenderer: 'webgpu' }),
    /invalid DMP renderer selection/,
  );
  const prepared = {
    document: 'document.json',
    bootRom: 'boot-rom.bin',
    nand: 'nand.gz',
    settings: 'mcu.bin',
  };
  assert.deepEqual(
    runtimeBundleFiles({ construction: 'prepared', prepared }).slice(4),
    Object.values(prepared),
  );
  assert.throws(
    () =>
      runtimeBundleFiles({
        construction: 'prepared',
        prepared: { ...prepared, nand: '../nand.gz' },
      }),
    /invalid nand filename/,
  );
  assert.deepEqual(
    runtimeBundleFiles({
      construction: 'prepared',
      prepared: { ...prepared, camera: { configuration: 'nand-configuration.bin.zst' } },
    }).slice(8),
    ['nand-configuration.bin.zst'],
  );
  assert.throws(
    () =>
      runtimeBundleFiles({
        construction: 'prepared',
        prepared: { ...prepared, camera: { configuration: '../bank.zst' } },
      }),
    /invalid camera configuration filename/,
  );
  assert.throws(() => runtimeBundleFiles({ construction: 'prepared' }), /no bundle files/);
  assert.deepEqual(
    runtimeBundleFiles({
      construction: 'prepared',
      prepared: {
        document: 'document.json',
        bootRom: 'boot.bin',
      },
    }).slice(4),
    ['document.json', 'boot.bin'],
  );
});
