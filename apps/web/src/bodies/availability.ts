import { started, type FirmwareProgress } from '../ui/camera-progress';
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

export function releaseStatus(available: boolean, planned: boolean, progress?: FirmwareProgress) {
  if (available) return 'Download available';
  if (planned) return 'Release planned';
  return progress && started(progress) ? 'Work in progress' : 'Not started';
}
