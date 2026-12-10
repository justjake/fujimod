import { render } from '@solidjs/web';
import { createSignal, flush } from 'solid-js';
import { afterEach, expect, test, vi } from 'vite-plus/test';
import type { ResolvedSelection } from 'fujimod';
import type { ToolSession } from './camera-model';
import { createTestCameraModel, testCamera } from './test-camera-model';
import type { PathResults } from './GettingStarted';

const selection = {
  firmware: { id: 'xm5-130', version: '1.30' },
  bulk: { product: 'X-M5', internal_version: '2.06', scopes: [] },
} as unknown as ResolvedSelection;
const generationResults = vi.fn(() => [] as import('fujimod').FirmwareGeneration[]);
const flashBackupRequiresServiceSession = vi.fn((_firmware: string) => true);
vi.mock('fujimod', () => ({
  catalog: {
    selections: () => [selection],
    generationResults,
    flashBackupRequiresServiceSession,
  },
}));
const { GettingStarted } = await import('./GettingStarted');

let cleanup: (() => void) | undefined;
afterEach(() => {
  cleanup?.();
  document.body.innerHTML = '';
  localStorage.clear();
  generationResults.mockReset();
  generationResults.mockReturnValue([]);
  flashBackupRequiresServiceSession.mockReset();
  flashBackupRequiresServiceSession.mockReturnValue(true);
});
const button = (host: HTMLElement, name: string) =>
  [...host.querySelectorAll('button')].find((node) => node.textContent?.trim() === name);

function mount(session: Partial<ToolSession>, serial = 'SERIAL1') {
  const test = createTestCameraModel({ session: () => session });
  test.add(
    testCamera('m5', {
      serviceMode: true,
      identity: { product: 'X-M5', internalVersion: '2.06', serial },
    }),
  );
  flush();
  const [results, setResults] = createSignal<PathResults>({});
  const enter = vi.fn(async (_firmware: string, progress: (line: string) => void) =>
    progress('Debug mode enabled'),
  );
  const files: { name: string; blob: Blob; meta?: Record<string, unknown> }[] = [];
  const host = document.createElement('div');
  document.body.append(host);
  cleanup = render(
    () => (
      <GettingStarted
        camera={test.model.cameras()[0]!}
        model={test.model}
        results={results()}
        onResults={(update) => setResults(update)}
        onFile={(name, blob, meta) => files.push({ name, blob, meta })}
        debug={{ enter, leave: vi.fn() }}
        onWizard={() => {}}
      />
    ),
    host,
  );
  flush();
  return { host, enter, results, test, files };
}
const prepared = { guardBefore: 0, debugBefore: 0, progress: [] };

test('debug mode stays locked until the flash backup is skipped, and the serial is remembered', async () => {
  const prepareServiceSession = vi.fn(async () => prepared);
  const p = mount({ prepareServiceSession });
  expect(button(p.host, 'Enable debug mode')!.disabled).toBe(true);
  button(p.host, 'Skip')!.click();
  flush();
  expect(p.host.textContent).toContain('Skipped');
  const enable = button(p.host, 'Enable debug mode')!;
  expect(enable.disabled).toBe(false);
  enable.click();
  await vi.waitFor(() => expect(p.results().debugSaved).toBe(true));
  expect(p.enter).toHaveBeenCalledWith('xm5-130', expect.any(Function));
  cleanup?.();
  const again = mount({ prepareServiceSession });
  expect(button(again.host, 'Enable debug mode')!.disabled).toBe(false);
  cleanup?.();
  const other = mount({ prepareServiceSession }, 'SERIAL2');
  expect(button(other.host, 'Enable debug mode')!.disabled).toBe(true);
});

