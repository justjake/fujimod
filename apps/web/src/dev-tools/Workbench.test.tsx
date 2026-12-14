import { render } from '@solidjs/web';
import { flush } from 'solid-js';
import { afterEach, beforeAll, expect, test, vi } from 'vite-plus/test';
import { readFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { initialize } from 'fujimod';
import { Workbench } from './Workbench';
import { ownerChime } from './ShareAlert';
import { createTestCameraModel, testCamera } from './test-camera-model';
import { Direction, Layer, Level } from './log';

beforeAll(async () => {
  await initialize({
    module_or_path: await readFile(resolve('../../bindings/javascript/pkg/fujimod_bg.wasm')),
  });
});

let cleanup: (() => void) | undefined;
afterEach(() => {
  cleanup?.();
  cleanup = undefined;
  document.body.innerHTML = '';
  vi.restoreAllMocks();
});
function mount(model: Parameters<typeof Workbench>[0]['model'], remoteStatus?: string) {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(
    () => <Workbench model={model} usbSupported remoteStatus={remoteStatus} />,
    host,
  );
  cleanup = dispose;
  return host;
}
const button = (host: HTMLElement, name: string) =>
  [...host.querySelectorAll('button')].find(
    (node) => (node.getAttribute('aria-label') ?? node.textContent?.trim()) === name,
  )!;

test('camera tools wait for the initial read and appear when it finishes', () => {
  const fixture = createTestCameraModel({});
  fixture.add(
    testCamera('camera', { readingIdentity: true, identity: undefined, debugMode: 'unknown' }),
  );
  const host = mount(fixture.model);
  flush();
  expect(host.querySelector('.wb-loading')?.textContent).toBe('Reading camera details…');
  expect(host.textContent).not.toContain('No bulk generation result');
  expect(host.textContent).not.toContain('Could not be read');
  fixture.update('camera', () => testCamera('camera', { readingIdentity: false }));
  flush();
  expect(host.querySelector('.wb-loading')).toBeNull();
  expect(host.querySelector('.wb-kv')?.textContent).toContain('FUJIFILM');
});

test('firmware identity updates show public versions and a model-specific official update prompt', () => {
  const fixture = createTestCameraModel({});
  fixture.add(testCamera('camera', { identity: { product: 'X-T1', internalVersion: '2.30' } }));
  const host = mount(fixture.model);
  flush();
  expect(host.querySelector('.wb-firmware-update')!.textContent).toContain(
    'Unknown firmware version appears to be outdated.',
  );
  expect(host.querySelector<HTMLAnchorElement>('.wb-firmware-update a')!.href).toBe(
    'https://www.fujifilm-x.com/global/support/download/firmware/cameras/x-t1/',
  );
  fixture.update('camera', (camera) => ({
    ...camera,
    identity: { product: 'X-T1', internalVersion: '2.39' },
  }));
  flush();
  expect(host.querySelector('.wb-kv')!.textContent).toContain('5.52 · internal 2.39');
  expect(host.querySelector('.wb-firmware-update')).toBeNull();
  fixture.update('camera', (camera) => ({
    ...camera,
    identity: { product: 'X-M1', internalVersion: '1.61' },
  }));
  flush();
  expect(host.querySelector('.wb-kv')!.textContent).toContain('1.01 · internal 1.61');
  expect(host.querySelector('.wb-firmware-update')!.textContent).toContain(
    'Newer firmware is available.',
  );
});

test('the splash connects a camera and the workbench selects it', async () => {
  const test = createTestCameraModel({ next: () => testCamera('X100V') });
  const host = mount(test.model);
  flush();
  expect(host.querySelector('.td-enter h2')!.textContent).toBe('Enter service mode');
  host.querySelector<HTMLButtonElement>('button[aria-label="Connect camera"]')!.click();
  await vi.waitFor(() => {
    flush();
    expect(host.querySelector('.wb-camera h2')!.textContent).toBe('X100V');
  });
  expect(host.querySelector('.wb-cam.selected')!.textContent).toContain('X100V');
  expect(host.querySelector('.wb-state')!.textContent).toBe('Idle');
});

test('the splash shows the shared camera waiting status', () => {
  const host = mount(createTestCameraModel({}).model, 'Waiting for shared camera');
  flush();
  expect(host.querySelector('.wb-status')?.textContent).toBe('Waiting for shared camera');
});

test('the camera column appears only once more than one camera is known', () => {
  const test = createTestCameraModel({});
  test.add(testCamera('X100V'));
  const host = mount(test.model);
  test.append({
    camera: 'X100V',
    layer: Layer.Ff80,
    level: Level.Debug,
    direction: Direction.In,
    message: 'Device info · Product → X100V',
    sizes: { sent: 32, received: 128 },
  });
  flush();
  expect(host.querySelector('.cl-camera')).toBeNull();
  expect(host.querySelector('[aria-label="Log cameras"]')).toBeNull();
  expect(host.querySelector('.cl-size')!.textContent).toBe('32 / 128 B');
  test.add(testCamera('X70', { name: 'X70 simulator' }));
  flush();
  expect(host.querySelector('.cl-camera')!.textContent).toBe('X100V');
  const filter = [...host.querySelectorAll('[aria-label="Log cameras"] button')].find(
    (node) => node.textContent === 'X100V',
  ) as HTMLButtonElement;
  filter.click();
  flush();
  expect(host.querySelector('.cl-empty')!.textContent).toBe('No matching entries');
});

test('the Connection layer filters like every other layer', () => {
  const test = createTestCameraModel({});
  test.add(testCamera('X100V'));
  const host = mount(test.model);
  test.append({
    camera: 'X100V',
    layer: Layer.Connection,
    level: Level.Info,
    direction: Direction.Host,
    message: 'Sharing started',
  });
  flush();
  expect(host.querySelector('.cl-message')!.textContent).toBe('Sharing started');
  button(host, 'Connection').click();
  flush();
  expect(host.querySelector('.cl-message')).toBeNull();
});

test('a camera held by a remote shows who holds it and disables every tool', () => {
  const test = createTestCameraModel({});
  test.add(
    testCamera('X100V', {
      session: { kind: 'remote', controller: 'peer-1', reason: 'fujimod-capture' },
    }),
  );
  const host = mount(test.model);
  flush();
  expect(host.querySelector('.wb-state')!.textContent).toBe('In use by fujimod-capture');
  for (const name of ['Dump configuration', 'Enable debug mode'])
    expect(button(host, name).disabled).toBe(true);
  expect(host.querySelector('[aria-labelledby="wb-memory"]')).toBeNull();
});

test('sharing is an Off/On control on the camera card and never disables the tools', async () => {
  const test = createTestCameraModel({});
  test.add(testCamera('X100V'));
  const host = mount(test.model);
  flush();
  const on = [...host.querySelectorAll('[aria-label="Sharing"] button')].find(
    (node) => node.textContent === 'On',
  ) as HTMLButtonElement;
  on.click();
  await vi.waitFor(() => {
    flush();
    expect(host.querySelector('.wb-tag')!.textContent).toBe('Shared · 0');
  });
  expect(test.sharingCalls).toEqual([['X100V', true]]);
  expect(button(host, 'Dump configuration').disabled).toBe(false);
});

test('a shared camera that goes away keeps its link, chimes and reconnects from the alert', async () => {
  if (!HTMLDialogElement.prototype.showModal)
    HTMLDialogElement.prototype.showModal = function (this: HTMLDialogElement) {
      this.open = true;
    };
  if (!HTMLDialogElement.prototype.close)
    HTMLDialogElement.prototype.close = function (this: HTMLDialogElement) {
      this.open = false;
    };
  const play = vi.spyOn(ownerChime, 'play');
  const link = 'https://share.test/X70';
  const test = createTestCameraModel({});
  test.add(testCamera('X70', { sharing: { link, peers: new Map() } }));
  const connect = vi.spyOn(test.model, 'connectUsb').mockResolvedValue();
  const host = mount(test.model);
  flush();
  const dialog = host.querySelector<HTMLDialogElement>('dialog.wb-share-alert')!;
  expect(dialog.open).toBe(false);
  test.update('X70', (camera) => ({
    ...camera,
    present: false,
    goneAt: Date.now(),
    sharing: { link, peers: new Map(), offline: 'unplugged' },
  }));
  flush();
  expect(dialog.open).toBe(true);
  expect(dialog.textContent).toContain('X70 disconnected');
  expect(play).toHaveBeenCalledOnce();
  expect(host.querySelector('.wb-share-link')!.textContent).toBe(link);
  button(host, 'Reconnect camera').click();
  expect(connect).toHaveBeenCalledOnce();
  test.update('X70', (camera) => ({
    ...camera,
    present: true,
    goneAt: undefined,
    sharing: { link, peers: new Map() },
  }));
  flush();
  expect(dialog.open).toBe(false);

  // Close dismisses one disconnect; the next one alerts again.
  const away = { link, peers: new Map(), offline: 'unplugged' as const };
  test.update('X70', (camera) => ({ ...camera, present: false, sharing: away }));
  flush();
  button(host, 'Close').click();
  flush();
  expect(dialog.open).toBe(false);
  test.update('X70', (camera) => ({
    ...camera,
    present: true,
    sharing: { link, peers: new Map() },
  }));
  flush();
  test.update('X70', (camera) => ({ ...camera, present: false, sharing: away }));
  flush();
  expect(dialog.open).toBe(true);
  expect(play).toHaveBeenCalledTimes(3);
});

test('the computer is kept awake while a camera is shared', async () => {
  const released = vi.fn(async () => {});
  const request = vi.fn(async () => ({ release: released }));
  Object.defineProperty(navigator, 'wakeLock', { configurable: true, value: { request } });
  try {
    const test = createTestCameraModel({});
    test.add(testCamera('X70'));
    const host = mount(test.model);
    flush();
    expect(request).not.toHaveBeenCalled();
    const on = [...host.querySelectorAll('[aria-label="Sharing"] button')].find(
      (node) => node.textContent === 'On',
    ) as HTMLButtonElement;
    on.click();
    await vi.waitFor(() => {
      flush();
      expect(request).toHaveBeenCalledExactlyOnceWith('screen');
    });
    test.update('X70', (camera) => ({ ...camera, sharing: undefined }));
    flush();
    await vi.waitFor(() => expect(released).toHaveBeenCalledOnce());
  } finally {
    Reflect.deleteProperty(navigator, 'wakeLock');
  }
});

test('a shared camera shows the warning, its controllers, battery and the remote-use strip', () => {
  const test = createTestCameraModel({});
  test.add(
    testCamera('X70', {
      sharing: {
        link: 'https://share.test/X70',
        peers: new Map([['peer', 'camera queue']]),
        battery: { level: 'HIGH', at: Date.now() },
      },
    }),
  );
  const host = mount(test.model);
  flush();
  expect(host.querySelector('.wb-share-warning')!.textContent).toBe(
    'Anyone with a share link will be able to control your USB device.',
  );
  expect(host.querySelector('[aria-label="Connected controllers"]')!.textContent).toBe(
    'camera queue',
  );
  expect(host.querySelector('.wb-share-battery')!.textContent).toBe('Battery HIGH · just now');
  expect(host.querySelector('.wb-remote-use')!.textContent).toContain(
    'Your camera is being used remotely.',
  );
  test.update('X70', (camera) => ({
    ...camera,
    sharing: { link: 'https://share.test/X70', peers: new Map() },
  }));
  flush();
  expect(host.querySelector('.wb-remote-use')).toBeNull();
});

test('a controller lost while the tab was hidden turns the strip amber on return', () => {
  let state: DocumentVisibilityState = 'visible';
  Object.defineProperty(document, 'visibilityState', { configurable: true, get: () => state });
  try {
    const link = 'https://share.test/X70';
    const test = createTestCameraModel({});
    test.add(testCamera('X70', { sharing: { link, peers: new Map([['peer', 'queue']]) } }));
    const host = mount(test.model);
    flush();
    state = 'hidden';
    document.dispatchEvent(new Event('visibilitychange'));
    flush();
    test.update('X70', (camera) => ({ ...camera, sharing: { link, peers: new Map() } }));
    flush();
    state = 'visible';
    document.dispatchEvent(new Event('visibilitychange'));
    flush();
    expect(host.querySelector('.wb-interrupted')!.textContent).toContain(
      'while this tab was in the background',
    );
    test.update('X70', (camera) => ({
      ...camera,
      sharing: { link, peers: new Map([['peer', 'queue']]) },
    }));
    flush();
    expect(host.querySelector('.wb-interrupted')).toBeNull();
    expect(host.querySelector('.wb-remote-use')!.textContent).toContain('being used remotely');
  } finally {
    Reflect.deleteProperty(document, 'visibilityState');
  }
});

test('Dump configuration adds configuration.bin to the Files pane', async () => {
  const pages: [number, number][] = [];
  const test = createTestCameraModel({
    session: () => ({
      configurationGeometry: async () => ({ capacity: 10, pageBytes: 4 }),
      readConfiguration: async (offset, length) => {
        pages.push([offset, length]);
        return new Uint8Array(length).fill(offset);
      },
    }),
  });
  test.add(testCamera('X100V'));
  const host = mount(test.model);
  flush();
  expect(host.querySelector('.files')!.textContent).toContain('No files yet');
  const blobs = vi.spyOn(URL, 'createObjectURL').mockReturnValue('blob:file');
  vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => {});
  button(host, 'Dump configuration').click();
  await vi.waitFor(() => {
    flush();
    expect(host.querySelector('.files .tree')!.textContent).toContain('configuration.bin');
  });
  expect(pages).toEqual([
    [0, 4],
    [4, 4],
    [8, 2],
  ]);
  button(host, 'Download configuration.bin').click();
  await vi.waitFor(() => expect(blobs).toHaveBeenCalled());
  const bytes = new Uint8Array(await (blobs.mock.calls[0][0] as Blob).arrayBuffer());
  expect([...bytes]).toEqual([0, 0, 0, 0, 4, 4, 4, 4, 8, 8]);
  button(host, 'Remove configuration.bin').click();
  flush();
  expect(host.querySelector('.files .tree')!.textContent).not.toContain('configuration.bin');
});

