import { releaseStatus } from '../bodies/availability';
import { render } from '@solidjs/web';
import { flush } from 'solid-js';
import { afterEach, expect, test } from 'vite-plus/test';
import {
  byModel,
  outcomeLabel,
  phases,
  started,
  type FirmwareProgress,
  type TrackId,
} from './camera-progress';
import { CameraTable } from './cameras';
let dispose: (() => void) | undefined;
afterEach(() => {
  dispose?.();
  document.body.replaceChildren();
});
/** A small graph-resolved step list in the generated documents' shape. */
const TRACKS: {
  id: TrackId;
  phase: 'research' | 'emulator' | 'camera' | 'mods' | 'sd-card';
  title: string;
  steps: [string, string, string][];
}[] = [
  {
    id: 'static',
    phase: 'research',
    title: 'Static analysis',
    steps: [
      ['research', 'Update file registered', 'research'],
      ['analysis', 'Facts located', 'analysis'],
      ['boot-rom', 'Boot ROM', 'research'],
    ],
  },
  {
    id: 'emulator',
    phase: 'emulator',
    title: 'Emulator',
    steps: [
      ['rec', 'Boot', 'rec'],
      ['menu', 'Menus', 'menu'],
      ['stock/film-simulations', 'Film simulations', 'stock'],
      ['stock/ibis', 'IBIS', 'stock'],
      ['stock/sd', 'SD', 'stock'],
      [
        'firmware-update-stock-installs-in-emulator',
        'Updater',
        'firmware-update-stock-installs-in-emulator',
      ],
    ],
  },
  {
    id: 'camera',
    phase: 'camera',
    title: 'Camera',
    steps: [
      ['camera-identity', 'Identified', 'camera-identity'],
      ['camera-snapshot', 'State dumped', 'camera-snapshot'],
      ['camera-menu', 'Menus driven', 'camera-menu'],
      ['camera-restart', 'Restarts itself', 'camera-restart'],
    ],
  },
  {
    id: 'fujimod',
    phase: 'mods',
    title: 'FujiMod',
    steps: [
      ['mod-target', 'Mod target', 'mod-target'],
      ['mod-build', 'Built', 'mod-build'],
    ],
  },
  {
    id: 'sd',
    phase: 'sd-card',
    title: 'SD card and install',
    steps: [
      [
        'boot-rom-loads-sd-card-on-camera',
        'Boot ROM loads an SD card',
        'boot-rom-loads-sd-card-on-camera',
      ],
      [
        'sd-boot-v1-fujimod-boots-on-camera',
        'FujiMod boots from an SD card',
        'sd-boot-v1-fujimod-boots-on-camera',
      ],
    ],
  },
];
function step(id: string, label: string, stage: string, result: 'pass' | 'fail' | 'not-run') {
  return {
    id,
    label,
    stage,
    result,
    passed: result === 'pass' ? 1 : 0,
    total: 1,
    milestone: true,
  };
}
function progress(
  model: string,
  passed: string[],
  mods: Record<string, 'pass' | 'fail'> = {},
  version = '1.00',
): FirmwareProgress {
  return {
    firmware_id: `${model.toLowerCase()}-100`,
    model,
    version,
    facts: null,
    boot_rom: null,
    tracks: TRACKS.map((track) => ({
      id: track.id,
      title: track.title,
      phase: track.phase,
      stages: [],
      steps: [
        ...track.steps.map(([id, label, stage]) =>
          step(id, label, stage, passed.includes(id) ? 'pass' : 'not-run'),
        ),
        ...(track.id === 'fujimod'
          ? Object.entries(mods).map(([mod, result]) =>
              step('walkthroughs/' + mod, mod, 'walkthroughs', result),
            )
          : []),
      ],
    })),
    stock: {},
    mods,
  };
}
function result(document: FirmwareProgress, id: string, value: 'stale' | 'fail') {
  for (const entry of document.tracks)
    for (const step of entry.steps)
      if (step.id === id) {
        step.result = value;
        step.passed = 0;
        step.total = 1;
      }
}
function table(
  columns: Parameters<typeof CameraTable>[0]['columns'],
  documents: FirmwareProgress[],
  nextRelease: string[] = [],
  downloadable?: ReadonlySet<string>,
) {
  const host = document.createElement('div');
  document.body.append(host);
  dispose = render(
    () => (
      <CameraTable
        columns={columns}
        progress={byModel(documents)}
        nextRelease={new Set(nextRelease)}
        downloadable={downloadable}
      />
    ),
    host,
  );
  flush();
  return host;
}

