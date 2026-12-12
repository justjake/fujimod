import type { HomeState } from '../home/state';
import { releaseCameras } from '../home/sd-boot-v2/plan';

/** Use the same completeness check as the SD card builder. */
export function downloadableModels(state: HomeState) {
  if (!state.catalogReady) return undefined;
  const release = state.release;
  return new Set(
    release
      ? releaseCameras(release.firmwares, state.catalog.firmwares, release.sd_card_files ?? []).map(
          (c) => c.model,
        )
      : [],
  );
}

export function releaseStatus(available: boolean, planned: boolean) {
  return available ? 'Download available' : planned ? 'Release planned' : 'No release planned';
}
