import { render } from '@solidjs/web';
import { createSignal } from 'solid-js';
import { afterEach, expect, test, vi } from 'vite-plus/test';
import FocalUIPreview, { FocalPreviewFrame, type FluidKitMaterialSettings } from './FocalUIPreview';
import { FluidKitSettingsScope } from './FluidKitSettings';

let dispose: (() => void) | undefined;

afterEach(() => {
  dispose?.();
  dispose = undefined;
  document.body.replaceChildren();
  localStorage.clear();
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
  expect(new URL(frame.src).searchParams.has('previewControls')).toBe(false);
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

test('direct preview frames deliver shared material on load, readiness, and updates', async () => {
  const preview = {
    title: 'Preview',
    slug: 'preview',
    description: '',
    source: '',
    line: 1,
    width: 320,
    height: 240,
    page: '/preview.html',
    assets: [],
  };
  const [material, setMaterial] = createSignal<FluidKitMaterialSettings>({
    look: 'glass',
    quality: 1,
    effects: true,
    backdrop: true,
  });
  const host = document.createElement('div');
  document.body.append(host);
  dispose = render(
    () => <FocalPreviewFrame preview={preview} title="Preview" material={material()} />,
    host,
  );
  const frame = host.querySelector('iframe')!;
  const messages: unknown[] = [];
  vi.spyOn(frame.contentWindow!, 'postMessage').mockImplementation((message) => {
    messages.push(message);
  });
  const expected = {
    type: 'focal-preview-material',
    look: 'glass',
    quality: 1,
    effects: true,
    backdrop: true,
  };
  const count = () =>
    messages.filter(
      (message) =>
        typeof message === 'object' &&
        message !== null &&
        'type' in message &&
        message.type === 'focal-preview-material',
    ).length;

  const beforeLoad = count();
  frame.dispatchEvent(new Event('load'));
  expect(count()).toBe(beforeLoad + 1);
  expect(messages.at(-1)).toEqual(expected);
  const beforeReady = count();
  window.dispatchEvent(
    new MessageEvent('message', {
      source: frame.contentWindow,
      origin: window.location.origin,
      data: { type: 'focal-preview-ready' },
    }),
  );
  expect(count()).toBe(beforeReady + 1);
  expect(messages.at(-1)).toEqual(expected);

  setMaterial({ look: 'fujimod', quality: 0.6, effects: false, backdrop: true, merge: 32 });
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(messages.at(-1)).toEqual({
    type: 'focal-preview-material',
    look: 'fujimod',
    quality: 0.6,
    effects: false,
    backdrop: true,
    merge: 32,
  });
  expect(host.querySelector('iframe')).toBe(frame);
});

test('docs settings context opts embedded preview pages into host controls', () => {
  const preview = {
    title: 'Preview',
    slug: 'preview',
    description: '',
    source: '',
    line: 1,
    width: 320,
    height: 240,
    page: '/preview.html?case=glass#pane',
    assets: [],
  };
  const host = document.createElement('div');
  document.body.append(host);
  dispose = render(
    () => (
      <FluidKitSettingsScope>
        <FocalPreviewFrame preview={preview} title="Preview" />
      </FluidKitSettingsScope>
    ),
    host,
  );
  const source = new URL(host.querySelector('iframe')!.src);
  expect(source.searchParams.get('case')).toBe('glass');
  expect(source.searchParams.get('previewControls')).toBe('docs');
  expect(source.hash).toBe('#pane');
});