test('each graph track reserves space for all of its tagged milestones', () => {
  const document = progress('X-E2S', [
    'research',
    'rec',
    'camera-identity',
    'mod-target',
    'mod-build',
  ]);
  const analysis = document.tracks[0]!.steps.find((step) => step.id === 'analysis')!;
  const boot = document.tracks[0]!.steps.find((step) => step.id === 'boot-rom')!;
  Object.assign(analysis, { result: 'partial', passed: 99, total: 100, detail: '99 of 100 facts' });
  Object.assign(boot, { result: 'pass', milestone: false });
  result(document, 'menu', 'stale');
  result(document, 'sd-boot-v1-fujimod-boots-on-camera', 'fail');
  const groups = phases(document);
  expect(groups.map((group) => [group.id, group.passed, group.steps.length])).toEqual([
    ['research', 1, 2],
    ['emulator', 1, 6],
    ['camera', 1, 4],
    ['mods', 2, 2],
    ['sd-card', 0, 2],
  ]);
  const host = table([[{ name: 'EXR Processor II', years: '', models: ['X-E2S'] }]], [document]);
  const bar = host.querySelector('[role="progressbar"]');
  expect(bar?.getAttribute('aria-valuenow')).toBe('5');
  expect(bar?.getAttribute('aria-valuemax')).toBe('16');
  const segments = [...host.querySelectorAll<HTMLElement>('.track-group')];
  expect(segments.map((segment) => segment.style.getPropertyValue('--outcomes'))).toEqual([
    '2',
    '6',
    '4',
    '2',
    '2',
  ]);
  expect(
    segments.map((segment) => Number.parseFloat(segment.style.getPropertyValue('--p'))),
  ).toEqual([50, (1 / 6) * 100, 25, 100, 0]);
});

test('stale outcomes display their last passing credit without a freshness label', () => {
  const document = progress('X70', ['rec']);
  const [first, second] = document.tracks[0]!.steps;
  Object.assign(first!, { result: 'stale', passed: 1, total: 1 });
  Object.assign(second!, { result: 'stale', passed: 0, total: 1 });
  const host = table([[{ name: 'EXR Processor II', years: '', models: ['X70'] }]], [document]);
  expect(host.querySelector('[role="progressbar"]')?.getAttribute('aria-valuenow')).toBe('2');
  const rows = [...host.querySelectorAll('.tip-group li')].slice(0, 2);
  expect(rows.map((row) => row.classList.contains('todo'))).toEqual([false, true]);
  expect(rows.map((row) => row.querySelector('.step-detail')?.textContent)).toEqual([
    'Passed',
    'Failed',
  ]);
  expect(host.querySelector('.tip')?.textContent).not.toMatch(/stale|previously/i);
});

test('a body in the next release keeps the engineering count as recorded', () => {
  const camera = progress('X70', ['rec']);
  const host = table(
    [[{ name: 'EXR Processor II', years: '', models: ['X70'] }]],
    [camera],
    [camera.firmware_id],
  );
  const bar = host.querySelector('[role="progressbar"]');
  expect(bar?.getAttribute('aria-label')).toBe('X70 progress, in the next release');
  expect(bar?.getAttribute('aria-valuenow')).toBe('1');
});

