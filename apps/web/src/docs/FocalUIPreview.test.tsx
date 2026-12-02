import { render } from '@solidjs/web';
import { createSignal } from 'solid-js';
import { afterEach, expect, test, vi } from 'vite-plus/test';
import FocalUIPreview from './FocalUIPreview';

let dispose: (() => void) | undefined;

afterEach(() => {
  dispose?.();
  dispose = undefined;
  document.body.replaceChildren();
});

test('sends the current rate after iframe load and child readiness without remounting', async () => {
  const preview = {
    title: 'Preview',
    slug: 'preview',
    description: '',
    source: '',
    line: 1,
    width: 320,
    height: 240,
    page: '/preview.html',
    assets: ['preview-initial.webp', 'preview-aurora.webp', 'preview-aurora-dark.webp'],
  };
  const [speed, setSpeed] = createSignal<1 | 0.25 | 0.1>(0.25);
  const host = document.createElement('div');
  document.body.append(host);
  dispose = render(() => <FocalUIPreview preview={preview} speed={speed()} />, host);

  const frame = host.querySelector('iframe')!;
  const messages: unknown[] = [];
  vi.spyOn(frame.contentWindow!, 'postMessage').mockImplementation((message) => {
    messages.push(message);
  });

  frame.dispatchEvent(new Event('load'));
  expect(messages.at(-1)).toEqual({ type: 'focal-preview-speed', speed: 0.25 });

  window.dispatchEvent(
    new MessageEvent('message', {
      source: frame.contentWindow,
      origin: window.location.origin,
      data: { type: 'focal-preview-ready' },
    }),
  );
  expect(messages.at(-1)).toEqual({ type: 'focal-preview-speed', speed: 0.25 });

  setSpeed(0.1);
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(host.querySelector('iframe')).toBe(frame);
  expect(messages.at(-1)).toEqual({ type: 'focal-preview-speed', speed: 0.1 });
});

test('replays a backdrop enabled after mount when the same frame becomes ready', async () => {
  const preview = {
    title: 'Preview',
    slug: 'preview',
    description: '',
    source: '',
    line: 1,
    width: 320,
    height: 240,
    page: '/preview.html',
    assets: ['preview-initial.webp', 'preview-aurora.webp', 'preview-aurora-dark.webp'],
  };
  const host = document.createElement('div');
  document.body.append(host);
  const [backdrop, setBackdrop] = createSignal<'aurora'>();
  dispose = render(
    () => <FocalUIPreview preview={preview} backdrop={backdrop()} theme="dark" />,
    host,
  );
  const frame = host.querySelector('iframe')!;
  const messages: unknown[] = [];
  vi.spyOn(frame.contentWindow!, 'postMessage').mockImplementation((message) => {
    messages.push(message);
  });

  setBackdrop('aurora');
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(messages).toHaveLength(1);
  messages.length = 0;
  window.dispatchEvent(
    new MessageEvent('message', {
      source: frame.contentWindow,
      origin: window.location.origin,
      data: { type: 'focal-preview-ready' },
    }),
  );
  expect(messages).toContainEqual({
    type: 'focal-preview-backdrop',
    backdrop: 'aurora',
    theme: 'dark',
  });
});
