import { render } from '@solidjs/web';
import { createSignal, flush } from 'solid-js';
import { afterEach, expect, test, vi } from 'vite-plus/test';
import { FluidKitPlaygroundActions, fluidKitPlaygroundDrivers } from './FluidKitPlaygroundActions';
import { CASES } from './fluid-kit-cases';

let dispose: (() => void) | undefined;

afterEach(() => {
  dispose?.();
  dispose = undefined;
  vi.useRealTimers();
  document.body.replaceChildren();
});

test('every scripted playground case has matching steps and a native action or tap driver', () => {
  const scripted = CASES.filter((item) => item.steps.length > 0);
  const unscripted = CASES.filter((item) => item.steps.length === 0);

  expect(CASES).toHaveLength(52);
  expect(scripted).toHaveLength(47);
  expect(unscripted.map(({ id }) => id)).toEqual([
    'blur-stretch',
    'blur-drops',
    'blur-variants',
    'drag-bounds',
    'drag-nested',
  ]);

  for (const item of scripted) {
    const driver = fluidKitPlaygroundDrivers[item.id];
    expect(driver, item.id).toBeDefined();
    if (!driver) continue;
    expect(driver.labels, item.id).toEqual(item.steps);

    if (driver.actions !== undefined) {
      expect(driver.actions, item.id).toHaveLength(item.steps.length);
      for (const { targetId } of driver.actions)
        expect(targetId, item.id).toMatch(/^[a-z][a-z0-9-]*:[a-z][a-z0-9-]*$/);
    } else {
      expect(driver.tapPoints, item.id).toHaveLength(item.steps.length);
      for (const [x, y] of driver.tapPoints ?? []) {
        expect(Number.isFinite(x)).toBe(true);
        expect(Number.isFinite(y)).toBe(true);
        expect(x).toBeGreaterThanOrEqual(0);
        expect(y).toBeGreaterThanOrEqual(0);
      }
    }
  }

  for (const { id } of unscripted) expect(fluidKitPlaygroundDrivers[id]).toBeUndefined();
});

test('runs the rail steps in upstream order through the Focal touch input bridge', async () => {
  const host = document.createElement('div');
  const frame = document.createElement('iframe');
  document.body.append(host, frame);
  const status = frame.contentDocument!.createElement('div');
  status.id = 'status';
  status.dataset.state = 'ready';
  frame.contentDocument!.body.append(status);
  const postMessage = vi.spyOn(frame.contentWindow!, 'postMessage').mockImplementation(() => {});
  dispose = render(
    () => (
      <FluidKitPlaygroundActions
        caseId="drag-snap"
        steps={['Middle', 'Right', 'Left']}
        speed={1}
        frame={() => frame}
        allowedActionIds={[]}
      />
    ),
    host,
  );
  await new Promise((resolve) => setTimeout(resolve, 0));

  const next = host.querySelector<HTMLButtonElement>('button[aria-label="Step: Middle"]')!;
  next.click();
  flush();
  expect(postMessage.mock.calls.map(([message]) => message)).toEqual([
    { type: 'focal-preview-touch', phase: 1, x: 220, y: 110 },
    { type: 'focal-preview-touch', phase: 3, x: 220, y: 110 },
  ]);
  expect(host.querySelector('button[aria-label="Step: Right"]')).not.toBeNull();

  host.querySelector<HTMLButtonElement>('button[aria-label="Step: Right"]')!.click();
  flush();
  host.querySelector<HTMLButtonElement>('button[aria-label="Step: Left"]')!.click();
  expect(postMessage.mock.calls.slice(2).map(([message]) => message)).toEqual([
    { type: 'focal-preview-touch', phase: 1, x: 356, y: 110 },
    { type: 'focal-preview-touch', phase: 3, x: 356, y: 110 },
    { type: 'focal-preview-touch', phase: 1, x: 84, y: 110 },
    { type: 'focal-preview-touch', phase: 3, x: 84, y: 110 },
  ]);
});

test('waits for the loaded iframe status to report Wasm ready', async () => {
  const host = document.createElement('div');
  const frame = document.createElement('iframe');
  document.body.append(host, frame);
  const status = frame.contentDocument!.createElement('div');
  status.id = 'status';
  frame.contentDocument!.body.append(status);
  dispose = render(
    () => (
      <FluidKitPlaygroundActions
        caseId="drag-snap"
        steps={['Middle', 'Right', 'Left']}
        speed={1}
        frame={() => frame}
        allowedActionIds={[]}
      />
    ),
    host,
  );

  await new Promise((resolve) => setTimeout(resolve, 0));
  const next = host.querySelector<HTMLButtonElement>('button[aria-label="Step: Middle"]')!;
  expect(next.disabled).toBe(true);
  status.dataset.state = 'ready';
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(next.disabled).toBe(false);
});

