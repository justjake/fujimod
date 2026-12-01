import { render } from '@solidjs/web';
import { flush } from 'solid-js';
import { afterEach, expect, test, vi } from 'vite-plus/test';
import { FluidKitIssueReport } from './FluidKitIssueReport';
import { FluidKitPlaygroundActions } from './FluidKitPlaygroundActions';
import type { CaseMeta } from './fluid-kit-cases';

let dispose: (() => void) | undefined;
let clipboardDescriptor: PropertyDescriptor | undefined;

afterEach(() => {
  dispose?.();
  dispose = undefined;
  if (clipboardDescriptor) {
    Object.defineProperty(navigator, 'clipboard', clipboardDescriptor);
  } else {
    Reflect.deleteProperty(navigator, 'clipboard');
  }
  clipboardDescriptor = undefined;
  delete document.documentElement.dataset.theme;
  document.body.replaceChildren();
});

test('copies the current case, next step, speed, theme, viewport, and version context', async () => {
  const copied: string[] = [];
  clipboardDescriptor = Object.getOwnPropertyDescriptor(navigator, 'clipboard');
  Object.defineProperty(navigator, 'clipboard', {
    configurable: true,
    value: { writeText: vi.fn(async (text: string) => copied.push(text)) },
  });
  document.documentElement.dataset.theme = 'dark';
  window.history.pushState(null, '', '/docs/fluid-kit/playground/#drag-snap');

  const frame = document.createElement('iframe');
  frame.width = '440';
  frame.height = '220';
  document.body.append(frame);
  frame.contentDocument!.documentElement.dataset.theme = 'light';

  const caseMeta: CaseMeta = {
    id: 'drag-snap',
    pkg: 'drag',
    title: 'Snap points',
    tags: ['drag', 'spring'],
    expect: 'The sheet lands at its selected snap point.',
    steps: ['Middle', 'Right', 'Left'],
  };
  const host = document.createElement('div');
  document.body.append(host);
  const status = frame.contentDocument!.createElement('div');
  status.id = 'status';
  status.dataset.state = 'ready';
  frame.contentDocument!.body.append(status);
  const postMessage = vi.spyOn(frame.contentWindow!, 'postMessage').mockImplementation(() => {});
  let stepControls: HTMLDivElement | undefined;
  dispose = render(
    () => (
      <>
        <div
          ref={(element) => {
            stepControls = element;
          }}
        >
          <FluidKitPlaygroundActions
            caseId={caseMeta.id}
            steps={caseMeta.steps}
            speed={0.25}
            frame={() => frame}
            allowedActionIds={[]}
          />
        </div>
        <FluidKitIssueReport
          caseMeta={caseMeta}
          packageTitle="Drag"
          component="fluid-drag"
          preview={{
            title: 'Snap points',
            slug: 'snap-points',
            description: '',
            source: '',
            line: 1,
            width: 440,
            height: 220,
            page: '/preview.html',
            assets: ['preview-initial.webp', 'preview-aurora.webp', 'preview-aurora-dark.webp'],
          }}
          speed={0.25}
          nextStep={() =>
            stepControls
              ?.querySelector<HTMLButtonElement>('button[aria-label^="Step:"]')
              ?.textContent?.trim()
          }
          frame={() => frame}
        />
      </>
    ),
    host,
  );

  await new Promise((resolve) => setTimeout(resolve, 0));
  host.querySelector<HTMLButtonElement>('.fluid-kit-issue-report button')!.click();
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(copied).toHaveLength(1);
  expect(copied[0]).toContain('Case: Snap points (drag-snap)');
  expect(copied[0]).toContain('Package: Drag (drag)');
  expect(copied[0]).toContain('Next step: Middle');
  expect(copied[0]).toContain('Speed: Slow (0.25×)');
  expect(copied[0]).toContain('page=data-theme=dark');
  expect(copied[0]).toContain('preview=data-theme=light');
  expect(copied[0]).toMatch(/Viewport: \d+×\d+ CSS px/);
  expect(copied[0]).toContain('Fluid Kit core 2.0.0 at fb77c28');
  expect(copied[0]).toContain('/docs/fluid-kit/playground/#drag-snap');
  expect(host.querySelector('[role="status"]')?.textContent).toBe('Issue report copied.');

  host.querySelector<HTMLButtonElement>('button[aria-label="Step: Middle"]')!.click();
  flush();
  expect(host.querySelector('button[aria-label="Step: Right"]')).not.toBeNull();
  host.querySelector<HTMLButtonElement>('.fluid-kit-issue-report button')!.click();
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(postMessage.mock.calls.map(([message]) => message)).toHaveLength(2);
  expect(copied[1]).toContain('Next step: Right');
});
