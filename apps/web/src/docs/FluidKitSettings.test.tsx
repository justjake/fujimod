import { render } from '@solidjs/web';
import { afterEach, beforeEach, expect, test, vi } from 'vite-plus/test';
import { FluidKitSettingsScope } from './FluidKitSettings';

let dispose: (() => void) | undefined;
let previousUrl: string;

beforeEach(() => {
  previousUrl = location.href;
  history.replaceState(history.state, '', '/docs/fluid-kit/');
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  localStorage.clear();
  history.replaceState(history.state, '', previousUrl);
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

test('hydrates saved settings and applies saved density to the host URL', async () => {
  localStorage.setItem(
    'fluid-kit-material-settings',
    JSON.stringify({
      look: 'fujimod',
      quality: 0.65,
      effects: false,
      backdrop: true,
      merge: 24,
    }),
  );
  localStorage.setItem('fluid-kit-preview-density', '3');
  const densityChange = vi.fn();
  window.addEventListener('focal-density-change', densityChange);
  const host = document.createElement('div');
  document.body.append(host);
  dispose = render(
    () => (
      <FluidKitSettingsScope>
        <p>Fluid Kit</p>
      </FluidKitSettingsScope>
    ),
    host,
  );
  await new Promise((resolve) => setTimeout(resolve, 0));

  expect(host.querySelector<HTMLSelectElement>('[aria-label="Material"]')?.value).toBe('fujimod');
  expect(host.querySelector<HTMLInputElement>('[aria-label="Merge distance"]')?.value).toBe('24');
  expect(host.querySelector<HTMLSelectElement>('[aria-label="Resolution"]')?.value).toBe('3');
  expect(new URL(location.href).searchParams.get('density')).toBe('3');
  expect(densityChange).toHaveBeenCalled();
  window.removeEventListener('focal-density-change', densityChange);
});

test('persists material and density changes without navigating the host page', () => {
  const host = document.createElement('div');
  document.body.append(host);
  dispose = render(
    () => (
      <FluidKitSettingsScope>
        <p>Fluid Kit</p>
      </FluidKitSettingsScope>
    ),
    host,
  );

  const material = host.querySelector<HTMLSelectElement>('[aria-label="Material"]')!;
  material.value = 'fujimod';
  material.dispatchEvent(new Event('change', { bubbles: true }));
  expect(JSON.parse(localStorage.getItem('fluid-kit-material-settings') ?? '{}')).toMatchObject({
    look: 'fujimod',
    quality: 1,
    effects: true,
    backdrop: true,
  });

  const density = host.querySelector<HTMLSelectElement>('[aria-label="Resolution"]')!;
  density.value = '2';
  density.dispatchEvent(new Event('change', { bubbles: true }));
  expect(new URL(location.href).searchParams.get('density')).toBe('2');
  expect(localStorage.getItem('fluid-kit-preview-density')).toBe('2');
});
