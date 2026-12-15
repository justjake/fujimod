import { requestedBodies } from '../../bodies/routes';
import type { SdCardFile } from '../../patch/catalog';
import { conflicting, type CardCamera } from './plan';

/** Shared by the homepage and release pages. Explicit links must work as a whole. */
export function initialCameraSelection(
  cameras: readonly CardCamera[],
  files: readonly SdCardFile[],
  params?: URLSearchParams,
): { ids: ReadonlySet<string>; error?: string } {
  if (params?.has('body')) {
    const models = requestedBodies(
      params,
      cameras.map((camera) => camera.model),
    );
    if (!models) return { ids: new Set(), error: 'Some requested cameras aren’t in this release.' };
    const requested = cameras.filter((camera) => models.includes(camera.model));
    if (conflicting(requested, requested, files).size)
      return { ids: new Set(), error: 'These cameras require separate SD cards.' };
    return { ids: new Set(requested.map((camera) => camera.id)) };
  }

  // Prefer the first cameras in release order when boot files conflict.
  const selected: CardCamera[] = [];
  for (const camera of cameras)
    if (!conflicting([camera], selected, files).size) selected.push(camera);
  return { ids: new Set(selected.map((camera) => camera.id)) };
}
