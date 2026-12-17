import { expect, test } from 'vite-plus/test';
import type { SdCardFile, PatchFirmware } from '../../patch/catalog';
import type { Firmware } from '../../catalog';
import { storeName, validateOtaRelease, type SdBootV2Release } from '../../ota/release';
import {
  sdBootV2Files,
  sdBootV2Plan,
  conflicting,
  offered,
  releaseCameras,
  type CardCamera,
} from './plan';

import { initialCameraSelection } from './selection';

const digest = (c: string) => c.repeat(64);
const release = (id: string, mods: number, sha: string) =>
  ({
    id,
    model: id.toUpperCase(),
    version: '1.00',
    sha256: sha,
    mods: Array(mods).fill('m'),
  }) as PatchFirmware;
const camera = (id: string, processor = 'EXR Processor II'): CardCamera => ({
  id,
  model: id,
  version: '1.00',
  processor,
  mods: ['recipes'],
  download_url: 'https://example.org/',
});
const file = (path: string, sha: string, processor?: string): SdCardFile => ({
  path,
  asset: storeName(sha),
  sha256: sha,
  bytes: 3,
  ...(processor ? { processor } : {}),
});
const firmwareFile = (path: string, sha: string, firmware: string): SdCardFile => ({
  path,
  asset: storeName(sha),
  sha256: sha,
  bytes: 3,
  firmware,
});

test('the checklist lists cameras whose processor has complete SD boot files, most mods first', () => {
  const catalog = [
    { sha256: digest('a'), processor: 'EXR Processor II' },
    { sha256: digest('b'), processor: 'EXR Processor II' },
  ] as Firmware[];
  const card = [
    file('FFBOOT.BIN', digest('1'), 'EXR Processor II'),
    file('FFSYS.BIN', digest('2'), 'EXR Processor II'),
    file('FM_EXR2.BIN', digest('3'), 'EXR Processor II'),
  ];
  const cameras = releaseCameras(
    [
      release('x70-110', 3, digest('a')),
      release('xe2-411', 9, digest('b')),
      release('x-c', 20, digest('c')),
    ],
    catalog,
    card,
  );
  expect(cameras.map((entry) => [entry.id, entry.mods.length])).toEqual([
    ['XE2-411', 9],
    ['X70-110', 3],
  ]);
  const partial = card.slice(0, 2);
  expect(releaseCameras([release('x70-110', 3, digest('a'))], catalog, partial)).toEqual([]);
  expect(releaseCameras([release('x70-110', 3, digest('a'))], catalog, [])).toEqual([]);
});

test('X-Processor Pro cameras need their own firmware-scoped SD boot files', () => {
  const catalog = [{ sha256: digest('a'), processor: 'X-Processor Pro' }] as Firmware[];
  const releaseCard = [
    firmwareFile('FFBOOT.BIN', digest('1'), 'xt20-211'),
    firmwareFile('FFSYS.BIN', digest('2'), 'xt20-211'),
    firmwareFile('FFAUTO.BIN', digest('3'), 'xt20-211'),
  ];
  const releases = [release('xt20-211', 4, digest('a'))];
  expect(releaseCameras(releases, catalog, releaseCard).map((entry) => entry.id)).toEqual([
    'XT20-211',
  ]);
  for (const name of ['FFBOOT.BIN', 'FFSYS.BIN', 'FFAUTO.BIN'])
    expect(
      releaseCameras(
        releases,
        catalog,
        releaseCard.filter((entry) => entry.path !== name),
      ),
    ).toEqual([]);
});

