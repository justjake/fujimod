import { For, Show } from 'solid-js';
import { getRequestEvent } from '@solidjs/web';
import { SiteFrame } from '../ui/SiteFrame';
import { DocsLayout } from './DocsLayout';
import { componentHref, isFluidKit, focalRoot as sdkRoot } from './sdk-routes';
import { ComponentReference } from './ComponentReference';
import { sdkDirectory, sdkHome } from './sdk-directory';
import { focalComponents } from './sdk-data';
import { focalGroups } from './focal-groups';
import FocalUIPreview from './FocalUIPreview';
import './docs.css';

const coreComponents = focalComponents.filter((entry) => !isFluidKit(entry));
const groups = focalGroups(coreComponents);

function currentPath(): string {
  return new URL(getRequestEvent()?.request.url ?? window.location.href).pathname;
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
      <DocsLayout home={sdkHome} sections={sdkDirectory} path={path}>
        <Show when={component} fallback={<Index />}>
          {(found) => <ComponentReference component={found()} breadcrumbs={breadcrumbs} />}
        </Show>
      </DocsLayout>
    </SiteFrame>
  );
}
