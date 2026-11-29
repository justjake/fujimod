import { For, Show } from 'solid-js';
import { getRequestEvent } from '@solidjs/web';
import { SiteFrame } from '../ui/SiteFrame';
import { DocsLayout } from './DocsLayout';
import FocalUIPreview from './FocalUIPreview';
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
        <For each={props.page.sections}>
          {(section) => <a href={'#' + section.id}>{section.title}</a>}
        </For>
        <a href="#api">API reference</a>
      </nav>
      <For each={props.page.sections}>
        {(section) => (
          <section class="fluid-kit-section" id={section.id}>
            <h2>{section.title}</h2>
            <Show when={section.id === 'groups'}>
              <p>
                The Blob examples show the merged outline. The Glass Group component draws a bridge
                between its children and still needs the exact outline and backdrop blur.
              </p>
            </Show>
            <For each={section.examples}>
              {(example) => {
                const preview = focalComponents
                  .find((component) => component.slug === example.component)
                  ?.previews.find((item) => item.slug === example.preview);
                return (
                  <Show when={preview}>
                    {(found) => (
                      <div class="fluid-kit-example" id={example.caseId ?? example.preview}>
                        <FocalUIPreview preview={found()} title={example.title} />
                        <Show when={example.caseId}>
                          {(caseId) => (
                            <a href={fluidKitUpstream + '/playground/#' + caseId()}>
                              Try the upstream example
                            </a>
                          )}
                        </Show>
                      </div>
                    )}
                  </Show>
                );
              }}
            </For>
          </section>
        )}
      </For>
      <section class="fluid-kit-section" id="api">
        <h2>API reference</h2>
        <ul>
          <For each={props.page.api}>
            {(item) => (
              <li>
                <Show when={focalComponents.some((component) => component.slug === item.component)}>
                  <a href={sdkRoot + 'components/' + item.component + '/#api'}>{item.name}</a>
                </Show>
              </li>
            )}
          </For>
        </ul>
      </section>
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
