import { For, Show, createMemo, createSignal, onSettled } from 'solid-js';
import { getRequestEvent } from '@solidjs/web';
import { SiteFrame } from '../ui/SiteFrame';
import { DocsLayout } from './DocsLayout';
import FocalUIPreview, { FocalPreviewFrame } from './FocalUIPreview';
import { Markdown } from './Markdown';
import { focalComponents } from './sdk-data';
import {
  fluidKitPageAt,
  fluidKitPagePath,
  fluidKitPages,
  fluidKitPlayground,
  fluidKitRoot,
  fluidKitUpstream,
} from './fluid-kit-pages';
import './docs.css';

const sdkRoot = '/docs/sdk/focal/';
const playgroundLink = { title: 'Playground', href: fluidKitPlayground };
const componentLinks = fluidKitPages.map((page) => ({
  title: page.title,
  href: fluidKitPagePath(page.slug),
}));
const chapters = [
  { title: 'Examples', pages: [playgroundLink] },
  { title: 'Components', pages: componentLinks },
];

// These guides teach cases in a different order from the playground.
const playgroundOrder = new Map([
  [
    'blur',
    [
      'blur-dock',
      'blur-stretch',
      'blur-drops',
      'blur-scroll',
      'blur-edge',
      'blur-lens',
      'blur-clipped',
      'blur-variants',
    ],
  ],
  [
    'morph',
    [
      'morph-corner',
      'morph-upward',
      'morph-capsule',
      'morph-field',
      'morph-group',
      'morph-over-group',
      'morph-squircle',
      'morph-far',
      'morph-edges',
    ],
  ],
]);

const playgroundGroups = fluidKitPages.flatMap((page) => {
  const cases = page.sections.flatMap((section) =>
    (section.examples ?? []).flatMap((example) =>
      example.caseId
        ? [{ ...example, caseId: example.caseId, guide: fluidKitPagePath(page.slug) }]
        : [],
    ),
  );
  const order = playgroundOrder.get(page.slug);
  if (order) cases.sort((a, b) => order.indexOf(a.caseId) - order.indexOf(b.caseId));
  return cases.length ? [{ title: page.slug === 'blur' ? 'Blur' : page.title, cases }] : [];
});
const playgroundCases = playgroundGroups.flatMap((group) => group.cases);
const firstCase = playgroundCases[0].caseId;

function previewFor(component: string, slug: string) {
  return focalComponents
    .find((entry) => entry.slug === component)
    ?.previews.find((preview) => preview.slug === slug);
}

function ComponentDocs(props: { page: (typeof fluidKitPages)[number] }) {
  const original = () => fluidKitUpstream + '/' + props.page.slug + '/';
  const sections = (): typeof props.page.sections =>
    props.page.sections.some((section) => section.id === 'api')
      ? props.page.sections
      : [...props.page.sections, { id: 'api', title: 'API reference' }];
  return (
    <article class="sdk-component fluid-kit-compare">
      <nav class="sdk-mobile-nav sdk-breadcrumbs" aria-label="Fluid Kit location">
        <a href={fluidKitRoot}>Fluid Kit</a>
      </nav>
      <header class="sdk-component-header">
        <h1>{props.page.title}</h1>
      </header>
      <p>
        <a href={original()}>Upstream Fluid Kit docs</a>
      </p>
      <nav class="fluid-kit-jumps" aria-label="On this page">
        <For each={sections()}>{(section) => <a href={'#' + section.id}>{section.title}</a>}</For>
      </nav>
      <For each={sections()}>
        {(section) => (
          <section class="fluid-kit-section" id={section.id}>
            <h2>{section.title}</h2>
            <Show when={section.content}>{(content) => <Markdown text={content()} />}</Show>
            <For each={section.examples}>
              {(example) => {
                const preview = previewFor(example.component, example.preview);
                return (
                  <Show when={preview}>
                    {(found) => (
                      <div
                        class={section.tiles ? 'fluid-kit-tile' : 'fluid-kit-example'}
                        id={example.caseId ?? example.preview}
                      >
                        <Show
                          when={section.tiles}
                          fallback={
                            <>
                              <FocalUIPreview preview={found()} title={example.title} />
                              <Show when={example.caseId}>
                                {(caseId) => (
                                  <a href={fluidKitUpstream + '/playground/#' + caseId()}>
                                    Try the upstream example
                                  </a>
                                )}
                              </Show>
                            </>
                          }
                        >
                          <div>
                            <h3>
                              <code>{example.title}</code>
                            </h3>
                            <p>{found().description}</p>
                          </div>
                          <FocalPreviewFrame preview={found()} title={example.title} />
                        </Show>
                      </div>
                    )}
                  </Show>
                );
              }}
            </For>
            <Show when={section.id === 'api'}>
              <ul>
                <For each={props.page.api}>
                  {(item) => (
                    <Show
                      when={focalComponents.some((component) => component.slug === item.component)}
                    >
                      <li>
                        <a href={sdkRoot + 'components/' + item.component + '/#api'}>{item.name}</a>
                      </li>
                    </Show>
                  )}
                </For>
              </ul>
            </Show>
          </section>
        )}
      </For>
    </article>
  );
}

