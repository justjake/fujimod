import { specs } from '../ui/camera-views/specs.ts';

// Keep the printed model name intact. XQ1 and XQ2 share a hardware ID.
export function bodySlug(model: string) {
  return model.toLowerCase().replaceAll(' ', '-');
}
export function bodyPath(model: string) {
  return '/bodies/' + bodySlug(model) + '/';
}
export function latestReleasePath(model: string) {
  return '/releases/latest/?camera=' + encodeURIComponent(bodySlug(model));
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
