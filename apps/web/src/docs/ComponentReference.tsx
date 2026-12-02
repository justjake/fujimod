import { For, Show } from 'solid-js';
import { fluidKitPagePath } from './fluid-kit-pages';
import type { FocalApiDeclaration, FocalComponent } from './sdk-data';
import { componentHref } from './sdk-routes';
import FocalUIPreview from './FocalUIPreview';
import { Markdown, highlightC } from './Markdown';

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

export function ComponentReference(props: { component: FocalComponent; breadcrumbs: { title: string; href: string }[] }) {
  const path = () => componentHref(props.component);
  return (
    <article class="sdk-component">
      <nav class="sdk-mobile-nav sdk-breadcrumbs" aria-label="SDK location">
        <For each={props.breadcrumbs}>{(link) => <a href={link.href}>{link.title}</a>}</For>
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
                  <code>{highlightC(declaration.signature)}</code>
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
