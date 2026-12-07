import type { JSX } from '@solidjs/web';
import { For, Show } from 'solid-js';
import './docs-layout.css';
import { FluidKitSettingsScope } from './FluidKitSettings';

type DocLink = { title: string; href: string };
export type DocsSection = {
  library?: DocLink & { id: string };
  chapters: readonly { title: string; pages: readonly DocLink[] }[];
};

export function DocsLayout(props: {
  home: DocLink;
  sections: readonly DocsSection[];
  path: string;
  search?: JSX.Element;
  index?: DocLink;
  children: JSX.Element;
}) {
  const current = (href: string) =>
    (props.path.endsWith('/') ? props.path : props.path + '/') === href ? 'page' : undefined;
  const libraries = () =>
    props.sections.flatMap((section) => (section.library ? [section.library] : []));
  return (
    <div class="docs-layout">
      <aside class="docs-sidebar">
        <div class="docs-directory-toolbar">
          <a href={props.home.href} aria-current={current(props.home.href)}>
            {props.home.title}
          </a>
          <button type="button" class="docs-contents-trigger" popovertarget="docs-contents">
            <span class="docs-menu-icon" aria-hidden="true" /> Contents
          </button>
        </div>
        {props.search}
        <nav id="docs-contents" popover="auto" class="docs-directory" aria-label={props.home.title}>
          <div class="docs-sheet-header">
            <strong>{props.home.title}</strong>
            <button
              type="button"
              popovertarget="docs-contents"
              popovertargetaction="hide"
              aria-label="Close contents"
            >
              ×
            </button>
          </div>
          <Show when={libraries().length}>
            <div class="docs-library-jumps">
              <For each={libraries()}>
                {(lib) => (
                  <a href={props.path + '#' + lib.id} aria-label={'Jump to ' + lib.title}>
                    {lib.title}
                  </a>
                )}
              </For>
            </div>
          </Show>
          <For each={props.sections}>
            {(section) => (
              <section class="docs-directory-section" id={section.library?.id}>
                <Show when={section.library}>
                  {(lib) => (
                    <h2>
                      <a href={lib().href} aria-current={current(lib().href)}>
                        {lib().title}
                      </a>
                    </h2>
                  )}
                </Show>
                <For each={section.chapters}>
                  {(chapter) => (
                    <div class="docs-contents-group">
                      <p>{chapter.title}</p>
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
                    </div>
                  )}
                </For>
              </section>
            )}
          </For>
          <Show when={props.index}>
            {(index) => (
              <a class="docs-index" href={index().href} aria-current={current(index().href)}>
                {index().title}
              </a>
            )}
          </Show>
        </nav>
      </aside>
      <main>
        {props.path === '/docs/fluid-kit' || props.path.startsWith('/docs/fluid-kit/') ? (
          <FluidKitSettingsScope>{props.children}</FluidKitSettingsScope>
        ) : (
          props.children
        )}
      </main>
    </div>
  );
}
