import { releaseFilename, releaseTag } from './releases.ts';
import {
  inspectPatch,
  sha256,
  type OutputSet,
  type PatchMetadata,
  type SetOutputs,
} from './patcher.ts';
export interface ReleaseDownloads {
  sd_boot_v1: boolean;
  sd_boot_v1_installable: boolean;
}
export interface ReleaseNotes {
  name: string;
}
export interface PatchFirmware {
  downloads: ReleaseDownloads;
  id: string;
  model: string;
  version: string;
  sha256: string;
  bytes: number;
  release_date: string;
  download_url: string;
  /** Omitted for patchless entries, such as `xpp-sd-boot-v2` SD boot bodies. */
  patch_sha256?: string;
  /** Omitted for patchless entries, such as `xpp-sd-boot-v2` SD boot bodies. */
  patch_bytes?: number;
  /** The body's image format; `xpp-sd-boot-v2` entries are patchless. */
  image_mode?: string;
  /** The OTA release manifest of an `xpp-sd-boot-v2` body, published next to the index. */
  release_manifest?: string;
  boot_instructions: string[];
  /** The body's stock update file name, required for installable downloads. */
  update_filename?: string;
  /** The mods built into this firmware's release. */
  mods: string[];
}
/** A file the release offers for the SD card, published as a release asset. */
export interface SdCardFile {
  /** Path on the card, in upper-case 8.3 names: `FUJIMOD/RECIPES/AGFAOPT.JSN`. */
  path: string;
  asset: string;
  sha256: string;
  bytes: number;
  /** Boot files belong to one processor and are written only for its cameras. */
  processor?: string;
  /**
   * A file of one release firmware's own SD card (`firmwares[].id`), such as an X-Processor 4
   * body's install or rescue card; never offered for other cameras.
   */
  firmware?: string;
  /** Which of that firmware's cards holds the file: `install` or `rescue`. */
  card?: string;
  title?: string;
  author?: string;
  /** The recipe or film's published source page. */
  source?: string;
}
export interface PatchIndex {
  schema: 2;
  release: string;
  built_utc?: string;
  patches: Record<string, string>;
  firmwares: PatchFirmware[];
  notes?: ReleaseNotes;
  sd_card_files?: SdCardFile[];
}
const hash = /^[0-9a-f]{64}$/;
const shortName = '[A-Z0-9_~-]{1,8}(?:\\.[A-Z0-9_~-]{1,3})?';
/** Card paths use the 8.3 names the camera's file system reads. */
export const sdCardPath = new RegExp(`^(?:${shortName}/)*${shortName}$`);
const httpsUrl = (value: unknown) => {
  try {
    return typeof value === 'string' && new URL(value).protocol === 'https:';
  } catch {
    return false;
  }
};
const cardNames: ReadonlySet<unknown> = new Set(['install', 'rescue']);
const optionalText = (value: unknown) =>
  value === undefined || (typeof value === 'string' && value.length > 0 && value.length < 200);
