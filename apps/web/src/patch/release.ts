import { validateIndex, type PatchIndex } from './catalog.ts';
import { releasePath, releaseTag, validateReleaseInfo, type ReleaseInfo } from './releases.ts';

export interface ReleaseFiles extends PatchIndex {
  /** Absolute same-origin /releases/<tag>/ URL, also passed to the patch worker. */
  assetBase: string;
  /** Release Markdown, read directly from editable source during development. */
  notesText?: string;
}
export type LoadedRelease = ReleaseFiles & ReleaseInfo;

/** Fetch just the files for the requested version. Never fall back to a newer build. */
export async function loadReleaseFiles(
  base: string | URL,
  tag: string,
  fetcher: typeof fetch = fetch,
): Promise<ReleaseFiles> {
  if (!releaseTag.test(tag)) throw Error('Invalid release tag.');
  const assetBase = new URL(releasePath(tag), base).href;
  const response = await fetcher(new URL('patches.json', assetBase));
  if (!response.ok) throw Error('Release asset unavailable: patches.json');
  const index = validateIndex(await response.json());
  if (index.release !== tag) throw Error('The release index does not match its tag.');
  return { ...index, assetBase };
}

/** Fetch release metadata and Markdown; a missing release is normal. */
export async function loadRelease(
  base: string | URL,
  fetcher: typeof fetch = fetch,
): Promise<LoadedRelease | undefined> {
  const root = new URL('/releases/', base);
  const response = await fetcher(new URL('current', root));
  if (response.status === 404) return;
  if (!response.ok) throw Error('Current release unavailable.');
  const info = validateReleaseInfo(await response.json());
  const files = await loadReleaseFiles(base, info.tag, fetcher);
  if (!files.notes) return { ...files, ...info };
  const notes = await fetcher(new URL(files.notes.name, files.assetBase));
  if (!notes.ok) throw Error('Release asset unavailable: ' + files.notes.name);
  return { ...files, ...info, notesText: await notes.text() };
}
