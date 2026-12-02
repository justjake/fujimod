import type { JSX } from '@solidjs/web';
import { For, Show, onSettled } from 'solid-js';
import { manualRoot } from './manual-routes';
import { sdkDirectory } from './sdk-directory';
import './docs-layout.css';

type DocLink = { title: string; href: string };
type DocChapter = { title: string; pages: readonly DocLink[] };

export function DocsLayout(props: {
  path: string;
  manualChapters?: readonly DocChapter[];
  index?: DocLink;
  search?: JSX.Element;
  children: JSX.Element;
}) {
  const path = () => (props.path.endsWith('/') ? props.path : props.path + '/');
  const current = (href: string) => (path() === href ? 'page' : undefined);

  let directory!: HTMLElement;
  onSettled(() => {
    if (window.matchMedia?.('(max-width: 900px)').matches) {
      directory
        .querySelectorAll<HTMLDetailsElement>('.docs-sdk > details[open]')
        .forEach((branch) => {
          branch.open = false;
        });
    }
  });

  return (
    <div class="docs-layout">
      <aside class="docs-sidebar">
        <nav ref={directory} class="docs-directory" aria-label="Documentation directory">
          <div class="docs-directory-home">
            <a href="/docs/" aria-current={current('/docs/')}>
              Documentation
            </a>
            <a href={manualRoot} aria-current={current(manualRoot)}>
              Manual
            </a>
          </div>
          <div class="docs-directory-label">SDKs</div>
          <ul>
            <For each={sdkDirectory}>
              {(sdk) => (
                <li class="docs-sdk">
                  <a
                    class="docs-sdk-root"
                    href={sdk.href}
                    aria-current={
                      current(sdk.href) ?? (path().startsWith(sdk.href) ? 'location' : undefined)
                    }
                  >
                    {sdk.title}
                  </a>
                  <details open={path().startsWith(sdk.href)}>
                    <summary aria-label={sdk.title + ' contents'}></summary>
                    <ul class="docs-sdk-chapters">
                      <For each={sdk.chapters}>
                        {(chapter) => (
                          <li>
                            <details open={chapter.pages.some((page) => current(page.href))}>
                              <summary>{chapter.title}</summary>
                              <ul class="docs-sdk-pages">
                                <For each={chapter.pages}>
                                  {(page) => (
                                    <li>
                                      <a href={page.href} aria-current={current(page.href)}>
                                        {page.title}
                                      </a>
                                    </li>
                                  )}
                                </For>
                              </ul>
                            </details>
                          </li>
                        )}
                      </For>
                    </ul>
                  </details>
                </li>
              )}
            </For>
          </ul>
        </nav>
        <Show when={props.manualChapters}>
          {(chapters) => (
            <nav class="docs-manual-nav" aria-label="Manual">
              {props.search}
              <div class="docs-sidebar-pages">
                <ul>
                  <For each={chapters()}>
                    {(chapter) => (
                      <li class="docs-chapter">
                        <span>{chapter.title}</span>
                        <ul>
                          <For each={chapter.pages}>
                            {(page) => (
                              <li>
                                <a href={page.href} aria-current={current(page.href)}>
                                  {page.title}
                                </a>
                              </li>
                            )}
                          </For>
                        </ul>
                      </li>
                    )}
                  </For>
                </ul>
                <Show when={props.index}>
                  {(index) => (
                    <a class="docs-index" href={index().href} aria-current={current(index().href)}>
                      {index().title}
                    </a>
                  )}
                </Show>
              </div>
            </nav>
          )}
        </Show>
      </aside>
      <main>{props.children}</main>
    </div>
  );
}
