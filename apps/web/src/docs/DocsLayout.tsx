import type { JSX } from '@solidjs/web';
import { For, Show } from 'solid-js';
import { manualRoot } from './manual-routes';
import { sdkDirectory } from './sdk-directory';
import './docs-layout.css';

type DocLink = { title: string; href: string };
type DocChapter = { title: string; pages: readonly DocLink[] };

function ChapterLinks(props: { chapters: readonly DocChapter[]; path: string }) {
  return (
    <For each={props.chapters}>
      {(chapter) => (
        <section class="docs-contents-group">
          <h2>{chapter.title}</h2>
          <ul>
            <For each={chapter.pages}>
              {(page) => (
                <li>
                  <a href={page.href} aria-current={page.href === props.path ? 'page' : undefined}>
                    {page.title}
                  </a>
                </li>
              )}
            </For>
          </ul>
        </section>
      )}
    </For>
  );
}

export function DocsLayout(props: {
  path: string;
  manualChapters?: readonly DocChapter[];
  index?: DocLink;
  search?: JSX.Element;
  children: JSX.Element;
}) {
  const path = () => (props.path.endsWith('/') ? props.path : props.path + '/');
  const current = (href: string) => (path() === href ? 'page' : undefined);

  const activeSdk = () => sdkDirectory.find((sdk) => path().startsWith(sdk.href));

  return (
    <div class="docs-layout">
      <aside class="docs-sidebar">
        <nav class="docs-directory" aria-label="Documentation directory">
          <div class="docs-directory-home">
            <a href="/docs/" aria-current={current('/docs/')}>
              Documentation
            </a>
            <a href={manualRoot} aria-current={current(manualRoot)}>
              Manual
            </a>
          </div>
          <div class="docs-directory-toolbar">
            <ul class="docs-sdk-switcher" aria-label="SDKs">
              <For each={sdkDirectory}>
                {(sdk) => (
                  <li>
                    <a
                      href={sdk.href}
                      aria-current={
                        current(sdk.href) ?? (sdk === activeSdk() ? 'location' : undefined)
                      }
                    >
                      {sdk.title}
                    </a>
                  </li>
                )}
              </For>
            </ul>
            <Show when={activeSdk()}>
              <button type="button" class="docs-contents-trigger" popovertarget="docs-contents">
                <span class="docs-menu-icon" aria-hidden="true" />
                Contents
              </button>
            </Show>
          </div>
          <Show when={activeSdk()}>
            {(sdk) => (
              <>
                <div class="docs-desktop-contents">
                  <ChapterLinks chapters={sdk().chapters} path={path()} />
                </div>
                <div
                  id="docs-contents"
                  class="docs-contents-sheet"
                  popover="auto"
                  aria-labelledby="docs-contents-title"
                  role="region"
                >
                  <div class="docs-sheet-header">
                    <strong id="docs-contents-title">{sdk().title}</strong>
                    <button
                      type="button"
                      popovertarget="docs-contents"
                      popovertargetaction="hide"
                      aria-label="Close contents"
                    >
                      ×
                    </button>
                  </div>
                  <ChapterLinks chapters={sdk().chapters} path={path()} />
                </div>
              </>
            )}
          </Show>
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
