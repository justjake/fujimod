import { expect, test } from 'vite-plus/test';
import { validateIndex, verifyPatch } from './catalog.ts';

const stock = 'a'.repeat(64);
const exrStock = 'b'.repeat(64);
const patchSha = 'c'.repeat(64);
const shared = {
  bytes: 1024,
  release_date: '2026-01-01',
  download_url: 'https://example.org/',
  boot_instructions: ['Copy files.'],
  mods: ['film-sims'],
  downloads: { sd_boot_v1: true, sd_boot_v1_installable: false },
};
function xppEntry() {
  return {
    ...shared,
    id: 'xt20-211',
    model: 'X-T20',
    version: '2.11',
    sha256: stock,
    image_mode: 'xpp-sd-boot-v2',
    release_manifest: 'XT20-211-latest.json',
  };
}
function exrEntry() {
  return {
    ...shared,
    id: 'x-e2-400',
    model: 'X-E2',
    version: '4.00',
    sha256: exrStock,
    patch_sha256: patchSha,
    patch_bytes: 128,
  };
}
const xppCardFiles = [
  {
    path: 'FFBOOT.BIN',
    asset: 'FFBOOT.BIN',
    sha256: 'd'.repeat(64),
    bytes: 4096,
    firmware: 'xt20-211',
  },
  {
    path: 'FFSYS.BIN',
    asset: 'FFSYS.BIN',
    sha256: 'e'.repeat(64),
    bytes: 8192,
    firmware: 'xt20-211',
  },
  {
    path: 'FFAUTO.BIN',
    asset: 'FFAUTO.BIN',
    sha256: 'f'.repeat(64),
    bytes: 2048,
    firmware: 'xt20-211',
  },
];
function index(firmwares: unknown[], patches: Record<string, string> = {}) {
  return { schema: 2, release: 'v2', patches, firmwares };
}

test('accepts a pure xpp-sd-boot-v2 index without patches', () => {
  const validated = validateIndex(index([xppEntry()], {}));
  expect(validated.firmwares).toHaveLength(1);
  expect(validated.firmwares[0]).toMatchObject({
    id: 'xt20-211',
    image_mode: 'xpp-sd-boot-v2',
    release_manifest: 'XT20-211-latest.json',
  });
  const validatedCard = validateIndex({
    ...index([xppEntry()], {}),
    sd_card_files: xppCardFiles,
  });
  expect(validatedCard.sd_card_files).toHaveLength(3);
});

test('accepts a mixed EXR II patched and X-T20 xpp-sd-boot-v2 index', () => {
  const validated = validateIndex(
    index([exrEntry(), xppEntry()], { [exrStock]: 'test.fmpatch' }),
  );
  expect(validated.firmwares.map((entry) => entry.id)).toEqual(['x-e2-400', 'xt20-211']);
});

test('still rejects a non-XPP entry missing its patch or patch metadata', () => {
  expect(() => validateIndex(index([exrEntry()], {}))).toThrow(/invalid/);
  for (const missing of ['patch_sha256', 'patch_bytes'] as const) {
    const entry = { ...exrEntry() } as Record<string, unknown>;
    delete entry[missing];
    expect(() => validateIndex(index([entry], { [exrStock]: 'test.fmpatch' }))).toThrow(
      /invalid/,
    );
  }
});

test('rejects an xpp-sd-boot-v2 entry with stray patch metadata', () => {
  expect(() =>
    validateIndex(
      index([{ ...xppEntry(), release_manifest: undefined }], {}),
    ),
  ).toThrow(/invalid/);
  expect(() =>
    validateIndex(
      index([{ ...xppEntry(), release_manifest: '../XT20-211-latest.json' }], {}),
    ),
  ).toThrow(/invalid/);
  expect(() => validateIndex(index([xppEntry()], { [stock]: 'test.fmpatch' }))).toThrow(
    /invalid/,
  );
  for (const extra of [{ patch_sha256: patchSha }, { patch_bytes: 128 }]) {
    expect(() => validateIndex(index([{ ...xppEntry(), ...extra }], {}))).toThrow(/invalid/);
  }
});

test('rejects an orphan key in the patch map', () => {
  expect(() =>
    validateIndex(
      index([exrEntry(), xppEntry()], {
        [exrStock]: 'test.fmpatch',
        [stock]: 'stray.fmpatch',
      }),
    ),
  ).toThrow(/invalid|inconsistent/);
});

test('verifyPatch refuses an entry without patch metadata', async () => {
  const validated = validateIndex(index([xppEntry()], {}));
  await expect(
    verifyPatch(validated, validated.firmwares[0], new Uint8Array(0)),
  ).rejects.toThrow(/patch/i);
});