test('the flash backup prepares the session, assembles chunks by offset and adds flash.bin', async () => {
  const calls: string[] = [];
  const p = mount({
    async prepareServiceSession(firmware) {
      calls.push(`prepare ${firmware}`);
      return { guardBefore: 0, debugBefore: 1, progress: [] };
    },
    async backupFlash(firmware, chunk) {
      calls.push(`flash ${firmware}`);
      chunk({ offset: 4, data: new Uint8Array([5, 6, 7, 8]) });
      chunk({ offset: 0, data: new Uint8Array([1, 2, 3, 4]) });
      return {
        device: { kind: 'serial-nand', part: 'W35N01JW' },
        size: 8,
        sha256: 'ab',
      };
    },
  });
  button(p.host, 'Back up flash')!.click();
  await vi.waitFor(() => expect(p.results().backup).toBeTruthy());
  expect(calls).toEqual(['prepare xm5-130', 'flash xm5-130']);
  expect(p.results().prepared?.debugBefore).toBe(1);
  expect(p.files.map((file) => file.name)).toEqual(['flash.bin']);
  expect([...new Uint8Array(await p.files[0]!.blob.arrayBuffer())]).toEqual([
    1, 2, 3, 4, 5, 6, 7, 8,
  ]);
  expect(p.files[0]!.meta).toMatchObject({ firmware: 'xm5-130', flash: { size: 8 } });
  expect(button(p.host, 'Enable debug mode')!.disabled).toBe(false);
});

test('a flash backup whose reader makes its own checks runs without preparing a service session', async () => {
  flashBackupRequiresServiceSession.mockReturnValue(false);
  const statuses: string[] = [];
  const prepareServiceSession = vi.fn(async () => prepared);
  const p = mount({
    prepareServiceSession,
    async backupFlash(_firmware, chunk) {
      flush();
      statuses.push(p.host.querySelector('[role="status"]')?.textContent ?? '');
      chunk({ offset: 0, data: new Uint8Array([1, 2, 3, 4]) });
      return { device: { kind: 'serial-nor' }, size: 4, sha256: 'ab' };
    },
    async dumpState() {},
  });
  button(p.host, 'Back up flash')!.click();
  await vi.waitFor(() => expect(p.results().backup).toBeTruthy());
  expect(flashBackupRequiresServiceSession).toHaveBeenCalledExactlyOnceWith('xm5-130');
  expect(prepareServiceSession).not.toHaveBeenCalled();
  expect(statuses).toEqual(['Backing up flash']);
  expect(p.results().prepared).toBeUndefined();
  expect(p.files.map((file) => file.name)).toEqual(['flash.bin']);
  // The memory dump has no such reader: it still prepares the session.
  button(p.host, 'Dump memory')!.click();
  await vi.waitFor(() => expect(p.results().state).toBeTruthy());
  expect(prepareServiceSession).toHaveBeenCalledExactlyOnceWith('xm5-130');
  expect(flashBackupRequiresServiceSession).toHaveBeenCalledTimes(1);
});

test('a refusal from a self-checking flash reader is shown and unlocks nothing', async () => {
  flashBackupRequiresServiceSession.mockReturnValue(false);
  const prepareServiceSession = vi.fn(async () => prepared);
  const p = mount({
    prepareServiceSession,
    backupFlash: async () => {
      throw Error('Existing reset guard must be 1');
    },
  });
  button(p.host, 'Back up flash')!.click();
  await vi.waitFor(() => {
    flush();
    expect(p.host.textContent).toContain('Existing reset guard must be 1');
  });
  expect(prepareServiceSession).not.toHaveBeenCalled();
  expect(p.results().backup).toBeUndefined();
  expect(p.files).toEqual([]);
  expect(button(p.host, 'Enable debug mode')!.disabled).toBe(true);
});

test('a flash backup with a gap is refused and unlocks nothing', async () => {
  const p = mount({
    prepareServiceSession: async () => prepared,
    async backupFlash(_firmware, chunk) {
      chunk({ offset: 4, data: new Uint8Array(4) });
      return { device: { kind: 'serial-nor', part: 'x' }, size: 8, sha256: '' };
    },
  });
  button(p.host, 'Back up flash')!.click();
  await vi.waitFor(() => {
    flush();
    expect(p.host.textContent).toContain('gap at 0x00000000');
  });
  expect(p.results().backup).toBeUndefined();
  expect(p.files).toEqual([]);
  expect(button(p.host, 'Enable debug mode')!.disabled).toBe(true);
});