test('an X-Processor Pro plan writes its boot files, manifests, store files and optional LUTs', () => {
  const card = [
    firmwareFile('FFBOOT.BIN', digest('1'), 'xt20-211'),
    firmwareFile('FFSYS.BIN', digest('2'), 'xt20-211'),
    firmwareFile('FFAUTO.BIN', digest('3'), 'xt20-211'),
    file('FUJIMOD/LUTS/FUJI.CUB', digest('4')),
    file('FUJIMOD/RECIPES/A.JSN', digest('5')),
  ];
  const releases = new Map<string, SdBootV2Release>([
    [
      'XT20-211',
      {
        firmware: 'XT20-211',
        version: '1',
        fs: { '/firmware.patch': { sha256: digest('6'), size: 7 } },
      },
    ],
  ]);
  const cameraWithLut = {
    ...camera('XT20-211', 'X-Processor Pro'),
    mods: ['recipes', 'lut-live-preview'],
  };
  const plan = sdBootV2Plan({
    cameras: [cameraWithLut],
    card,
    releases,
    excluded: new Set(),
  });
  expect(plan.problems).toEqual([]);
  expect(plan.files.map((entry) => entry.path).sort()).toEqual([
    'FFAUTO.BIN',
    'FFBOOT.BIN',
    'FFSYS.BIN',
    'FUJIMOD/LUTS/FUJI.CUB',
    'FUJIMOD/RECIPES/A.JSN',
    `FUJIMOD/SYSTEM/STORE/${storeName(digest('6'))}`,
    'FUJIMOD/SYSTEM/XT20-211/A.JSN',
    'FUJIMOD/SYSTEM/XT20-211/STATE.JSN',
  ]);
  const withoutLut = sdBootV2Plan({
    cameras: [{ ...cameraWithLut, mods: ['recipes'] }],
    card,
    releases,
    excluded: new Set(),
  });
  expect(withoutLut.files.map((entry) => entry.path)).not.toContain('FUJIMOD/LUTS/FUJI.CUB');
});

test('store names and release manifests follow the camera update layer', () => {
  expect(storeName('e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855')).toBe(
    'E3B0C442.98F',
  );
  const fs = { '/firmware.patch': { sha256: digest('a'), size: 3 } };
  expect(validateOtaRelease({ firmware: 'X70-110', version: '1', fs }, 'X70-110').fs).toEqual(fs);
  for (const value of [
    { firmware: 'XE2-411', version: '1', fs },
    { firmware: 'X70-110', version: '1', date: '21 Nov', fs },
    { firmware: 'X70-110', version: '1', commit: 'not-hex', fs },
    { firmware: 'X70-110', version: '1', fs: { 'firmware.patch': fs['/firmware.patch'] } },
    { firmware: 'X70-110', version: '1', fs: { '/a/../b': fs['/firmware.patch'] } },
    // Two contents under one store name would overwrite each other on the card.
    {
      firmware: 'X70-110',
      version: '1',
      fs: {
        '/a': { sha256: digest('a'), size: 1 },
        '/b': { sha256: `${'a'.repeat(11)}${'b'.repeat(53)}`, size: 1 },
      },
    },
  ])
    expect(() => validateOtaRelease(value, 'X70-110')).toThrow();
});

