import { test, expect } from 'vite-plus/test';
import { createServer } from 'node:http';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { localReleaseMiddleware } from '../scripts/local-releases.ts';
import { loadRelease } from '../src/patch/release.ts';

test('development routes serve the configured release, observe edits, and refuse other files/tags', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'local-release-'));
  const options = {
    artifacts: directory,
    notes: undefined as string | undefined,
    card: undefined as string | undefined,
  };
  const middleware = localReleaseMiddleware(options);
  const server = createServer((request, response) =>
    middleware(request, response, () => {
      response.statusCode = 404;
      response.setHeader('X-Next', 'yes');
      response.end();
    }),
  );
  try {
    const digest = 'a'.repeat(64),
      index = {
        schema: 2,
        release: 'v2',
        built_utc: '2026-10-26T00:00:00Z',
        patches: { [digest]: 'test.fmpatch' },
        notes: { name: 'notes.md' },
        firmwares: [
          {
            id: 'test-100',
            model: 'Test',
            version: '1.00',
            sha256: digest,
            bytes: 1,
            release_date: '2026-01-01',
            download_url: 'https://example.org/',
            patch_sha256: digest,
            patch_bytes: 4,
            boot_instructions: ['Copy files.'],
            mods: [],
          },
        ],
      };
    await writeFile(join(directory, 'patches.json'), JSON.stringify(index));
    await writeFile(join(directory, 'test.fmpatch'), 'data');
    await writeFile(join(directory, 'notes.md'), 'note');
    await writeFile(join(directory, 'secret.txt'), 'secret');
    await mkdir(join(directory, 'nested'));
    await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
    const address = server.address();
    if (!address || typeof address === 'string') throw Error('Missing test server address');
    const base = `http://127.0.0.1:${address.port}`;
    for (const path of [
      '/releases/latest',
      '/releases/latest/',
      '/releases/0.2.5/',
      '/releases/0.2.5',
    ]) {
      expect((await fetch(base + path + '?body=x70&body=xe2s')).headers.get('X-Next')).toBe('yes');
    }
    const current = await fetch(`${base}/releases/current`);
    expect(current.headers.get('cache-control')).toBe('no-store');
    expect(await current.json()).toEqual({
      tag: 'v2',
      name: 'v2',
      published_at: index.built_utc,
      prerelease: true,
    });
    for (const file of ['patches.json', 'test.fmpatch', 'notes.md'])
      expect((await fetch(`${base}/releases/v2/${file}`)).status).toBe(200);
    await writeFile(join(directory, 'notes.md'), 'edited');
    expect(await (await fetch(`${base}/releases/v2/notes.md`)).text()).toBe('edited');
    const head = await fetch(`${base}/releases/v2/notes.md`, { method: 'HEAD' });
    expect(head.headers.get('content-length')).toBe('6');
    expect(await head.text()).toBe('');
    for (const path of [
      '/releases/old/notes.md',
      '/releases/v2/secret.txt',
      '/releases/v2/%2fsecret',
      '/releases/v2/bad%zz',
    ])
      expect((await fetch(base + path)).status).toBe(404);
    expect((await fetch(`${base}/releases/current`, { method: 'POST' })).status).toBe(405);

    // Keep the artifact copy stale: editing the source must still reach the real loader.
    options.notes = join(directory, 'editable-notes');
    await mkdir(options.notes);
    const source = join(options.notes, 'v2.md');
    await writeFile(source, '- **Feature:** Regular description.');
    expect((await loadRelease(base))?.notesText).toBe('- **Feature:** Regular description.');
    await writeFile(source, '- **Feature:** Revised description.');
    expect((await loadRelease(base))?.notesText).toBe('- **Feature:** Revised description.');
    expect(await (await fetch(`${base}/releases/v2/patches.json`)).json()).toEqual(index);
    expect(await (await fetch(`${base}/releases/v2/test.fmpatch`)).text()).toBe('data');
    const sourceHead = await fetch(`${base}/releases/v2/notes.md`, { method: 'HEAD' });
    expect(sourceHead.headers.get('content-length')).toBe('35');
    expect(await sourceHead.text()).toBe('');

    // A release without editable notes still serves its packaged Markdown.
    await rm(source);
    expect((await loadRelease(base))?.notesText).toBe('edited');

    // A card file directory joins the release index and its assets.
    options.notes = undefined;
    options.card = join(directory, 'card');
    await mkdir(options.card);
    const recipe = '{"name":"Test"}';
    const card = [
      {
        path: 'FUJIMOD/RECIPES/TEST.JSN',
        asset: 'ABCDEF01.234',
        sha256: 'b'.repeat(64),
        bytes: recipe.length,
        title: 'Test',
      },
    ];
    await writeFile(join(options.card, 'card.json'), JSON.stringify(card));
    await writeFile(join(options.card, 'ABCDEF01.234'), recipe);
    expect((await loadRelease(base))?.sd_card_files).toEqual(card);
    expect(await (await fetch(`${base}/releases/v2/ABCDEF01.234`)).text()).toBe(recipe);
    expect((await fetch(`${base}/releases/v2/card.json`)).status).toBe(404);

    // A complete release carries its SD boot files without a separate directory.
    options.card = undefined;
    const root = {
      path: 'FFBOOT.BIN',
      asset: 'FFBOOT.BIN',
      sha256: 'c'.repeat(64),
      bytes: 4,
      processor: 'EXR Processor II',
    };
    await writeFile(
      join(directory, 'patches.json'),
      JSON.stringify({ ...index, sd_card_files: [root] }),
    );
    await writeFile(join(directory, root.asset), 'boot');
    expect((await loadRelease(base))?.sd_card_files).toEqual([root]);
    expect(await (await fetch(`${base}/releases/v2/${root.asset}`)).text()).toBe('boot');

    // The real builder loads a camera manifest, then its content-addressed store files.
    const manifest = 'TEST-100-latest.json';
    const ota = {
      firmware: 'TEST-100',
      version: 'v2',
      fs: { '/firmware.patch': { sha256: 'd'.repeat(64), size: 4 } },
    };
    await writeFile(join(directory, manifest), JSON.stringify(ota));
    await writeFile(join(directory, 'DDDDDDDD.DDD'), 'data');
    await writeFile(join(directory, 'EEEEEEEE.EEE'), 'unreferenced');
    expect(await (await fetch(`${base}/releases/v2/${manifest}`)).json()).toEqual(ota);
    expect(await (await fetch(`${base}/releases/v2/DDDDDDDD.DDD`)).text()).toBe('data');
    const manifestHead = await fetch(`${base}/releases/v2/${manifest}`, { method: 'HEAD' });
    expect(manifestHead.headers.get('content-type')).toBe('application/json');
    expect(await manifestHead.text()).toBe('');
    for (const file of ['EEEEEEEE.EEE', 'OTHER-100-latest.json', 'secret.txt'])
      expect((await fetch(`${base}/releases/v2/${file}`)).status).toBe(404);
    // Re-read the manifest on each request, without exposing files from its old version.
    ota.fs['/firmware.patch'].sha256 = 'e'.repeat(64);
    await writeFile(join(directory, manifest), JSON.stringify(ota));
    expect((await fetch(`${base}/releases/v2/DDDDDDDD.DDD`)).status).toBe(404);
    expect(await (await fetch(`${base}/releases/v2/EEEEEEEE.EEE`)).text()).toBe('unreferenced');
    await writeFile(join(directory, manifest), JSON.stringify({ ...ota, firmware: 'OTHER-100' }));
    expect((await fetch(`${base}/releases/v2/EEEEEEEE.EEE`)).status).toBe(500);
  } finally {
    await new Promise<void>((resolve) => server.close(() => resolve()));
    await rm(directory, { recursive: true, force: true });
  }
});
