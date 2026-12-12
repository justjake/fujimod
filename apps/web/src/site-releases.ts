import { bodyPages, releaseBody } from './bodies/routes.ts';

/** Published releases as the site shows them, shared by the build, the Worker
 * and the browser. */
export interface SiteRelease {
  readonly version: string;
  readonly publishedAt: string;
  readonly notes: string;
  readonly models?: readonly string[];
}

export interface SiteReleaseData {
  readonly current: SiteRelease | null;
  readonly past: readonly SiteRelease[];
  readonly personalNote: {
    readonly daysSinceFirstRelease: number;
    readonly contributorCount: number;
    readonly contributorNames: readonly string[];
  };
}

/** The fields of a GitHub release the site reads. */
export interface GitHubReleaseNotes {
  tag_name: string;
  published_at: string | null;
  body: string | null;
  draft: boolean;
  assets?: readonly { name: string; state: string }[];
}

const modelNames = new Map(bodyPages.map(({ model }) => [releaseBody(model), model]));

const modelOrder = new Intl.Collator('en', { numeric: true, ignorePunctuation: true });

export function releaseModels(names: readonly string[]) {
  return [...new Set(names)].sort(modelOrder.compare);
}

/** Both the original patches and the newer SD boot manifests carry the firmware ID.
 * Use the assets already returned with the release, without a request per version. */
function releasedModels(assets: GitHubReleaseNotes['assets']) {
  const models: string[] = [];
  for (const { name, state } of assets ?? []) {
    if (state !== 'uploaded') continue;
    const body = /^([a-z0-9]+)-[0-9]+(?:\.fmpatch|-latest\.json)$/i.exec(name)?.[1];
    const model = body && modelNames.get(body.toLowerCase());
    if (model) models.push(model);
  }
  return releaseModels(models);
}

/** A published GitHub release as the site shows it; undefined for drafts and tool packages. */
export function siteRelease(release: GitHubReleaseNotes): SiteRelease | undefined {
  if (release.draft || !release.published_at || /^build-[0-9a-f]{40}$/.test(release.tag_name))
    return undefined;
  const models = releasedModels(release.assets);
  return {
    ...(models.length ? { models } : {}),
    version: release.tag_name,
    publishedAt: new Date(release.published_at).toISOString(),
    notes: release.body ?? '',
  };
}

/** Newest first. */
export function sortReleases(releases: readonly SiteRelease[]): SiteRelease[] {
  return [...releases].sort((a, b) => b.publishedAt.localeCompare(a.publishedAt));
}

/** The release list the Worker serves at `/releases/list`, checked field by field. */
export function validateSiteReleases(value: unknown): SiteRelease[] {
  if (!Array.isArray(value)) throw Error('The release list is not an array.');
  return value.map((entry: unknown) => {
    const release = entry as SiteRelease;
    if (
      !release ||
      typeof release.version !== 'string' ||
      !release.version ||
      typeof release.publishedAt !== 'string' ||
      Number.isNaN(Date.parse(release.publishedAt)) ||
      typeof release.notes !== 'string' ||
      (release.models !== undefined &&
        (!Array.isArray(release.models) ||
          !release.models.every((name: unknown) => typeof name === 'string' && name.trim())))
    )
      throw Error('The release list holds an invalid release.');
    return {
      version: release.version,
      publishedAt: release.publishedAt,
      notes: release.notes,
      ...(release.models?.length ? { models: release.models } : {}),
    };
  });
}
