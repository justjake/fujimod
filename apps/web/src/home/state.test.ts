import { expect, test } from 'vite-plus/test';
import type { Catalog, Firmware } from '../catalog';
import type { PatchFirmware } from '../patch/catalog';
import type { LoadedRelease } from '../patch/release';
import { supportedCameras } from './state';

const xppSha = 'a'.repeat(64);
const plainSha = 'b'.repeat(64);
const exrSha = 'c'.repeat(64);
const patchSha = 'd'.repeat(64);

const shared = {
  bytes: 1024,
  release_date: '2026-01-01',
  download_url: 'https://example.org/',
  boot_instructions: ['Copy files.'],
  mods: ['film-sims'],
  downloads: { sd_boot_v1: true, sd_boot_v1_installable: false },
};
const xppReleaseEntry: PatchFirmware = {
  ...shared,
  id: 'xt20-211',
  model: 'X-T20',
  version: '2.11',
  sha256: xppSha,
  image_mode: 'xpp-sd-boot-v2',
  release_manifest: 'XT20-211-latest.json',
};
const exrReleaseEntry: PatchFirmware = {
  ...shared,
  id: 'x-e2-400',
  model: 'X-E2',
  version: '4.00',
  sha256: exrSha,
  patch_sha256: patchSha,
  patch_bytes: 128,
};

function firmware(overrides: Partial<Firmware> & Pick<Firmware, 'id' | 'sha256'>): Firmware {
  return {
    body: 'xt20',
    model: 'X-T20',
    version: '2.11',
    bytes: 1024,
    download_url: 'https://example.org/',
    release_date: '2026-01-01',
    ...overrides,
  };
}

function release(
  firmwares: PatchFirmware[],
  patches: Record<string, string> = {},
): LoadedRelease {
  return {
    schema: 2,
    release: 'v2',
    patches,
    firmwares,
    assetBase: 'https://fujimod.com/releases/v2/',
    tag: 'v2',
    name: 'Release 2',
    published_at: '2026-10-26T00:00:00Z',
    prerelease: false,
  };
}

function catalog(firmwares: Firmware[]): Catalog {
  return { schema: 1, firmwares };
}

test('supportedCameras includes a patchless xpp-sd-boot-v2 entry with mod: true', () => {
  const xpp = firmware({ id: 'xt20-211', sha256: xppSha });
  const entries = supportedCameras(
    catalog([xpp]),
    release([xppReleaseEntry], {}),
  );
  expect(entries).toEqual([{ firmware: xpp, mod: true, emu: false }]);
});

test('supportedCameras omits a catalog entry without emulate, patch or xpp release entry', () => {
  const xpp = firmware({ id: 'xt20-211', sha256: xppSha });
  const plain = firmware({ id: 'x-t10-100', sha256: plainSha });
  const entries = supportedCameras(
    catalog([xpp, plain]),
    release([xppReleaseEntry], {}),
  );
  expect(entries.map((entry) => entry.firmware.sha256)).toEqual([xppSha]);
});

test('supportedCameras keeps EXR II patched entries mod: true with emu unchanged', () => {
  const exr = firmware({
    id: 'x-e2-400',
    sha256: exrSha,
    emulate: { bundle: 'x-e2-400.wasm', sceneInput: false },
  });
  const entries = supportedCameras(
    catalog([exr]),
    release([exrReleaseEntry, xppReleaseEntry], { [exrSha]: 'test.fmpatch' }),
  );
  expect(entries.find((entry) => entry.firmware.sha256 === exrSha)).toEqual({
    firmware: exr,
    mod: true,
    emu: true,
  });
});