test('Dump memory reports bytes read and adds each region as its own file', async () => {
  const statuses: string[] = [];
  const status = () => {
    flush();
    statuses.push(p.host.querySelector('[role="status"]')?.textContent ?? '');
  };
  const p = mount({
    prepareServiceSession: async () => prepared,
    async dumpState(_firmware, region, progress) {
      status();
      progress?.(1 << 20, 4 << 20);
      status();
      region({
        name: 'boot-rom',
        address: 0x80000000,
        size: 4,
        constant: true,
        sha256: 'cd',
        data: new Uint8Array(4),
      });
    },
  });
  button(p.host, 'Dump memory')!.click();
  await vi.waitFor(() => expect(p.results().state).toBeTruthy());
  expect(p.results().state!.regions.map((region) => region.name)).toEqual(['boot-rom']);
  expect(statuses).toEqual(['Dumping memory', 'Dumping memory · 1 MiB of 4 MiB']);
  expect(p.files.map((file) => file.name)).toEqual(['memory-boot-rom.bin']);
  expect(p.files[0]!.meta).toMatchObject({ address: 0x80000000, constant: true, sha256: 'cd' });
});

test('a failed step shows the camera’s refusal', async () => {
  const p = mount({
    prepareServiceSession: async () => {
      throw Error('Service mode did not verify');
    },
  });
  button(p.host, 'Dump memory')!.click();
  await vi.waitFor(() => {
    flush();
    expect(p.host.textContent).toContain('Service mode did not verify');
  });
});

test('every button blocked by missing bulk support shows the published failure immediately below it', () => {
  generationResults.mockReturnValue([
    {
      firmware_id: 'xe4-201',
      product: 'X-E4',
      version: '2.01',
      internal_version: '1.43',
      tables: {
        bulk: {
          status: 'unavailable',
          errors: [
            {
              locator: 'bulk',
              reason: 'Bulk reader located, but no catalog firmware and body record is published',
            },
          ],
        },
      },
    },
  ]);
  const p = mount({});
  p.test.update('m5', (camera) => ({
    ...camera,
    identity: { product: 'X-E4', internalVersion: '1.43' },
  }));
  flush();
  for (const name of ['Back up flash', 'Dump memory', 'Enable debug mode']) {
    const control = button(p.host, name)!;
    expect(control.disabled).toBe(true);
    const warning = control.closest('.gs-stack')!.querySelector('.wb-bulk-error')!;
    expect(warning.textContent).toContain(
      'Bulk reader located, but no catalog firmware and body record is published',
    );
    expect(
      control.compareDocumentPosition(warning) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
  }
  expect(p.host.querySelectorAll('.wb-bulk-error')).toHaveLength(3);
  expect(p.host.textContent).not.toContain('no located bulk reader yet');
  p.test.update('m5', (camera) => ({ ...camera, present: false }));
  flush();
  expect(p.host.querySelectorAll('.wb-bulk-error')).toHaveLength(0);
});

test('an identity generation failure stays visible when its internal version could not be matched', () => {
  generationResults.mockReturnValue([
    {
      firmware_id: 'xe4-201',
      product: 'X-E4',
      version: '2.01',
      tables: {
        versions: {
          status: 'unavailable',
          errors: [{ locator: 'identity', reason: 'Version initializer could not be decoded' }],
        },
      },
    },
  ]);
  const p = mount({});
  p.test.update('m5', (camera) => ({
    ...camera,
    identity: { product: 'X-E4', internalVersion: '1.43' },
  }));
  flush();
  expect(p.host.querySelector('.wb-bulk-error')?.textContent).toContain(
    'Version initializer could not be decoded',
  );
  expect(p.host.textContent).not.toContain('No bulk generation result');
});