test('a partial configuration read keeps the pages read', async () => {
  const test = createTestCameraModel({
    session: () => ({
      configurationGeometry: async () => ({ capacity: 10, pageBytes: 4 }),
      readConfiguration: async (offset, length) => {
        if (offset) throw Error('Camera stopped answering');
        return new Uint8Array(length);
      },
    }),
  });
  test.add(testCamera('X100V'));
  const host = mount(test.model);
  flush();
  button(host, 'Dump configuration').click();
  await vi.waitFor(() => {
    flush();
    expect(host.textContent).toContain('Camera stopped answering');
  });
  expect(host.querySelector('.files .tree')!.textContent).toContain('configuration.bin4 B');
});

test('Contribute lists the collected files and keeps Upload in a fixed footer', async () => {
  const test = createTestCameraModel({
    session: () => ({
      configurationGeometry: async () => ({ capacity: 4, pageBytes: 4 }),
      readConfiguration: async (_offset, length) => new Uint8Array(length),
    }),
  });
  test.add(testCamera('X100V'));
  const host = mount(test.model);
  flush();
  if (!HTMLDialogElement.prototype.showModal)
    HTMLDialogElement.prototype.showModal = function (this: HTMLDialogElement) {
      this.open = true;
    };
  button(host, 'Dump configuration').click();
  await vi.waitFor(() => {
    flush();
    expect(button(host, 'Contribute').disabled).toBe(false);
  });
  button(host, 'Contribute').click();
  flush();
  const dialog = host.querySelector<HTMLDialogElement>('dialog.contribute')!;
  expect(dialog.open).toBe(true);
  expect(dialog.querySelector('.tree')!.textContent).toContain('configuration.bin');
  expect(dialog.querySelector('.tree button[aria-label^="Download"]')).toBeNull();
  expect(dialog.textContent).toContain('Message (optional)');
  expect(
    [...dialog.querySelectorAll('.cd-buttons button')].map((node) => node.textContent),
  ).toEqual(['Cancel', 'Upload']);
});