function validateCard(value: unknown, firmwares: ReadonlySet<string>): SdCardFile[] {
  if (!Array.isArray(value)) throw new Error('The release card files are invalid.');
  const paths = new Set<string>();
  for (const file of value as SdCardFile[]) {
    if (
      !file ||
      typeof file.path !== 'string' ||
      !sdCardPath.test(file.path) ||
      typeof file.asset !== 'string' ||
      !releaseFilename.test(file.asset) ||
      typeof file.sha256 !== 'string' ||
      !hash.test(file.sha256) ||
      !Number.isSafeInteger(file.bytes) ||
      file.bytes < 0 ||
      ![file.processor, file.title, file.author].every(optionalText) ||
      (file.source !== undefined && !httpsUrl(file.source)) ||
      (file.firmware !== undefined && !firmwares.has(file.firmware)) ||
      (file.card !== undefined && (file.firmware === undefined || !cardNames.has(file.card)))
    )
      throw new Error('A release card file is invalid.');
    const key = `${file.processor ?? ''}\n${file.firmware ?? ''}\n${file.card ?? ''}\n${file.path}`;
    if (paths.has(key)) throw new Error('A release card file is listed twice.');
    paths.add(key);
  }
  return value as SdCardFile[];
}
const calendarDate = (value: unknown) => {
  if (typeof value !== 'string' || !/^\d{4}-\d{2}-\d{2}$/.test(value)) return false;
  const date = new Date(value + 'T00:00:00Z');
  return !Number.isNaN(date.valueOf()) && date.toISOString().slice(0, 10) === value;
};
export function validateIndex(value: unknown): PatchIndex {
  const index = value as PatchIndex;
  if (
    index?.schema !== 2 ||
    typeof index.release !== 'string' ||
    !releaseTag.test(index.release) ||
    (index.built_utc !== undefined &&
      (typeof index.built_utc !== 'string' || Number.isNaN(Date.parse(index.built_utc)))) ||
    !index.patches ||
    typeof index.patches !== 'object' ||
    Array.isArray(index.patches) ||
    !Array.isArray(index.firmwares) ||
    !index.firmwares.length
  )
    throw new Error('The release index is invalid.');
  if (
    index.notes !== undefined &&
    (!index.notes ||
      typeof index.notes.name !== 'string' ||
      !releaseFilename.test(index.notes.name) ||
      !index.notes.name.endsWith('.md'))
  )
    throw new Error('The release notes entry is invalid.');
  const seen = new Set();
  const seenIds = new Set<string>();
  const patched = new Set<string>();
  const firmwares: PatchFirmware[] = [];
  for (const entry of index.firmwares) {
    if (!entry || typeof entry !== 'object')
      throw new Error('A supported firmware entry is invalid.');
    const patchless = entry.image_mode === 'xpp-sd-boot-v2';
    const filename = index.patches[entry.sha256];
    const patchBytes = entry.patch_bytes;
    const validPatch = patchless
      ? filename === undefined &&
        entry.patch_sha256 === undefined &&
        patchBytes === undefined &&
        typeof entry.release_manifest === 'string' &&
        releaseFilename.test(entry.release_manifest)
      : filename !== undefined &&
        /^[a-zA-Z0-9][a-zA-Z0-9_.-]*\.fmpatch$/.test(filename) &&
        typeof entry.patch_sha256 === 'string' &&
        hash.test(entry.patch_sha256) &&
        typeof patchBytes === 'number' &&
        Number.isSafeInteger(patchBytes) &&
        patchBytes > 0 &&
        patchBytes <= 64 * 1024 * 1024;
    if (
      !hash.test(entry.sha256) ||
      seen.has(entry.sha256) ||
      !calendarDate(entry.release_date) ||
      !validPatch ||
      !Number.isSafeInteger(entry.bytes) ||
      entry.bytes <= 0 ||
      !Array.isArray(entry.boot_instructions) ||
      !entry.boot_instructions.length ||
      entry.boot_instructions.length > 20 ||
      !entry.boot_instructions.every(
        (step) => typeof step === 'string' && step.length && step.length < 2000,
      ) ||
      !Array.isArray(entry.mods) ||
      !entry.mods.every((name) => typeof name === 'string' && name.length > 0) ||
      ![entry.id, entry.model, entry.version].every((v) => typeof v === 'string' && v.length) ||
      new URL(entry.download_url).protocol !== 'https:'
    )
      throw new Error('A supported firmware entry is invalid.');
    const downloads = entry.downloads;
    if (
      downloads !== undefined &&
      (!downloads ||
        typeof downloads !== 'object' ||
        Array.isArray(downloads) ||
        (downloads.sd_boot_v1 !== undefined && typeof downloads.sd_boot_v1 !== 'boolean') ||
        (downloads.sd_boot_v1_installable !== undefined &&
          typeof downloads.sd_boot_v1_installable !== 'boolean'))
    )
      throw new Error('The release download switches are invalid.');
    if (
      (entry.update_filename !== undefined &&
        (typeof entry.update_filename !== 'string' ||
          !/^[A-Z0-9]{1,8}\.DAT$/.test(entry.update_filename))) ||
      (downloads?.sd_boot_v1_installable && entry.update_filename === undefined)
    )
      throw new Error('The release update file name is invalid.');
    firmwares.push({
      ...entry,
      downloads: {
        sd_boot_v1: downloads?.sd_boot_v1 ?? false,
        sd_boot_v1_installable: downloads?.sd_boot_v1_installable ?? false,
      },
    });
    seen.add(entry.sha256);
    seenIds.add(entry.id);
    if (!patchless) patched.add(entry.sha256);
  }
  if (
    Object.keys(index.patches).length !== patched.size ||
    new Set(Object.values(index.patches)).size !== patched.size ||
    !Object.keys(index.patches).every((sha) => patched.has(sha))
  )
    throw new Error('The release patch map is inconsistent.');
  return {
    ...index,
    firmwares,
    ...(index.sd_card_files === undefined
      ? {}
      : { sd_card_files: validateCard(index.sd_card_files, seenIds) }),
  };
}

/** Check a downloaded patch against its index entry; it must build the expected output set. */
export async function verifyPatch<S extends OutputSet = 'boot'>(
  index: PatchIndex,
  entry: PatchFirmware,
  data: Uint8Array,
  expected: S = 'boot' as S,
): Promise<PatchMetadata<SetOutputs[S]>> {
  if (typeof entry.patch_sha256 !== 'string' || typeof entry.patch_bytes !== 'number')
    throw new Error('This firmware entry has no downloadable patch.');
  if (data.length !== entry.patch_bytes || (await sha256(data)) !== entry.patch_sha256)
    throw new Error('The downloaded patch failed its integrity check.');
  const inspected = inspectPatch(data);
  const { meta, program } = inspected;
  if (
    inspected.set !== expected ||
    meta.source.sha256 !== entry.sha256 ||
    meta.source.bytes !== entry.bytes ||
    meta.firmware !== entry.id ||
    meta.release !== index.release ||
    (entry.downloads.sd_boot_v1_installable &&
      (inspected.set !== 'boot' || !inspected.meta.outputs.fpupdate)) ||
    !Array.isArray(meta.mods) ||
    !meta.mods.every((name) => typeof name === 'string') ||
    (await sha256(program)) !== meta.program_sha256
  )
    throw new Error('The patch does not match its release index.');
  return meta as PatchMetadata<SetOutputs[S]>;
}
