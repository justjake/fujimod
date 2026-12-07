import { For, Show } from 'solid-js';
import { getRequestEvent } from '@solidjs/web';
import { SiteFrame } from '../ui/SiteFrame';
import { DocsLayout } from './DocsLayout';
import { sdkDirectory, sdkHome } from './sdk-directory';
import './docs-overview.css';

export default function DocsOverview() {
  const path = new URL(getRequestEvent()?.request.url ?? window.location.href).pathname;
  const sdk = sdkDirectory.find(
    ({ library }) => library.href === path || library.href === path + '/',
  );
  return (
    <SiteFrame class={sdk ? 'sdk-docs' : 'docs-overview'}>
      <DocsLayout home={sdkHome} sections={sdkDirectory} path={path}>
        <article class="docs-landing">
          <Show
            when={sdk}
            fallback={
              <>
                <h1>Fujimod SDK</h1>
                <For each={sdkDirectory}>
                  {(section) => (
                    <a class="docs-overview-card" href={section.library.href}>
                      <h2>{section.library.title}</h2>
                      <p>{section.description}</p>
                    </a>
                  )}
                </For>
              </>
            }
          >
            {(section) => (
              <>
                <h1>{section().library.title}</h1>
                <p>{section().description}</p>
                <Show when={section().library.href === '/docs/fluid-kit/'}>
                  <p>
                    Fluid Kit UI is experimental and unavailable for mod development pending
                    on-camera performance testing.
                  </p>
                </Show>
                <For each={section().chapters}>
                  {(chapter) => (
                    <section id={chapter.title === 'C API' ? 'api' : undefined}>
                      <h2>{chapter.title}</h2>
                      <ul>
                        <For each={chapter.pages}>
                          {(page) => (
                            <li>
                              <a href={page.href}>{page.title}</a>
                            </li>
                          )}
                        </For>
                      </ul>
                    </section>
                  )}
                </For>
              </>
            )}
          </Show>
        </article>
      </DocsLayout>
    </SiteFrame>
  );
}