test('the Write tool shows the debug flag and disables debug mode when it applies', () => {
  const test = createTestCameraModel({});
  test.add(testCamera('X100V', { debugMode: undefined }));
  const host = mount(test.model);
  flush();
  const disable = () => host.querySelector<HTMLButtonElement>('.wb-tool.wb-write button')!;
  expect(host.querySelector('.wb-tool.wb-write .wb-writes')!.textContent).toBe(
    'Changes a camera setting',
  );
  expect(host.querySelector('.wb-debug-state')!.textContent).toBe('Debug mode: Reading…');
  test.update('X100V', (camera) => ({ ...camera, debugMode: 'off' }));
  flush();
  expect(host.querySelector('.wb-debug-state')!.textContent).toBe('Debug mode: Off');
  expect(disable().disabled).toBe(true);
  test.update('X100V', (camera) => ({ ...camera, debugMode: 'on', transport: 'remote' }));
  flush();
  expect(disable().disabled).toBe(true);
  test.update('X100V', (camera) => ({ ...camera, transport: 'usb' }));
  flush();
  disable().click();
  flush();
  expect(host.textContent).toContain('Turns the Debug Mode setting off');
});

test('a camera known to be in service mode gets a banner, and only then', () => {
  const test = createTestCameraModel({});
  test.add(testCamera('X100V'));
  const host = mount(test.model);
  flush();
  expect(host.querySelector('.wb-service')).toBeNull();
  expect(host.querySelector('.wb-cam-meta')!.textContent).not.toContain('Service mode');
  test.update('X100V', (camera) => ({ ...camera, serviceMode: true }));
  flush();
  expect(host.querySelector('.wb-service')!.textContent).toContain('restores factory settings');
  expect(host.querySelector('.wb-cam-meta')!.textContent).toContain('Service mode');
  test.update('X100V', (camera) => ({ ...camera, present: false }));
  flush();
  expect(host.querySelector('.wb-service')).toBeNull();
});

test('a remote tool waiting for the owner shows the spoken countdown', async () => {
  vi.useFakeTimers();
  const speak = vi.fn();
  vi.stubGlobal('speechSynthesis', { speak, cancel: vi.fn() });
  vi.stubGlobal(
    'SpeechSynthesisUtterance',
    class {
      constructor(public text: string) {}
    },
  );
  const test = createTestCameraModel({});
  test.add(testCamera('X100V'));
  const host = mount(test.model);
  flush();
  const done = test.countdown('X100V', 'Press the shutter');
  flush();
  expect(host.querySelector('.wb-countdown')!.textContent).toContain('Press the shutter');
  await vi.advanceTimersByTimeAsync(11000);
  await done;
  flush();
  expect(host.querySelector('.wb-countdown')).toBeNull();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});
