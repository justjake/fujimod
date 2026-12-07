import { render } from '@solidjs/web';
import { afterEach, expect, test, vi } from 'vite-plus/test';
import FluidKitCompare from './FluidKitCompare';
import { fluidKitPages, fluidKitPlayground } from './fluid-kit-pages';

let dispose: (() => void) | undefined;

afterEach(() => {
  dispose?.();
  dispose = undefined;
  document.body.replaceChildren();
  window.history.replaceState(null, '', '/');
  delete document.documentElement.dataset.theme;
  vi.restoreAllMocks();
});

test('keeps the Morph guide sort example separate from its playground preview', () => {
  const morph = fluidKitPages.find((page) => page.slug === 'morph')!;
  const capsule = morph.sections
    .flatMap((section) => section.examples ?? [])
    .find((example) => example.caseId === 'morph-capsule');
  expect(capsule?.preview).toBe('a-sort-pill-moving-into-its-menu');
  expect(capsule?.playgroundPreview).toBe('sort-menu');
});

test('offers persisted backdrop choices and forwards theme-aware changes to the preview', async () => {
  vi.stubGlobal('matchMedia', () => ({
    matches: false,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }));
  document.documentElement.dataset.theme = 'dark';
  vi.spyOn(Storage.prototype, 'getItem').mockReturnValue('aurora');
  const setItem = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('Storage is blocked');
  });
  window.history.replaceState(null, '', `${fluidKitPlayground}#indicator-menu`);
  const host = document.createElement('div');
  document.body.append(host);
  dispose = render(() => <FluidKitCompare />, host);
  await new Promise((resolve) => setTimeout(resolve, 0));

  const group = host.querySelector('[role="group"][aria-label="Backdrop"]');
  expect(group).not.toBeNull();
  expect([...group!.querySelectorAll('button')].map((button) => button.textContent)).toEqual([
    'Aurora',
    'Stripes',
    'Photo',
    'Plain',
  ]);
  const plain = [...group!.querySelectorAll('button')].find(
    (button) => button.textContent === 'Plain',
  )!;
  plain.click();
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(plain.getAttribute('aria-pressed')).toBe('true');
  expect(setItem).toHaveBeenCalledWith('fluid-kit-playground-backdrop', 'plain');
});
