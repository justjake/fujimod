/** Add an explicitly supplied X-Pro2 graph and module to a local FujiMod runtime. */
import { createHash } from 'node:crypto';
import { existsSync } from 'node:fs';
import { copyFile, mkdir, readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import type { ControlInput } from 'fujimod/emulator';
import type { Catalog, Firmware } from '../src/catalog.ts';
import { validateCatalog } from '../src/catalog.ts';
import { unavailableControls } from '../devices/xpro2/physical-controls.ts';
import versions from '../../../catalog/firmware-versions.generated.json' with { type: 'json' };

type StockGraph = {
  schema: number;
  firmwareId: string;
  firmware: { sha256: string; size: number };
  devices: { kind: string };
  scene?: { images: string };
  contactDriver: {
    catalog: ControlInput[];
    actuators: { id: string }[];
    interfaces: unknown[];
  };
};

const [directory, graphPath, bundle, baseCatalogPath] = process.argv.slice(2);
if (!directory || !graphPath || !bundle)
  throw Error('Usage: node scripts/stage-xpro2-runtime.ts OUTPUT GRAPH BUNDLE [BASE_CATALOG]');

const firmwareId = 'xpro2-511';
const stock = versions.releases.find((entry) => entry.firmware_id === firmwareId);
const { graph } = JSON.parse(await readFile(graphPath, 'utf8')) as { graph: StockGraph };
if (
  !stock ||
  graph?.schema !== 1 ||
  graph.firmwareId !== firmwareId ||
  graph.firmware?.sha256 !== stock.update_sha256 ||
  graph.firmware.size !== 53543908 ||
  graph.devices?.kind !== 'xpp' ||
  !graph.scene?.images ||
  !Array.isArray(graph.contactDriver?.catalog) ||
  !Array.isArray(graph.contactDriver.actuators) ||
  !Array.isArray(graph.contactDriver.interfaces)
)
  throw Error('Expected the stock X-Pro2 5.11 XPP graph with RGB scene input.');

const wired = new Set([
  'selector.up',
  'selector.down',
  'selector.left',
  'selector.right',
  'menu_ok_button',
  'disp_back_button',
  'shutter_half',
  'shutter_full',
]);
const existing = graph.contactDriver.catalog;
if (
  existing.some((input) => input.supported && !wired.has(input.id)) ||
  graph.contactDriver.actuators.some(({ id }) => !wired.has(id)) ||
  graph.contactDriver.interfaces.length
)
  throw Error('X-Pro2 graph enables an unverified physical control.');
const shutterStages = [
  { id: 'shutter_half', label: 'Shutter half-press' },
  { id: 'shutter_full', label: 'Shutter full-press' },
];
graph.contactDriver.catalog = [
  ...existing.filter(({ id }) => wired.has(id)),
  ...shutterStages
    .filter(({ id }) => !existing.some((input) => input.id === id))
    .map((stage) => ({
      ...stage,
      kind: 'button',
      supported: false,
      unavailable: 'The current X-Pro2 runtime lacks this shutter contact.',
    })),
  ...unavailableControls,
];

const outputCatalog = join(directory, 'catalog.json');
const sourceCatalog =
  baseCatalogPath ?? (existsSync(outputCatalog) ? outputCatalog : 'public/catalog.json');
const base = validateCatalog(JSON.parse(await readFile(sourceCatalog, 'utf8')) as Catalog);
const entry: Firmware = {
  id: firmwareId,
  body: 'xpro2',
  model: stock.product,
  processor: 'X-Processor Pro',
  version: stock.version,
  sha256: stock.update_sha256,
  bytes: graph.firmware.size,
  download_url: stock.download_url,
  release_date: '',
  ...base.firmwares.find((item) => item.id === firmwareId && item.sha256 === stock.update_sha256),
  emulate: { bundle: 'runtime/xpro2-511/', sceneInput: true, maturity: 'early' },
};
delete entry.device;
const catalog = validateCatalog({
  ...base,
  firmwares: [
    ...base.firmwares.filter((item) => item.id !== firmwareId || item.sha256 !== entry.sha256),
    entry,
  ],
});

const manifest = {
  schema: 1,
  abi: 1,
  module: 'camera.mjs',
  wasm: 'camera.wasm',
  construction: 'session',
  executionPolicy: 'exact',
  dmpCpuRenderer: true,
  session: graph,
  ticksPerSecond: 48_000_000,
  bootTicks: 1_000_000,
  output: 0,
};

const receipt = JSON.parse(await readFile(join(bundle, 'build.json'), 'utf8')) as {
  loader_sha256: string;
  wasm_sha256: string;
};
const files = [
  ['camera.mjs', receipt.loader_sha256],
  ['camera.wasm', receipt.wasm_sha256],
] as const;
for (const [file, hash] of files)
  if (
    createHash('sha256')
      .update(await readFile(join(bundle, file)))
      .digest('hex') !== hash
  )
    throw Error(`Bundle receipt mismatch: ${file}`);

const destination = join(directory, 'xpro2-511');
await mkdir(destination, { recursive: true });
await Promise.all(files.map(([file]) => copyFile(join(bundle, file), join(destination, file))));
await writeFile(join(destination, 'wasm.json'), JSON.stringify(manifest) + '\n');
await writeFile(outputCatalog, JSON.stringify(catalog, null, 2) + '\n');