test('updates labels and targets when reactive case props change', async () => {
  const host = document.createElement('div');
  const frame = document.createElement('iframe');
  document.body.append(host, frame);
  const status = frame.contentDocument!.createElement('div');
  status.id = 'status';
  status.dataset.state = 'ready';
  frame.contentDocument!.body.append(status);
  const postMessage = vi.spyOn(frame.contentWindow!, 'postMessage').mockImplementation(() => {});
  const [caseId, setCaseId] = createSignal('drag-snap');
  const [steps, setSteps] = createSignal<readonly string[]>(['Middle', 'Right', 'Left']);
  const [allowedActionIds, setAllowedActionIds] = createSignal<readonly string[]>([]);
  dispose = render(
    () => (
      <FluidKitPlaygroundActions
        caseId={caseId()}
        steps={steps()}
        speed={1}
        frame={() => frame}
        allowedActionIds={allowedActionIds()}
      />
    ),
    host,
  );
  await new Promise((resolve) => setTimeout(resolve, 0));

  host.querySelector<HTMLButtonElement>('button[aria-label="Step: Middle"]')!.click();
  flush();
  expect(host.querySelector('button[aria-label="Step: Right"]')).not.toBeNull();
  setCaseId('blur-scroll');
  setSteps(['Scroll down', 'Scroll up']);
  setAllowedActionIds(['blur-scroll:down', 'blur-scroll:up']);
  flush();
  expect(host.querySelector('button[aria-label="Step: Scroll down"]')).not.toBeNull();
  host.querySelector<HTMLButtonElement>('button[aria-label="Step: Scroll down"]')!.click();
  expect(postMessage.mock.calls.slice(2).map(([message]) => message)).toEqual([
    { type: 'focal-preview-action', targetId: 'blur-scroll:down' },
  ]);
});

test('hides step controls when a case has no verified native driver', () => {
  const host = document.createElement('div');
  document.body.append(host);
  dispose = render(
    () => (
      <FluidKitPlaygroundActions
        caseId="drag-bounds"
        steps={[]}
        speed={1}
        frame={() => undefined}
        allowedActionIds={[]}
      />
    ),
    host,
  );

  expect(host.textContent).toBe('');
});

test('Auto starts with the current step and can be stopped', async () => {
  const host = document.createElement('div');
  const frame = document.createElement('iframe');
  document.body.append(host, frame);
  const status = frame.contentDocument!.createElement('div');
  status.id = 'status';
  status.dataset.state = 'ready';
  frame.contentDocument!.body.append(status);
  const postMessage = vi.spyOn(frame.contentWindow!, 'postMessage').mockImplementation(() => {});
  dispose = render(
    () => (
      <FluidKitPlaygroundActions
        caseId="drag-snap"
        steps={['Middle', 'Right', 'Left']}
        speed={0.25}
        frame={() => frame}
        allowedActionIds={[]}
      />
    ),
    host,
  );
  await new Promise((resolve) => setTimeout(resolve, 0));
  vi.useFakeTimers();

  const auto = host.querySelector<HTMLButtonElement>('button[aria-pressed="false"]')!;
  auto.click();
  flush();
  expect(postMessage).toHaveBeenCalledTimes(2);
  expect(host.querySelector('button[aria-pressed="true"]')).not.toBeNull();
  vi.advanceTimersByTime(5600);
  flush();
  expect(postMessage).toHaveBeenCalledTimes(4);
  host.querySelector<HTMLButtonElement>('button[aria-pressed="true"]')!.click();
  flush();
  vi.advanceTimersByTime(5600);
  expect(postMessage).toHaveBeenCalledTimes(4);
});

