import { For, Show } from 'solid-js';
import { getRequestEvent } from '@solidjs/web';
import { SiteFrame } from '../ui/SiteFrame';
import { DocsLayout } from './DocsLayout';
import { componentHref, focalRoot as sdkRoot, fluidKitRoot, isFluidKit } from './sdk-routes';
import { ComponentReference } from './ComponentReference';
import { focalComponents } from './sdk-data';
import FocalUIPreview from './FocalUIPreview';
import './docs.css';

function currentPath(): string {
  return new URL(getRequestEvent()?.request.url ?? window.location.href).pathname;
}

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
const coreComponents = focalComponents.filter((component) => !isFluidKit(component));
const groups = [
  {
    id: 'primitives',
    title: 'Primitives',
    example: 'material',
    description: 'Drawing and layout building blocks for your own controls.',
    components: coreComponents.filter((component) => primitives.has(component.slug)),
  },
  {
    id: 'compositions',
    title: 'Compositions',
    example: 'fly-out-picker',
    description: 'Controls and screens that combine layout, drawing, focus, and input.',
    components: coreComponents.filter(
      (component) =>
        !primitives.has(component.slug) && !reference.has(component.slug),
    ),
  },
  {
    id: 'shared-api',
    title: 'Shared API',
    components: coreComponents.filter((component) => reference.has(component.slug)),
  },
].filter((group) => group.components.length);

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

function Index() {
  return (
    <article class="sdk-index">
      <h1>FocalUI</h1>
      <p>For Liquid Glass and the motion components, see <a href={fluidKitRoot}>Fluid Kit</a>.</p>
      <nav class="sdk-mobile-nav sdk-jumps" aria-label="SDK groups">
        <For each={groups}>{(group) => <a href={`${sdkRoot}#${group.id}`}>{group.title}</a>}</For>
      </nav>
      <For each={groups}>
        {(group) => (
          <section class="sdk-index-group" id={group.id} aria-labelledby={`${group.id}-title`}>
            <h2 id={`${group.id}-title`}>{group.title}</h2>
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
  const normalized = path.endsWith('/') ? path : path + '/';
  const component = coreComponents.find((entry) => componentHref(entry) === normalized);
  const breadcrumbs = [{ title: 'FocalUI', href: sdkRoot }];
  const group = component && groups.find((group) => group.components.includes(component));
  if (group) breadcrumbs.push({ title: group.title, href: sdkRoot + '#' + group.id });
  return (
    <SiteFrame class="sdk-docs">
      <DocsLayout
        title="FocalUI"
        home={{ title: 'FocalUI', href: sdkRoot }}
        chapters={component ? chapters : indexChapters}
        path={path}
      >
        <Show when={component} fallback={<Index />}>
          {(found) => <ComponentReference component={found()} breadcrumbs={breadcrumbs} />}
        </Show>
      </DocsLayout>
    </SiteFrame>
  );
}
