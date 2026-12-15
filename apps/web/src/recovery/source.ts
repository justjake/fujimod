import recipes from '../../../../catalog/recovery/recipes.generated.json';
import versions from '../../../../catalog/firmware-versions.generated.json';
import type { MirroredFirmware } from '../cameras/fetch-firmware';
import { firmwareDownloads } from '../cameras/firmware-downloads';

// Recovery also covers cameras with no browser emulator. Match the exact input
// of the newest supported recipe, never substitute an older mirrored version.
export function recoverySource(
  model: string,
  canBuild: (id: string) => boolean,
): MirroredFirmware | undefined {
  const release = versions.releases
    .filter((r) => r.product === model)
    .sort((a, b) => b.version.localeCompare(a.version, 'en', { numeric: true }))
    .find((r) => canBuild(r.firmware_id));
  if (!release || !firmwareDownloads[release.firmware_id]) return;
  const recipe = recipes.find(
    (r) => r.firmware_id === release.firmware_id && r.source_sha256 === release.update_sha256,
  );
  if (!recipe) return;
  return {
    id: release.firmware_id,
    model,
    version: release.version,
    sha256: recipe.source_sha256,
    bytes: recipe.source_size,
  };
}
