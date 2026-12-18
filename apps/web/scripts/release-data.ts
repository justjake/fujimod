import { execFileSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { readdir, readFile, stat } from 'node:fs/promises';
import { resolve } from 'node:path';
import { validateIndex } from '../src/patch/catalog.ts';
import {
  releaseModels,
  siteRelease,
  sortReleases,
  type GitHubReleaseNotes,
  type SiteRelease,
  type SiteReleaseData,
} from '../src/site-releases.ts';
import { personalNoteDate } from '../src/personal-note.ts';
import credits from '../src/text/credits.generated.json' with { type: 'json' };

const releasesUrl = 'https://api.github.com/repos/openfugaku/openfugaku-tools/releases';
const personalNoteStartVersion = '0.0.1';

async function githubReleases(request: typeof fetch, token?: string): Promise<SiteRelease[]> {
  const releases: SiteRelease[] = [];
  const signal = AbortSignal.timeout(10_000);
  let url: string | undefined = releasesUrl + '?per_page=100';
  while (url) {
    const response: Response = await request(url, {
      signal,
      headers: {
        Accept: 'application/vnd.github+json',
        ...(token ? { Authorization: `Bearer ${token}` } : {}),
      },
    });
    if (!response.ok) throw Error(`GitHub releases request failed (HTTP ${response.status})`);
    const page: GitHubReleaseNotes[] = await response.json();
    for (const release of page) {
      const published = siteRelease(release);
      if (published) releases.push(published);
    }
    url = response.headers.get('link')?.match(/<([^>]+)>; rel="next"/)?.[1];
  }
  return sortReleases(releases);
}

async function localReleases(directory: string, artifacts?: string): Promise<SiteRelease[]> {
  const indexPath = artifacts && resolve(artifacts, 'patches.json');
  const index =
    indexPath && existsSync(indexPath)
      ? validateIndex(JSON.parse(await readFile(indexPath, 'utf8')))
      : undefined;
  const versions = new Intl.Collator('en', { numeric: true });
  const files = (await readdir(directory))
    .filter((name) => /^v?\d+\.\d+\.\d+\.md$/.test(name))
    .sort((a, b) => versions.compare(b.replace(/^v/, ''), a.replace(/^v/, '')));
  return Promise.all(
    files.map(async (file) => {
      const path = resolve(directory, file);
      let addedAt = '';
      try {
        addedAt = execFileSync(
          'git',
          ['log', '-1', '--diff-filter=A', '--format=%aI', '--', file],
          {
            cwd: directory,
            encoding: 'utf8',
            stdio: ['ignore', 'pipe', 'ignore'],
          },
        ).trim();
      } catch {
        // Exported preview notes may be outside a Git checkout.
      }
      const version = file.slice(0, -3);
      return {
        version,
        ...(index?.release === version
          ? { models: releaseModels(index.firmwares.map((f) => f.model)) }
          : {}),
        publishedAt: (addedAt ? new Date(addedAt) : (await stat(path)).mtime).toISOString(),
        notes: await readFile(path, 'utf8'),
      };
    }),
  );
}

interface ReleaseDataOptions {
  preview: boolean;
  notesDirectory?: string;
  artifacts?: string;
  token?: string;
}

export async function loadReleaseData(
  options: ReleaseDataOptions,
  request = fetch,
): Promise<SiteReleaseData> {
  const releases = options.preview
    ? options.notesDirectory
      ? await localReleases(options.notesDirectory, options.artifacts)
      : []
    : await githubReleases(request, options.token);
  const names = credits.contributors.map(({ name }) => name);
  const [current = null, ...past] = releases;
  const start = releases.find(
    ({ version }) => version.replace(/^v/, '') === personalNoteStartVersion,
  );
  const utcDay = (date: string) => Math.floor(Date.parse(date) / 86_400_000);
  return {
    current,
    past,
    personalNote: {
      daysSinceFirstRelease: start
        ? Math.max(0, utcDay(personalNoteDate) - utcDay(start.publishedAt))
        : 0,
      contributorCount: names.length,
      contributorNames: names,
    },
  };
}