test('a model is started once any stage, stock feature or mod passes', () => {
  const partial = progress('X30', []);
  const film = partial.tracks[1]!.steps.find((step) => step.id === 'stock/film-simulations')!;
  Object.assign(film, { result: 'partial', passed: 1, total: 2, detail: '1 of 2' });
  expect(started(partial)).toBe(true);
  Object.assign(film, { result: 'stale' });
  expect(started(partial)).toBe(true);
  Object.assign(film, { result: 'fail', passed: 0, total: 1, detail: undefined });
  expect(started(partial)).toBe(false);
  expect(started(progress('X30', []))).toBe(false);
  expect(started(progress('X30', [], { a: 'fail' }))).toBe(false);
  expect(started(progress('X30', [], { a: 'pass' }))).toBe(true);
  expect(started(progress('X30', ['camera-snapshot']))).toBe(true);
  expect(started(progress('X30', ['research']))).toBe(true);
  expect(started(progress('X30', ['analysis']))).toBe(true);
});

test('the newest firmware version with progress represents its model', () => {
  const documents = byModel([
    progress('X-M1', ['research'], {}, '1.50'),
    progress('X-M1', ['research'], {}, '1.20'),
    progress('X-M1', ['research'], {}, '1.5'),
  ]);
  expect(documents['X-M1']?.version).toBe('1.50');
});

test('started models draw a bar; the others are listed as not started', () => {
  const host = table(
    [
      [
        {
          name: 'EXR Processor II',
          years: '2013–2016',
          models: ['X70', 'X30', 'X20'],
        },
      ],
    ],
    [progress('X70', ['research', 'rec']), progress('X30', [], { a: 'fail' })],
  );
  expect([...host.querySelectorAll('.progress-row .name')].map((row) => row.textContent)).toEqual([
    'X70',
  ]);
  expect(host.querySelector('.rest b')?.textContent).toBe('Not started');
  expect([...host.querySelectorAll('.rest span')].map((row) => row.textContent)).toEqual([
    'X30',
    'X20',
  ]);
  expect([...host.querySelectorAll('img')].map((image) => image.getAttribute('src'))).toEqual(
    ['X70', 'X30', 'X20'].map((model) => expect.stringContaining('/' + model + '.generated.svg')),
  );
  expect(host.querySelectorAll('.progress-row .progress-bar')).toHaveLength(1);
});

test('one tip is open at a time, whether tapped, hovered or focused', () => {
  const host = table(
    [[{ name: 'EXR Processor II', years: '', models: ['X70', 'X30'] }]],
    [progress('X70', ['research']), progress('X30', ['research'])],
  );
  const [a, b] = [...host.querySelectorAll<HTMLElement>('.bar')].map((bar) =>
    bar.querySelector<HTMLElement>('.progress-bar')!,
  );
  const open = () => [...host.querySelectorAll('.progress-bar.open')];
  const tap = (element: Element) => {
    element.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, pointerType: 'touch' }));
    element.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    flush();
  };
  tap(a!);
  expect(open()).toEqual([a]);
  tap(b!);
  expect(open()).toEqual([b]);
  tap(b!);
  expect(open()).toEqual([]);
  a!.dispatchEvent(new PointerEvent('pointerenter', { pointerType: 'mouse' }));
  flush();
  expect(open()).toEqual([a]);
  b!.focus();
  flush();
  expect(open()).toEqual([b]);
  document.body.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
  flush();
  expect(open()).toEqual([]);
});

test('the camera popover asks an owner for help until every camera step passes', () => {
  const host = table(
    [
      [
        {
          name: 'EXR Processor II',
          years: '',
          models: ['X-E2', 'X-E2S', 'X70'],
        },
      ],
    ],
    [
      progress('X-E2', ['research', 'rec']),
      progress('X-E2S', ['research', 'rec', 'camera-identity']),
      progress('X70', [
        'research',
        'rec',
        'camera-identity',
        'camera-snapshot',
        'camera-menu',
        'camera-restart',
      ]),
    ],
  );
  const help = [...host.querySelectorAll('.bar')].map(
    (bar) => bar.querySelector('.help')?.textContent,
  );
  expect(help).toEqual(['Have an X-E2? Help test it', 'Help test on your X-E2S', undefined]);
});