test('the plan writes boot files, chosen card files, both manifests and one copy of each store file', () => {
  const card = [
    file('FFBOOT.BIN', digest('1'), 'EXR Processor II'),
    file('FFSYS.BIN', digest('2'), 'EXR Processor II'),
    file('FM_EXR2.BIN', digest('3'), 'EXR Processor II'),
    file('FUJIMOD/RECIPES/A.JSN', digest('4')),
    file('FUJIMOD/RECIPES/B.JSN', digest('5')),
  ];
  const shared = { sha256: digest('6'), size: 10 };
  const releases = new Map<string, SdBootV2Release>([
    ['X70-110', { firmware: 'X70-110', version: '1', fs: { '/etc/ssl/cert.pem': shared } }],
    [
      'XE2-411',
      {
        firmware: 'XE2-411',
        version: '1',
        date: '2026-11-21',
        commit: 'c'.repeat(40),
        fs: { '/etc/ssl/cert.pem': shared, '/firmware.patch': { sha256: digest('7'), size: 5 } },
      },
    ],
  ]);
  const plan = sdBootV2Plan({
    cameras: [camera('X70-110'), camera('XE2-411')],
    card,
    releases,
    excluded: new Set(['FUJIMOD/RECIPES/B.JSN']),
  });
  expect(plan.problems).toEqual([]);
  expect(plan.files.map((entry) => entry.path).sort()).toEqual([
    'FFBOOT.BIN',
    'FFSYS.BIN',
    'FM_EXR2.BIN',
    'FUJIMOD/RECIPES/A.JSN',
    `FUJIMOD/SYSTEM/STORE/${storeName(digest('6'))}`,
    `FUJIMOD/SYSTEM/STORE/${storeName(digest('7'))}`,
    'FUJIMOD/SYSTEM/X70-110/A.JSN',
    'FUJIMOD/SYSTEM/X70-110/STATE.JSN',
    'FUJIMOD/SYSTEM/XE2-411/A.JSN',
    'FUJIMOD/SYSTEM/XE2-411/STATE.JSN',
  ]);
  const manifest = plan.files.find((entry) => entry.path === 'FUJIMOD/SYSTEM/XE2-411/A.JSN')!;
  expect(manifest.from === 'data' && JSON.parse(new TextDecoder().decode(manifest.data))).toEqual({
    gen: 1,
    version: '1',
    date: '2026-11-21',
    commit: 'c'.repeat(40),
    fs: { '/etc/ssl/cert.pem': digest('6'), '/firmware.patch': digest('7') },
  });
});

test('missing boot files or release manifests stop the download', () => {
  const plan = sdBootV2Plan({
    cameras: [camera('X70-110')],
    card: [file('FFBOOT.BIN', digest('1'), 'EXR Processor II')],
    releases: new Map(),
    excluded: new Set(),
  });
  expect(plan.problems).toEqual([
    'This release has no FFSYS.BIN, FM_EXR2.BIN for EXR Processor II cameras.',
    'The X70-110 release files are unavailable.',
  ]);
  expect(
    sdBootV2Plan({ cameras: [], card: [], releases: new Map(), excluded: new Set() }).problems,
  ).toHaveLength(1);
  expect(sdBootV2Files([], 'Other').missing).toEqual([]);
});

test('cameras whose root files differ from the chosen cameras’ cannot join the card', () => {
  const card = [
    file('FFBOOT.BIN', digest('1'), 'EXR Processor II'),
    file('FFSYS.BIN', digest('2'), 'EXR Processor II'),
    file('FM_EXR2.BIN', digest('3'), 'EXR Processor II'),
    firmwareFile('FFBOOT.BIN', digest('4'), 'xt20-211'),
    firmwareFile('FFSYS.BIN', digest('5'), 'xt20-211'),
    firmwareFile('FFAUTO.BIN', digest('6'), 'xt20-211'),
    firmwareFile('FFBOOT.BIN', digest('7'), 'xh1-215'),
    firmwareFile('FFSYS.BIN', digest('8'), 'xh1-215'),
    firmwareFile('FFAUTO.BIN', digest('9'), 'xh1-215'),
  ];
  const x70 = camera('X70-110');
  const xe2 = camera('XE2-411');
  const xt20 = camera('XT20-211', 'X-Processor Pro');
  const xh1 = camera('XH1-215', 'X-Processor Pro');
  const all = [x70, xe2, xt20, xh1];
  expect([...conflicting(all, [x70], card)]).toEqual(['XT20-211', 'XH1-215']);
  expect([...conflicting(all, [x70, xe2], card)]).toEqual(['XT20-211', 'XH1-215']);
  expect(conflicting([x70, xe2], [x70, xe2], card).size).toBe(0);
  expect(conflicting(all, [xt20], card)).toEqual(new Set(['X70-110', 'XE2-411', 'XH1-215']));
  expect(conflicting([xt20, xh1], [xh1], card)).toEqual(new Set(['XT20-211']));
  expect([...conflicting(all, [], card)]).toEqual([]);
});

