import { For, Show } from 'solid-js';
import { fluidKitPagePath } from './fluid-kit-pages';
import { focalComponents, type FocalApiDeclaration, type FocalComponent } from './sdk-data';
import { componentHref } from './sdk-routes';
import FocalUIPreview, { type FluidKitMaterialSettings } from './FocalUIPreview';
import { Markdown, highlightC } from './Markdown';

const isType = (declaration: FocalApiDeclaration) =>
  declaration.kind === 'struct' || declaration.kind === 'enum' || declaration.kind === 'typedef';
const typePages = new Map<string, string>();
for (const component of focalComponents) {
  for (const declaration of component.declarations.filter(isType)) {
    typePages.set(declaration.name, componentHref(component) + '#' + declaration.name);
  }
}
export const sdkTypeHref = (name: string) => typePages.get(name);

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
                  <span class="sdk-member-type">{highlightC(member.type, sdkTypeHref)}</span>
                </Show>
              </dt>
              <dd>
                <Markdown typeHref={sdkTypeHref} text={member.comment} inline />
              </dd>
            </div>
          )}
        </For>
      </dl>
    </Show>
  );
}

export function ComponentReference(props: {
  component: FocalComponent;
  breadcrumbs: { title: string; href: string }[];
  material?: FluidKitMaterialSettings;
}) {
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
          <Markdown typeHref={sdkTypeHref} text={props.component.summary} />
        </div>
      </Show>
      <Show when={props.component.previews.length}>
        <div id="examples">
          <For each={props.component.previews}>
            {(preview) => <FocalUIPreview preview={preview} material={props.material} />}
          </For>
        </div>
      </Show>
      <Show when={props.component.declarations.length}>
        <section id="api" aria-label="API reference">
          <For each={props.component.declarations}>
            {(declaration) => (
              <section
                class="sdk-declaration"
                id={
                  !isType(declaration) &&
                  sdkTypeHref(declaration.name) === path() + '#' + declaration.name
                    ? declaration.name + '-' + declaration.kind
                    : declaration.name
                }
              >
                <h2>{declaration.name}</h2>
                <pre>
                  <code>{highlightC(declaration.signature, sdkTypeHref)}</code>
                </pre>
                <Show when={declaration.comment}>
                  <Markdown typeHref={sdkTypeHref} text={declaration.comment} />
                </Show>
                <Show when={declaration.kind !== 'struct' || !declaration.signature.includes('{')}>
                  <Members declaration={declaration} />
                </Show>
              </section>
            )}
          </For>
        </section>
      </Show>
    </article>
  );
}