test('a started model missing from the generation list appears under Other cameras', () => {
  const host = table(
    [[{ name: 'EXR Processor II', years: '', models: ['X70'] }]],
    [progress('X-A2', ['research', 'rec'])],
  );
  const groups = [...host.querySelectorAll('.gen h4')].map((heading) => heading.textContent);
  expect(groups).toEqual(['EXR Processor II', 'Other cameras']);
  expect(host.querySelector('.progress-row .name')?.textContent).toBe('X-A2');
});

test('bodies in the next release are outlined and the legend names the outline', () => {
  const shipping = progress('X70', ['research']);
  const host = table(
    [
      [
        {
          name: 'EXR Processor II',
          years: '',
          models: ['X70', 'X30', 'X100V', 'X20'],
        },
      ],
    ],
    [shipping, progress('X30', ['research'])],
    [shipping.firmware_id],
  );
  const rows = [...host.querySelectorAll('.progress-row')].map((row) => [
    row.querySelector('.name')?.textContent,
    row.classList.contains('next-release'),
  ]);
  expect(rows).toEqual([
    ['X70', true],
    ['X30', false],
  ]);
  expect([...host.querySelectorAll('.rest span')].map((row) => row.textContent)).toEqual([
    'X100V',
    'X20',
  ]);
  expect(host.querySelector('.legend .next-release')?.textContent).toBe('Next release');
  expect(host.querySelector('.progress-heading')?.textContent).toBe('X701.00');
  const [bar] = [...host.querySelectorAll('.bar .progress-bar')];
  expect(bar?.querySelector('.help')?.textContent).toBe('Have an X70? Help test it');
});

test('a newly reported model can show progress before it has a drawing', () => {
  const host = table([], [progress('Future model', ['research'])]);
  expect(host.querySelector('.progress-row .name')?.textContent).toBe('Future model');
  expect(host.querySelector('.progress-row img')).toBeNull();
  expect(host.querySelector('[role=progressbar]')).not.toBeNull();
});

test('public results retain recorded grades when inputs need refreshing', () => {
  for (const [passed, total, expected] of [
    [0, 1, 'Failed'],
    [1, 1, 'Passed'],
    [3, 4, 'Partial'],
    [51, 51, 'Passed'],
  ] as const) {
    expect(outcomeLabel({ result: 'stale', passed, total })).toBe(expected);
  }
  expect(outcomeLabel({ result: 'stale', passed: 2, total: 11, detail: '2 of 11' })).toBe(
    '2 of 11',
  );
  expect(outcomeLabel({ result: 'not-run' })).toBe('Not run');
});

test('available downloads take priority over plans, independently of progress', () => {
  const models = ['X70', 'X-E2', 'X-T5'];
  const docs = models.map((m) => progress(m, ['research']));
  const host = table(
    [[{ name: 'Cameras', years: '', models }]],
    docs,
    docs.slice(0, 2).map((d) => d.firmware_id),
    new Set(['X70']),
  );
  expect([...host.querySelectorAll('.camera-status')].map((el) => el.textContent)).toEqual([
    'Download available',
    'Release planned',
    'Work in progress',
  ]);
  expect(host.querySelector('.next-release .name')?.textContent).toBe('X-E2');
});

test('a body without recorded development has its own status', () => {
  expect(releaseStatus(false, false)).toBe('Not started');
  expect(releaseStatus(false, false, progress('X30', []))).toBe('Not started');
  expect(releaseStatus(false, true)).toBe('Release planned');
  expect(releaseStatus(true, true)).toBe('Download available');
});