test('runs the three allowlisted semantic steps for all nine Morph cases', async () => {
  const cases = [
    'morph-corner',
    'morph-upward',
    'morph-capsule',
    'morph-field',
    'morph-group',
    'morph-over-group',
    'morph-squircle',
    'morph-far',
    'morph-edges',
  ];
  const labels = ['Open', 'Close', 'Interrupt'];
  const targetIds = ['morph:open', 'morph:close', 'morph:interrupt'];

  for (const caseId of cases) {
    const host = document.createElement('div');
    const frame = document.createElement('iframe');
    document.body.append(host, frame);
    const status = frame.contentDocument!.createElement('div');
    status.id = 'status';
    status.dataset.state = 'ready';
    frame.contentDocument!.body.append(status);
    const postMessage = vi.spyOn(frame.contentWindow!, 'postMessage').mockImplementation(() => {});
    dispose = render(
      () => (
        <FluidKitPlaygroundActions
          caseId={caseId}
          steps={labels}
          speed={1}
          frame={() => frame}
          allowedActionIds={targetIds}
        />
      ),
      host,
    );
    await new Promise((resolve) => setTimeout(resolve, 0));

    for (const [index, label] of labels.entries()) {
      host.querySelector<HTMLButtonElement>(`button[aria-label="Step: ${label}"]`)!.click();
      flush();
      expect(postMessage.mock.calls[index]?.[0]).toEqual({
        type: 'focal-preview-action',
        targetId: targetIds[index],
      });
    }

    dispose();
    dispose = undefined;
    host.remove();
    frame.remove();
  }
});

test('runs the allowlisted Accordion steps through the semantic action bridge', async () => {
  const host = document.createElement('div');
  const frame = document.createElement('iframe');
  document.body.append(host, frame);
  const status = frame.contentDocument!.createElement('div');
  status.id = 'status';
  status.dataset.state = 'ready';
  frame.contentDocument!.body.append(status);
  const postMessage = vi.spyOn(frame.contentWindow!, 'postMessage').mockImplementation(() => {});
  const labels = ['Open Wi-Fi', 'Open Bluetooth', 'Close all'];
  const targetIds = [
    'layout-accordion:open-wifi',
    'layout-accordion:open-bluetooth',
    'layout-accordion:close-all',
  ];
  dispose = render(
    () => (
      <FluidKitPlaygroundActions
        caseId="layout-accordion"
        steps={labels}
        speed={1}
        frame={() => frame}
        allowedActionIds={targetIds}
      />
    ),
    host,
  );
  await new Promise((resolve) => setTimeout(resolve, 0));

  for (const [index, label] of labels.entries()) {
    host.querySelector<HTMLButtonElement>(`button[aria-label="Step: ${label}"]`)!.click();
    flush();
    expect(postMessage.mock.calls[index]?.[0]).toEqual({
      type: 'focal-preview-action',
      targetId: targetIds[index],
    });
  }
});

