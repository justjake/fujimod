import { mkdtemp, mkdir, rm, utimes, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { expect, test, vi } from 'vite-plus/test';
import { loadReleaseData } from '../scripts/release-data';
import { personalNoteDate } from '../src/personal-note';
import credits from '../src/text/credits.generated.json' with { type: 'json' };

/** Whole UTC days from a release to the day the personal note is dated. */
const daysToNote = (date: string) =>
  Math.floor(Date.parse(personalNoteDate) / 86_400_000) - Math.floor(Date.parse(date) / 86_400_000);

test('reads every page and counts from 0.0.1, including published prereleases', async () => {
  const newest = {
    tag_name: 'v2.0.0',
    published_at: '2026-04-02T00:05:00Z',
    body: '## New features',
    draft: false,
    prerelease: true,
    assets: [
      { name: 'x70-110.fmpatch', state: 'uploaded' },
      { name: 'X70-110-latest.json', state: 'uploaded' },
      { name: 'xe2-411.fmpatch', state: 'uploaded' },
      { name: 'XE2S-111-latest.json', state: 'uploaded' },
      { name: 'xt5-431.fmpatch', state: 'new' },
      { name: 'unknown-110.fmpatch', state: 'uploaded' },
      { name: 'patches.json', state: 'uploaded' },
    ],
  };
  const start = {
    tag_name: 'v0.0.1',
    published_at: '2026-03-31T23:55:00Z',
    body: null,
    draft: false,
    assets: [{ name: 'x70-110.fmpatch', state: 'uploaded' }],
  };
  const oldest = { ...start, tag_name: '0.0.0', published_at: '2026-03-01T00:00:00Z' };
  const request = vi
    .fn<typeof fetch>()
    .mockResolvedValueOnce(
      Response.json([oldest, { ...newest, tag_name: 'draft', draft: true }], {
        headers: {
          Link: '<https://api.github.com/repos/openfugaku/openfugaku-tools/releases?page=2>; rel="next"',
        },
      }),
    )
    .mockResolvedValueOnce(Response.json([newest, start]));
  const data = await loadReleaseData({ preview: false }, request);
  expect(request.mock.calls.map(([url]) => url)).toEqual([
    'https://api.github.com/repos/openfugaku/openfugaku-tools/releases?per_page=100',
    'https://api.github.com/repos/openfugaku/openfugaku-tools/releases?page=2',
  ]);
  expect(data.current).toEqual({
    version: 'v2.0.0',
    publishedAt: '2026-04-02T00:05:00.000Z',
    notes: '## New features',
    models: ['X70', 'X-E2', 'X-E2S'],
  });
  expect(data.past).toEqual([
    { version: 'v0.0.1', publishedAt: '2026-03-31T23:55:00.000Z', notes: '', models: ['X70'] },
    { version: '0.0.0', publishedAt: '2026-03-01T00:00:00.000Z', notes: '', models: ['X70'] },
  ]);
  expect(data.personalNote.daysSinceFirstRelease).toBe(daysToNote('2026-03-31T23:55:00Z'));
});

test('chooses the newest local version and counts the credited contributors offline', async () => {
  const root = await mkdtemp(join(tmpdir(), 'site-release-data-'));
  try {
    const notesDirectory = join(root, 'release-notes');
    await mkdir(notesDirectory);
    const start = join(notesDirectory, '0.0.1.md');
    const old = join(notesDirectory, '0.9.0.md');
    const current = join(notesDirectory, '0.10.0.md');
    await Promise.all([
      writeFile(start, '# First'),
      writeFile(old, '# Earlier'),
      writeFile(current, '# Latest'),
      writeFile(join(notesDirectory, 'README.md'), 'Ignored'),
    ]);
    await Promise.all([
      utimes(start, new Date('2026-03-01'), new Date('2026-03-01')),
      utimes(old, new Date('2026-03-03'), new Date('2026-03-03')),
      utimes(current, new Date('2026-03-07'), new Date('2026-03-07')),
    ]);
    const request = vi.fn<typeof fetch>().mockRejectedValue(new Error('Offline'));
    const data = await loadReleaseData({ preview: true, notesDirectory }, request);
    expect(request).not.toHaveBeenCalled();
    expect(data.current).toEqual({
      version: '0.10.0',
      publishedAt: '2026-03-07T00:00:00.000Z',
      notes: '# Latest',
    });
    expect(data.past.map(({ version }) => version)).toEqual(['0.9.0', '0.0.1']);
    const names = credits.contributors.map(({ name }) => name);
    expect(names.length).toBeGreaterThan(0);
    expect(data.personalNote).toEqual({
      daysSinceFirstRelease: daysToNote('2026-03-01'),
      contributorCount: names.length,
      contributorNames: names,
    });
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});

test('fails a production build when GitHub cannot supply release data', async () => {
  const request = vi.fn<typeof fetch>().mockResolvedValue(new Response(null, { status: 503 }));
  await expect(loadReleaseData({ preview: false }, request)).rejects.toThrow('HTTP 503');
});
