import { For, Show } from 'solid-js';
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
  fluidKitRoot,
  fluidKitUpstream,
} from './fluid-kit-pages';
import './docs.css';

const sdkRoot = '/docs/sdk/focal/';
const chapters = [
  {
    title: 'Components',
    pages: fluidKitPages.map((page) => ({ title: page.title, href: fluidKitPagePath(page.slug) })),
  },
];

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
                const preview = focalComponents
                  .find((component) => component.slug === example.component)
                  ?.previews.find((item) => item.slug === example.preview);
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

function Index() {
  return (
    <article class="sdk-index fluid-kit-index">
      <h1>Fluid Kit</h1>
      <p>Interactive examples and API references for the FocalUI port of Fluid Kit.</p>
      <ul>
        <For each={chapters[0].pages}>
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
        <Show when={component} fallback={<Index />}>
          {(found) => <ComponentDocs page={found()} />}
        </Show>
      </DocsLayout>
    </SiteFrame>
  );
}
