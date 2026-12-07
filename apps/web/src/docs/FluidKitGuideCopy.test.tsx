import { render } from '@solidjs/web';
import { afterEach, expect, test } from 'vite-plus/test';
import { fluidKitPages, fluidKitRoot } from './fluid-kit-pages.ts';
import FluidKitCompare from './FluidKitCompare';

let dispose: (() => void) | undefined;

afterEach(() => {
  dispose?.();
  dispose = undefined;
  document.body.replaceChildren();
  window.history.replaceState(null, '', '/');
});

test('documents the C fields, enums and defaults for native glass', () => {
  const host = document.createElement('div');
  document.body.append(host);
  window.history.pushState(null, '', `${fluidKitRoot}blur/`);
  dispose = render(() => <FluidKitCompare />, host);
  const customize = host.querySelector('#customize')!;
  const example = customize.querySelector('pre code')?.textContent;
  expect(example).toMatch(
    /FOCAL_FLUID_GLASS\("select",[\s\S]*FOCAL_FLUID_STRETCH_X[\s\S]*\)\s*\{\s*FOCAL_FLUID_GLASS_LABEL\(/,
  );
  expect(customize.textContent).toContain('.variants.transparency');
  expect(customize.textContent).toContain('FOCAL_GLASS_BACKDROP');
  const colors = host.querySelector('#colors pre code')?.textContent;
  expect(colors).toContain('Focal_FluidGlassVariants_resolve(NULL, dark, &warm)');
  expect(colors).toContain('.resolved_look = &warm');
  expect(colors).toContain('.label_color = {23, 23, 23, 255}');
  expect(host.querySelector('#groups')?.textContent).toContain('FOCAL_FLUID_GROUP_MERGE');
  expect(host.querySelector('#press')?.textContent).toContain('variants.swell_scale');
  expect(host.querySelector('#press')?.textContent).toContain('variants.stretch_strength');
});

test.each(fluidKitPages)('$title presents its native guide and local section links', (guide) => {
  const host = document.createElement('div');
  document.body.append(host);
  window.history.pushState(null, '', `${fluidKitRoot}${guide.slug}/`);
  dispose = render(() => <FluidKitCompare />, host);
  const article = host.querySelector('article.sdk-component')!;
  expect(article.querySelector('h1')?.textContent).toBe(guide.title);
  expect(article.textContent).not.toMatch(
    /tailwind|@fluidkit\/|npm install|pnpm add|\b(?:React|Svelte|Vue)\b|stylesheet|@starting-style|--(?:lb|fk)-/i,
  );
  for (const link of article.querySelectorAll<HTMLAnchorElement>('a[href*="#"]')) {
    if (link.pathname === location.pathname)
      expect(article.querySelector(link.hash)).not.toBeNull();
  }
});