test('runs allowlisted semantic playground steps in upstream order', async () => {
  const cases = [
    {
      caseId: 'motion-curve',
      labels: ['Across', 'Back'],
      targetIds: ['motion-curve:across', 'motion-curve:back'],
    },
    {
      caseId: 'motion-dialog',
      labels: ['Open', 'Close'],
      targetIds: ['motion-visibility:open', 'motion-visibility:close'],
    },
    {
      caseId: 'motion-popover',
      labels: ['Open', 'Close', 'Open, close mid-way', 'Open'],
      targetIds: [
        'motion-visibility:open',
        'motion-visibility:close',
        'motion-visibility:interrupt',
        'motion-visibility:open',
      ],
    },
    {
      caseId: 'motion-hidden',
      labels: ['Show', 'Hide', 'Show, hide mid-way'],
      targetIds: [
        'motion-visibility:open',
        'motion-visibility:close',
        'motion-visibility:interrupt',
      ],
    },
    {
      caseId: 'indicator-menu',
      labels: ['Love', 'Copy Link', 'Show in Store', 'Away'],
      targetIds: [
        'indicator-menu:love',
        'indicator-menu:copy-link',
        'indicator-menu:show-store',
        'indicator-menu:away',
      ],
    },
    {
      caseId: 'indicator-scaled',
      labels: ['Albums', 'Artists', 'Songs', 'Away'],
      targetIds: [
        'indicator-scaled:albums',
        'indicator-scaled:artists',
        'indicator-scaled:songs',
        'indicator-scaled:away',
      ],
    },
    {
      caseId: 'indicator-sweep',
      labels: ['Sweep'],
      targetIds: ['indicator-sweep:sweep'],
    },
    {
      caseId: 'blur-dock',
      labels: ['Split', 'Dock'],
      targetIds: ['blur-dock:split', 'blur-dock:dock'],
    },
    {
      caseId: 'blur-edge',
      labels: ['To the end', 'To the start'],
      targetIds: ['blur-edge:end', 'blur-edge:start'],
    },
    {
      caseId: 'blur-lens',
      labels: ['Lens', 'Glass'],
      targetIds: ['blur-lens:lens', 'blur-lens:glass'],
    },
    {
      caseId: 'blur-clipped',
      labels: ['Move', 'Back'],
      targetIds: ['blur-clipped:move', 'blur-clipped:back'],
    },
    {
      caseId: 'drag-switch',
      labels: ['On', 'Off'],
      targetIds: ['drag-switch:on', 'drag-switch:off'],
    },
    {
      caseId: 'drag-sheet',
      labels: ['Full', 'Half', 'Down'],
      targetIds: ['drag-sheet:full', 'drag-sheet:half', 'drag-sheet:down'],
    },
    {
      caseId: 'layout-list',
      labels: ['Add', 'Remove', 'Shuffle'],
      targetIds: ['layout-list:add', 'layout-list:remove', 'layout-list:shuffle'],
    },
    {
      caseId: 'layout-grid',
      labels: ['Warm', 'Cool', 'All'],
      targetIds: ['layout-grid:warm', 'layout-grid:cool', 'layout-grid:all'],
    },
    {
      caseId: 'layout-pill',
      labels: ['Follow', 'Unfollow'],
      targetIds: ['layout-pill:follow', 'layout-pill:unfollow'],
    },
    {
      caseId: 'layout-bench',
      labels: ['Open', 'Close'],
      targetIds: ['layout-bench:open', 'layout-bench:close'],
    },
    {
      caseId: 'lift-below',
      labels: ['Lift', 'Close'],
      targetIds: ['lift:open', 'lift:close'],
    },
    {
      caseId: 'lift-above',
      labels: ['Lift', 'Close'],
      targetIds: ['lift:open', 'lift:close'],
    },
    {
      caseId: 'lift-edges',
      labels: ['Left', 'Close', 'Right', 'Close'],
      targetIds: ['lift:left', 'lift:close', 'lift:right', 'lift:close'],
    },
    {
      caseId: 'lift-tall',
      labels: ['Lift', 'Close'],
      targetIds: ['lift:open', 'lift:close'],
    },
    {
      caseId: 'lift-message',
      labels: ['Lift', 'Close'],
      targetIds: ['lift:open', 'lift:close'],
    },
    {
      caseId: 'lift-preview',
      labels: ['Lift', 'Close'],
      targetIds: ['lift:open', 'lift:close'],
    },
    { caseId: 'lift-keys', labels: ['Open'], targetIds: ['lift:open'] },
    {
      caseId: 'lift-page-scrolls',
      labels: ['Lift, scroll, close'],
      targetIds: ['lift:page-scrolls'],
    },
    {
      caseId: 'lift-live',
      labels: ['Lift', 'Close'],
      targetIds: ['lift:open', 'lift:close'],
    },
    {
      caseId: 'lift-one-at-a-time',
      labels: ['One, then the other'],
      targetIds: ['lift:one-at-a-time'],
    },
    {
      caseId: 'lift-scrolled',
      labels: ['Scroll', 'Lift', 'Close'],
      targetIds: ['lift:scroll', 'lift:open', 'lift:close'],
    },
  ];

  for (const { caseId, labels, targetIds } of cases) {
    const host = document.createElement('div');
    const frame = document.createElement('iframe');
    document.body.append(host, frame);
    const status = frame.contentDocument!.createElement('div');
    status.id = 'status';
    status.dataset.state = 'ready';
    frame.contentDocument!.body.append(status);
    const postMessage = vi.spyOn(frame.contentWindow!, 'postMessage').mockImplementation(() => {});
    dispose = render(
      () => (
        <FluidKitPlaygroundActions
          caseId={caseId}
          steps={labels}
          speed={1}
          frame={() => frame}
          allowedActionIds={targetIds}
        />
      ),
      host,
    );
    await new Promise((resolve) => setTimeout(resolve, 0));

    for (const [index, label] of labels.entries()) {
      host.querySelector<HTMLButtonElement>(`button[aria-label="Step: ${label}"]`)!.click();
      flush();
      expect(postMessage.mock.calls[index]?.[0]).toEqual({
        type: 'focal-preview-action',
        targetId: targetIds[index],
      });
    }

    dispose();
    dispose = undefined;
    host.remove();
    frame.remove();
  }
});

test('hides semantic steps when the preview allowlist does not declare their targets', () => {
  const host = document.createElement('div');
  document.body.append(host);
  dispose = render(
    () => (
      <FluidKitPlaygroundActions
        caseId="motion-glass"
        steps={['Add', 'Remove']}
        speed={1}
        frame={() => undefined}
        allowedActionIds={[]}
      />
    ),
    host,
  );

  expect(host.textContent).toBe('');
});
