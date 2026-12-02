import { render } from '@solidjs/web';
import { afterEach, expect, test } from 'vite-plus/test';
import { fluidKitGuideCopy } from './fluid-kit-guide-copy.generated.ts';
import { fluidKitPages, fluidKitRoot } from './fluid-kit-pages.ts';
import FluidKitCompare from './FluidKitCompare';
import { Markdown } from './Markdown';

let dispose: (() => void) | undefined;

afterEach(() => {
  dispose?.();
  dispose = undefined;
  document.body.replaceChildren();
  window.history.replaceState(null, '', '/');
});

function mountMarkdown(text: string): HTMLElement {
  dispose?.();
  dispose = undefined;
  const host = document.createElement('div');
  document.body.append(host);
  dispose = render(() => <Markdown text={text} />, host);
  return host;
}

test('renders upstream links, tables, and spring snippets with their context', () => {
  const core = fluidKitPages.find((page) => page.slug === 'core')!;
  expect(core.intro).toContain('element measurement');
  expect(core.sections.map((section) => section.id)).toEqual(
    fluidKitGuideCopy.core.sections.map((section) => section.id),
  );
  expect(core.sections[0]?.content).not.toContain(core.intro);

  const packages = mountMarkdown(core.sections.find((section) => section.id === 'packages')!.upstreamContent!);
  expect(packages.querySelector('table')?.textContent).toContain('@fluidkit/core');
  expect(packages.querySelector('a[href]')?.getAttribute('href')).toBe(`${fluidKitRoot}motion/`);
  expect(packages.querySelector('a[href="/docs/fluid-kit/core/#contract"]')).not.toBeNull();

  const spring = fluidKitGuideCopy.core.sections.find((section) => section.id === 'spring')!.content;
  const channelNote = spring.indexOf('Each channel can have its own spring:');
  expect(channelNote).toBeGreaterThanOrEqual(0);
  expect(spring.indexOf('new SpringAnimator(', channelNote)).toBeGreaterThan(channelNote);
  const springPage = mountMarkdown(spring);
  expect(springPage.textContent).toContain('Each channel can have its own spring:');
  expect(springPage.querySelectorAll('pre code')[1]?.textContent).toContain(
    'scale: { duration: 0.45',
  );
});

test('retains FAQ question labels as rendered headings', () => {
  const faq = fluidKitGuideCopy.blur.sections.find((section) => section.id === 'faq')!.content;
  const rendered = mountMarkdown(faq);
  expect([...rendered.querySelectorAll('h3')].map((heading) => heading.textContent)).toContain(
    'Does it need JavaScript?',
  );
  expect([...rendered.querySelectorAll('h3')].map((heading) => heading.textContent)).toContain(
    'How do I use it with React, Vue or Svelte?',
  );

  const liftHow = fluidKitGuideCopy.lift.sections.find((section) => section.id === 'how')!.content;
  const renderedLift = mountMarkdown(liftHow);
  expect([...renderedLift.querySelectorAll('h3')].map((heading) => heading.textContent)).toContain(
    'The press',
  );
});

test('documents the C fields, enums and defaults for native glass', () => {
  const host = document.createElement('div');
  document.body.append(host);
  window.history.pushState(null, '', `${fluidKitRoot}blur/`);
  dispose = render(() => <FluidKitCompare />, host);
  const customize = host.querySelector('#customize')!;
  const example = customize.querySelector('pre code')?.textContent;
  expect(example).toMatch(/FOCAL_FLUID_GLASS\("select",[\s\S]*FOCAL_FLUID_STRETCH_X[\s\S]*\)\s*\{\s*FOCAL_FLUID_GLASS_LABEL\(/);
  expect(customize.textContent).toContain('.variants.transparency');
  expect(customize.textContent).toContain('FOCAL_GLASS_BACKDROP');
  const colors = host.querySelector('#colors pre code')?.textContent;
  expect(colors).toContain('Focal_FluidGlassVariants_resolve(NULL, dark, &warm)');
  expect(colors).toContain('.resolved_look = &warm');
  expect(colors).toContain('.label_color = {23, 23, 23, 255}');
  expect(host.querySelector('#groups')?.textContent).toContain('FOCAL_FLUID_GROUP_MERGE');
  expect(host.querySelector('#press')?.textContent).toContain('variants.swell_scale');
  expect(host.querySelector('#press')?.textContent).toContain('variants.stretch_strength');
  for (const guide of fluidKitPages) {
    for (const section of guide.sections) {
      expect([section.content, section.upstreamContent].join(' ')).not.toMatch(/--(?:lb|fk)-[a-z]/);
    }
  }
});

test('renders the intro before unchanged sections and labels upstream and Focal copy', () => {
  const host = document.createElement('div');
  document.body.append(host);
  window.history.pushState(null, '', `${fluidKitRoot}core/`);
  dispose = render(() => <FluidKitCompare />, host);

  const intro = host.querySelector('.fluid-kit-upstream-intro');
  const sections = [...host.querySelectorAll<HTMLElement>('.fluid-kit-section')];
  expect(intro?.textContent).toContain('Every feature without a framework');
  if (!intro) throw new Error('The upstream introduction was not rendered.');
  expect(sections.slice(0, fluidKitGuideCopy.core.sections.length).map((section) => section.id)).toEqual(
    fluidKitGuideCopy.core.sections.map((section) => section.id),
  );
  expect(intro.compareDocumentPosition(sections[0]!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

  const spring = host.querySelector<HTMLElement>('#spring')!;
  expect(spring.querySelector('.fluid-kit-upstream-copy strong')?.textContent).toBe('Upstream Fluid Kit');
  expect(spring.querySelector('.fluid-kit-focal-copy strong')?.textContent).toBe('Focal port');
  expect(spring.querySelector('.fluid-kit-upstream-copy')?.textContent).toContain(
    'Each channel can have its own spring:',
  );
  expect(spring.querySelectorAll('.fluid-kit-upstream-copy pre code')[1]?.textContent).toContain(
    'scale: { duration: 0.45',
  );
});
