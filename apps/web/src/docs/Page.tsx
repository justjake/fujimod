import { For, Show } from 'solid-js';
import { getRequestEvent } from '@solidjs/web';
import { SiteFrame } from '../ui/SiteFrame';
import { DocsLayout } from './DocsLayout';
import { fluidKitPagePath, fluidKitRoot } from './fluid-kit-pages';
import { focalComponents, type FocalApiDeclaration, type FocalComponent } from './sdk-data';
import FocalUIPreview from './FocalUIPreview';
import { Markdown, highlightC } from './Markdown';
import './docs.css';

function currentPath(): string {
  return new URL(getRequestEvent()?.request.url ?? window.location.href).pathname;
}

function slugFromPath(path: string): string | undefined {
  return /^\/docs\/sdk\/focal\/components\/([^/]+)\/?$/.exec(path)?.[1];
}

function componentAt(path: string): FocalComponent | undefined {
  const slug = slugFromPath(path);
  return slug ? focalComponents.find((component) => component.slug === slug) : undefined;
}

function declarationSignature(declaration: FocalApiDeclaration): string {
  return declaration.signature;
}

const sdkRoot = '/docs/sdk/focal/';
const primitives = new Set([
  'artwork',
  'caret',
  'changed-dot',
  'checkbox',
  'checkmark',
  'custom',
  'drop-shadow',
  'floating-chevron',
  'focus-bar',
  'grid',
  'image',
  'inline-text',
  'material',
  'monogram',
  'pointer',
  'row-card',
  'scroll-arrow',
  'switch',
  'theme-assets',
  'value',
  'vector-icon',
]);
const reference = new Set(['action-kind', 'components']);
const fluidKit = (component: FocalComponent) => component.header.startsWith('focal/fluid-kit/');
const groups = [
  {
    id: 'primitives',
    title: 'Primitives',
    example: 'material',
    description: 'Drawing and layout building blocks for your own controls.',
    components: focalComponents.filter((component) => primitives.has(component.slug)),
  },
  {
    id: 'compositions',
    title: 'Compositions',
    example: 'fly-out-picker',
    description: 'Controls and screens that combine layout, drawing, focus, and input.',
    components: focalComponents.filter(
      (component) =>
        !fluidKit(component) && !primitives.has(component.slug) && !reference.has(component.slug),
    ),
  },
  {
    id: 'fluid-kit',
    title: 'Fluid Kit',
    example: 'fluid-glass',
    description: 'Glass, gesture and motion components, and their shared C library.',
    components: focalComponents.filter(fluidKit),
  },
  {
    id: 'shared-api',
    title: 'Shared API',
    components: focalComponents.filter((component) => reference.has(component.slug)),
  },
].filter((group) => group.components.length);

const componentHref = (component: FocalComponent) => `${sdkRoot}components/${component.slug}/`;
const chapters = groups.map((group) => ({
  title: group.title,
  pages: group.components.map((component) => ({
    title: component.title,
    href: componentHref(component),
  })),
}));
const indexChapters = [
  {
    title: 'On this page',
    pages: groups.map((group) => ({ title: group.title, href: `${sdkRoot}#${group.id}` })),
  },
];

function Members(props: { declaration: FocalApiDeclaration }) {
  return (
    <Show when={props.declaration.members.length}>
      <dl class="sdk-members">
        <For each={props.declaration.members}>
          {(member) => (
            <div class="sdk-member">
              <dt>
                <code>{member.name}</code>
                <Show when={member.type}>
                  <span class="sdk-member-type">{member.type}</span>
                </Show>
              </dt>
              <dd>
                <Markdown text={member.comment} inline />
              </dd>
            </div>
          )}
        </For>
      </dl>
    </Show>
  );
}

function ComponentPage(props: { component: FocalComponent }) {
  const group = () => groups.find((item) => item.components.includes(props.component));
  const path = () => componentHref(props.component);
  return (
    <article class="sdk-component">
      <nav class="sdk-mobile-nav sdk-breadcrumbs" aria-label="SDK location">
        <a href={sdkRoot}>Focal SDK</a>
        <Show when={group()}>
          {(section) => <a href={`${sdkRoot}#${section().id}`}>{section().title}</a>}
        </Show>
      </nav>
      <header class="sdk-component-header">
        <h1>{props.component.title}</h1>
        <p class="sdk-header-name">{props.component.header}</p>
      </header>
      <Show when={props.component.previews.length && props.component.declarations.length}>
        <nav class="sdk-mobile-nav sdk-jumps" aria-label="On this page">
          <a href={`${path()}#examples`}>Examples</a>
          <a href={`${path()}#api`}>API reference</a>
        </nav>
      </Show>
      <Show when={props.component.slug === 'fluid-blob'}>
        <p>
          <a href={fluidKitPagePath('blur') + '#groups'}>Glass groups in the Liquid Blur guide</a>
        </p>
      </Show>
      <Show when={props.component.summary}>
        <div class="sdk-summary">
          <Markdown text={props.component.summary} />
        </div>
      </Show>
      <Show when={props.component.previews.length}>
        <div id="examples">
          <For each={props.component.previews}>
            {(preview) => <FocalUIPreview preview={preview} />}
          </For>
        </div>
      </Show>
      <Show when={props.component.declarations.length}>
        <section id="api" aria-label="API reference">
          <For each={props.component.declarations}>
            {(declaration) => (
              <section class="sdk-declaration" id={declaration.name}>
                <h2>{declaration.name}</h2>
                <pre>
                  <code>{highlightC(declarationSignature(declaration))}</code>
                </pre>
                <Show when={declaration.comment}>
                  <Markdown text={declaration.comment} />
                </Show>
                <Members declaration={declaration} />
              </section>
            )}
          </For>
        </section>
      </Show>
    </article>
  );
}

function Index() {
  return (
    <article class="sdk-index">
      <h1>FocalUI</h1>
      <nav class="sdk-mobile-nav sdk-jumps" aria-label="SDK groups">
        <For each={groups}>{(group) => <a href={`${sdkRoot}#${group.id}`}>{group.title}</a>}</For>
      </nav>
      <For each={groups}>
        {(group) => (
          <section class="sdk-index-group" id={group.id} aria-labelledby={`${group.id}-title`}>
            <h2 id={`${group.id}-title`}>{group.title}</h2>
            <Show when={group.id === 'fluid-kit'}>
              <p>
                <a href={fluidKitRoot}>Fluid Kit guides</a>
              </p>
            </Show>
            <Show when={group.description}>
              <p>{group.description}</p>
            </Show>
            <Show
              when={
                group.components.find((component) => component.slug === group.example)?.previews[0]
              }
            >
              {(preview) => <FocalUIPreview preview={preview()} />}
            </Show>
            <ul>
              <For each={group.components}>
                {(component) => (
                  <li>
                    <a href={componentHref(component)}>{component.title}</a>
                  </li>
                )}
              </For>
            </ul>
          </section>
        )}
      </For>
    </article>
  );
}

export default function Docs() {
  const path = currentPath();
  const component = componentAt(path);
  return (
    <SiteFrame class="sdk-docs">
      <DocsLayout
        title="FocalUI"
        home={{ title: 'FocalUI', href: sdkRoot }}
        chapters={component ? chapters : indexChapters}
        path={path}
      >
        <Show when={component} fallback={<Index />}>
          {(found) => <ComponentPage component={found()} />}
        </Show>
      </DocsLayout>
    </SiteFrame>
  );
}
