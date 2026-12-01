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

test('renders the reference data embedded in the Liquid Blur guide', () => {
  const section = (id: string) => mountMarkdown(
    fluidKitGuideCopy.blur.sections.find((item) => item.id === id)!.content,
  );
  const variables = section('customize');
  expect([...variables.querySelectorAll('table')].map((table) => table.tBodies[0]!.rows.length))
    .toEqual([4, 10, 8]);
  expect(variables.querySelector('tbody tr')?.textContent).toContain('--lb-transparency');
  expect(variables.textContent).toContain('--lb-stretch-axis');
  const accessibility = section('accessibility');
  expect(accessibility.querySelector('code')?.textContent).toBe('data-lb-material="solid"');
  expect(accessibility.textContent).toContain('Enter and Space press focused glass');
  expect(section('classes').textContent).toContain('Lights up where it\'s pressed');
  expect(section('groups').textContent).toContain('the glass follows it out and back, neck and all');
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
