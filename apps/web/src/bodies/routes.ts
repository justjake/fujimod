import { releasePath } from '../patch/releases.ts';
import { specs } from '../ui/camera-views/specs.ts';

// Keep the printed model name intact. XQ1 and XQ2 share a hardware ID.
function bodySlug(model: string) {
  return model.toLowerCase().replaceAll(' ', '-');
}
export function bodyPath(model: string) {
  return '/bodies/' + bodySlug(model) + '/';
}
// Release links use compact model names, independent of firmware and body page paths.
function releaseBody(model: string) {
  return model.toLowerCase().replace(/[- ]/g, '');
}

export function setReleaseBodies(params: URLSearchParams, models: readonly string[]) {
  params.delete('body');
  for (const model of new Set(models)) params.append('body', releaseBody(model));
}

export function latestReleasePath(...models: string[]) {
  return releaseForBodies('latest', models);
}
export function releaseForBodies(tag: string, models: readonly string[]) {
  const params = new URLSearchParams();
  setReleaseBodies(params, models);
  return releasePath(tag) + (params.size ? '?' + params : '');
}

export function requestedBodies(params: URLSearchParams, models: readonly string[]) {
  const requested = new Set(params.getAll('body').map(releaseBody));
  const selected = models.filter((model) => requested.has(releaseBody(model)));
  // A shared link must never silently omit part of the requested download.
  return selected.length === requested.size ? selected : undefined;
}

export const bodyPages = specs.map(([model, width, height, depth]) => ({
  model,
  width,
  height,
  depth,
  path: bodyPath(model),
}));
export type Body = (typeof bodyPages)[number];
export function bodyAt(path: string) {
  const canonical = path.endsWith('/') ? path : path + '/';
  return bodyPages.find((body) => body.path === canonical);
}