test('recipe and film files are offered only to cameras whose release has the mod that reads them', () => {
  const recipe = file('FUJIMOD/RECIPES/A.JSN', digest('a'));
  const film = file('FUJIMOD/FILMS/A.FLM', digest('b'));
  const lut = file('FUJIMOD/LUTS/FUJI.CUB', digest('d'));
  const other = file('FUJIMOD/NOTES.TXT', digest('c'));
  const plain = { ...camera('X70-110'), mods: ['fujimod'] };
  expect([recipe, film, lut, other].map((entry) => offered(entry, [plain]))).toEqual([
    false,
    false,
    false,
    true,
  ]);
  expect(offered(recipe, [plain, camera('XE2-411')])).toBe(true);
  expect(offered(film, [{ ...plain, mods: ['card-films'] }])).toBe(true);
  expect(offered(lut, [{ ...plain, mods: ['lut-live-preview'] }])).toBe(true);
});

test('a firmware’s own SD card files never join other cameras’ cards', () => {
  const card = [
    file('FFBOOT.BIN', digest('1'), 'EXR Processor II'),
    file('FFSYS.BIN', digest('2'), 'EXR Processor II'),
    file('FM_EXR2.BIN', digest('3'), 'EXR Processor II'),
    { ...file('FUJIMOD/SETTINGS.JSN', digest('4')), firmware: 'xt4-212', card: 'rescue' },
    file('FUJIMOD/NOTES.TXT', digest('5')),
  ];
  const plan = sdBootV2Plan({
    cameras: [camera('X70-110')],
    card,
    releases: new Map([['X70-110', { firmware: 'X70-110', version: '1', fs: {} }]]),
    excluded: new Set(),
  });
  expect(plan.problems).toEqual([]);
  expect(plan.files.map((entry) => entry.path)).not.toContain('FUJIMOD/SETTINGS.JSN');
  expect(plan.files.map((entry) => entry.path)).toContain('FUJIMOD/NOTES.TXT');
});

test('home and release downloads start with every compatible camera, including later processors', () => {
  const cameras = [
    camera('X70'),
    camera('X-E2'),
    camera('X-E2S'),
    camera('X-T20', 'Pro'),
    camera('X-T5', 'XP5'),
  ];
  const files = [
    file('FFBOOT.BIN', digest('a'), 'EXR Processor II'),
    file('FFBOOT.BIN', digest('b'), 'Pro'),
    file('OTHER.BIN', digest('c'), 'XP5'),
  ];
  for (const params of [undefined, new URLSearchParams('view=notes')]) {
    expect([...initialCameraSelection(cameras, files, params).ids]).toEqual([
      'X70',
      'X-E2',
      'X-E2S',
      'X-T5',
    ]);
  }
  const select = (query: string) =>
    initialCameraSelection(cameras, files, new URLSearchParams(query));
  expect([...select('body=xe2s').ids]).toEqual(['X-E2S']);
  expect([...select('body=x70&body=xe2s').ids]).toEqual(['X70', 'X-E2S']);
  expect([...select('body=xt20&body=xt5').ids]).toEqual(['X-T20', 'X-T5']);
  for (const query of ['body=x70&body=unknown', 'body=xt20&body=x70']) {
    expect(select(query).ids.size).toBe(0);
    expect(select(query).error).toBeTruthy();
  }
});

test('a model folder binds the manifest to one firmware version', () => {
  const cameras = [camera('X100VI-131'), camera('X100VI-132')];
  const releases = new Map(cameras.map(({ id }) => [id, { firmware: id, version: '1', fs: {} }]));
  expect(conflicting(cameras, [cameras[0]], [])).toEqual(new Set(['X100VI-132']));
  const { files, problems } = sdBootV2Plan({ cameras, card: [], releases, excluded: new Set() });
  expect(problems).toContain('Choose one firmware version for X100VI-132.');
  const manifests = files.filter((file) => file.path === 'FUJIMOD/SYSTEM/X100VI/A.JSN');
  expect(manifests).toHaveLength(1);
  const [manifest] = manifests;
  if (manifest.from !== 'data') throw Error('Expected an inline manifest.');
  expect(JSON.parse(new TextDecoder().decode(manifest.data)).firmware).toBe('X100VI-131');
});