function Playground() {
  const [selected, setSelected] = createSignal(firstCase);
  const current = createMemo(() => playgroundCases.find((item) => item.caseId === selected()));
  onSettled(() => {
    const readHash = () => {
      const id = window.location.hash.slice(1);
      setSelected(playgroundCases.some((item) => item.caseId === id) ? id : firstCase);
    };
    readHash();
    window.addEventListener('hashchange', readHash);
    return () => window.removeEventListener('hashchange', readHash);
  });
  return (
    <article class="sdk-component fluid-kit-playground">
      <nav class="sdk-mobile-nav sdk-breadcrumbs" aria-label="Fluid Kit location">
        <a href={fluidKitRoot}>Fluid Kit</a>
      </nav>
      <header class="sdk-component-header">
        <h1>Playground</h1>
      </header>
      <label class="fluid-kit-case-picker">
        <span>Example</span>
        <select
          value={selected()}
          onChange={(event) => {
            window.location.hash = event.currentTarget.value;
          }}
        >
          <For each={playgroundGroups}>
            {(group) => (
              <optgroup label={group.title}>
                <For each={group.cases}>
                  {(example) => (
                    <option value={example.caseId} selected={selected() === example.caseId}>
                      {example.title}
                    </option>
                  )}
                </For>
              </optgroup>
            )}
          </For>
        </select>
      </label>
      <Show when={current()} keyed>
        {(example) => (
          <section class="fluid-kit-example" id={example.caseId}>
            <Show
              when={previewFor(example.component, example.preview)}
              fallback={<p>Preview unavailable.</p>}
            >
              {(preview) => <FocalUIPreview preview={preview()} title={example.title} />}
            </Show>
            <nav class="fluid-kit-jumps" aria-label="Example references">
              <a href={example.guide + '#' + example.caseId}>Component guide</a>
              <a href={fluidKitUpstream + '/playground/#' + example.caseId}>Upstream example</a>
            </nav>
          </section>
        )}
      </Show>
    </article>
  );
}

function Index() {
  return (
    <article class="sdk-index fluid-kit-index">
      <h1>Fluid Kit</h1>
      <p>Interactive examples and API references for the FocalUI port of Fluid Kit.</p>
      <ul>
        <For each={[playgroundLink, ...componentLinks]}>
          {(page) => (
            <li>
              <a href={page.href}>{page.title}</a>
            </li>
          )}
        </For>
      </ul>
    </article>
  );
}

export default function FluidKitCompare() {
  const pathname = new URL(getRequestEvent()?.request.url ?? window.location.href).pathname;
  const path = pathname.endsWith('/') ? pathname : pathname + '/';
  const component = fluidKitPageAt(path);
  return (
    <SiteFrame class="sdk-docs">
      <DocsLayout
        title="Fluid Kit"
        home={{ title: 'Fluid Kit', href: fluidKitRoot }}
        index={{ title: 'FocalUI SDK', href: sdkRoot + '#fluid-kit' }}
        chapters={chapters}
        path={path}
      >
        <Show when={component} fallback={path === fluidKitPlayground ? <Playground /> : <Index />}>
          {(found) => <ComponentDocs page={found()} />}
        </Show>
      </DocsLayout>
    </SiteFrame>
  );
}
