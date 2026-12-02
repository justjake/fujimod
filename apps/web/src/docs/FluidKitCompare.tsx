import { For, Show, createMemo, createSignal, onSettled } from 'solid-js';
import { getRequestEvent } from '@solidjs/web';
import { SiteFrame } from '../ui/SiteFrame';
import { DocsLayout } from './DocsLayout';
import FocalUIPreview, { FocalPreviewFrame } from './FocalUIPreview';
import { FluidKitIssueReport } from './FluidKitIssueReport';
import { FluidKitPlaygroundActions } from './FluidKitPlaygroundActions';
import { Markdown } from './Markdown';
import { ComponentReference } from './ComponentReference';
import { componentHref, isFluidKit } from './sdk-routes';
import { focalComponents } from './sdk-data';
import {
  fluidKitPageAt,
  fluidKitPagePath,
  fluidKitPages,
  fluidKitPlayground,
  fluidKitRoot,
  fluidKitUpstream,
} from './fluid-kit-pages';
import { CASES, PACKAGES } from './fluid-kit-cases';
import './docs.css';

const libraryReferences = focalComponents.filter(isFluidKit);
const apiLinks = libraryReferences.map((entry) => ({ title: entry.title, href: componentHref(entry) }));
const PLAYGROUND_SPEED_KEY = 'fluid-kit-playground-speed';
const PLAYGROUND_BACKDROP_KEY = 'fluid-kit-playground-backdrop';
type PlaygroundBackdrop = 'aurora' | 'stripes' | 'photo' | 'plain';
type PlaygroundTheme = 'light' | 'dark';
const PLAYGROUND_SPEEDS = [
  { label: 'Real time', value: 1 },
  { label: 'Slow', value: 0.25 },
  { label: 'Slower', value: 0.1 },
] as const;
const PLAYGROUND_BACKDROPS = [
  { label: 'Aurora', value: 'aurora' },
  { label: 'Stripes', value: 'stripes' },
  { label: 'Photo', value: 'photo' },
  { label: 'Plain', value: 'plain' },
] as const;
const playgroundLink = { title: 'Playground', href: fluidKitPlayground };
const componentLinks = fluidKitPages.map((page) => ({
  title: page.title,
  href: fluidKitPagePath(page.slug),
}));
const chapters = [
  { title: 'Examples', pages: [playgroundLink] },
  { title: 'Guides', pages: componentLinks },
  ...(apiLinks.length ? [{ title: 'C API', pages: apiLinks }] : []),
];

const previewsByCase = new Map(
  fluidKitPages.flatMap((page) =>
    page.sections.flatMap((section) =>
      (section.examples ?? []).flatMap((example) =>
        example.caseId
          ? [
              [
                example.caseId,
                {
                  ...example,
                  preview: example.playgroundPreview ?? example.preview,
                  guide: fluidKitPagePath(page.slug),
                },
              ] as const,
            ]
          : [],
      ),
    ),
  ),
);

function previewFor(component: string, slug: string) {
  return focalComponents
    .find((entry) => entry.slug === component)
    ?.previews.find((preview) => preview.slug === slug);
}

function readPlaygroundSpeed(): 1 | 0.25 | 0.1 {
  try {
    const value = window.localStorage.getItem(PLAYGROUND_SPEED_KEY);
    if (value === '0.25') return 0.25;
    if (value === '0.1') return 0.1;
  } catch {
    // Storage may be disabled by browser privacy settings.
  }
  return 1;
}

function readPlaygroundBackdrop(): PlaygroundBackdrop {
  try {
    const value = window.localStorage.getItem(PLAYGROUND_BACKDROP_KEY);
    if (value === 'stripes' || value === 'photo' || value === 'plain') return value;
  } catch {
    // Storage may be disabled by browser privacy settings.
  }
  return 'aurora';
}

function readPlaygroundTheme(): PlaygroundTheme {
  const theme = document.documentElement.dataset.theme;
  if (theme === 'light' || theme === 'dark') return theme;
  return typeof window.matchMedia === 'function' &&
    window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
}

function ComponentDocs(props: { page: (typeof fluidKitPages)[number] }) {
  const original = () => fluidKitUpstream + '/' + props.page.slug + '/';
  const sections = (): typeof props.page.sections =>
    props.page.sections.some((section) => section.id === 'api')
      ? props.page.sections
      : [...props.page.sections, { id: 'api', title: 'API reference' }];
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
      <Show when={props.page.intro}>
        {(intro) => (
          <div class="fluid-kit-upstream-intro">
            <p>
              <strong>Upstream Fluid Kit</strong>
            </p>
            <Markdown text={intro()} />
          </div>
        )}
      </Show>
      <nav class="fluid-kit-jumps" aria-label="On this page">
        <For each={sections()}>
          {(section) => (
            <a href={fluidKitPagePath(props.page.slug) + '#' + section.id}>{section.title}</a>
          )}
        </For>
      </nav>
      <For each={sections()}>
        {(section) => (
          <section class="fluid-kit-section" id={section.id}>
            <h2>{section.title}</h2>
            <Show when={section.upstreamContent}>
              {(content) => (
                <div class="fluid-kit-upstream-copy">
                  <p>
                    <strong>Upstream Fluid Kit</strong>
                  </p>
                  <Markdown text={content()} />
                </div>
              )}
            </Show>
            <Show when={section.content}>
              {(content) => (
                <div class="fluid-kit-focal-copy">
                  <p>
                    <strong>Focal port</strong>
                  </p>
                  <Markdown text={content()} />
                </div>
              )}
            </Show>
            <For each={section.examples}>
              {(example) => {
                const preview = previewFor(example.component, example.preview);
                return (
                  <Show when={preview}>
                    {(found) => (
                      <div
                        class={section.tiles ? 'fluid-kit-tile' : 'fluid-kit-example'}
                        id={example.caseId ?? example.preview}
                      >
                        <Show
                          when={section.tiles}
                          fallback={
                            <>
                              <FocalUIPreview preview={found()} title={example.title} sourceTabs={example.sourceTabs} />
                              <Show when={example.caseId}>
                                {(caseId) => (
                                  <a href={fluidKitUpstream + '/playground/#' + caseId()}>
                                    Try the upstream example
                                  </a>
                                )}
                              </Show>
                            </>
                          }
                        >
                          <div>
                            <h3>
                              <code>{example.title}</code>
                            </h3>
                            <p>{found().description}</p>
                          </div>
                          <FocalPreviewFrame preview={found()} title={example.title} />
                        </Show>
                      </div>
                    )}
                  </Show>
                );
              }}
            </For>
            <Show when={section.id === 'api'}>
              <ul>
                <For each={props.page.api}>
                  {(item) => (
                    <Show
                      when={focalComponents.find((component) => component.slug === item.component)}
                    >
                      {(entry) => <li><a href={componentHref(entry()) + '#api'}>{item.name}</a></li>}
                    </Show>
                  )}
                </For>
              </ul>
            </Show>
          </section>
        )}
      </For>
    </article>
  );
}

function Playground() {
  const [selected, setSelected] = createSignal(CASES[0].id);
  const [speed, setSpeed] = createSignal<1 | 0.25 | 0.1>(1);
  const [backdrop, setBackdrop] = createSignal<PlaygroundBackdrop>('aurora');
  const [theme, setTheme] = createSignal<PlaygroundTheme>('light');
  const [query, setQuery] = createSignal('');
  const [revision, reset] = createSignal(1);
  const current = createMemo(() => CASES.find((item) => item.id === selected()) ?? CASES[0]);
  const example = createMemo(() => previewsByCase.get(current().id));
  let frame: HTMLIFrameElement | undefined;
  let exampleControls: HTMLDivElement | undefined;
  const groups = createMemo(() => {
    const search = query().trim().toLowerCase();
    return PACKAGES.map(([pkg, title]) => ({
      title,
      cases: CASES.filter(
        (c) =>
          c.pkg === pkg && [title, c.title, ...c.tags].join(' ').toLowerCase().includes(search),
      ),
    })).filter((group) => group.cases.length);
  });
  let picker!: HTMLDetailsElement;
  onSettled(() => {
    const readHash = () => setSelected(window.location.hash.slice(1));
    setSpeed(readPlaygroundSpeed());
    setBackdrop(readPlaygroundBackdrop());
    const updateTheme = () => setTheme(readPlaygroundTheme());
    updateTheme();
    const themeObserver = new MutationObserver(updateTheme);
    themeObserver.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ['data-theme'],
    });
    const narrow = window.matchMedia('(max-width: 860px)');
    const resize = () => {
      picker.open = !narrow.matches;
    };
    readHash();
    resize();
    const colorScheme = typeof window.matchMedia === 'function'
      ? window.matchMedia('(prefers-color-scheme: dark)')
      : undefined;
    window.addEventListener('hashchange', readHash);
    narrow.addEventListener('change', resize);
    colorScheme?.addEventListener('change', updateTheme);
    return () => {
      window.removeEventListener('hashchange', readHash);
      narrow.removeEventListener('change', resize);
      colorScheme?.removeEventListener('change', updateTheme);
      themeObserver.disconnect();
    };
  });
  return (
    <article class="sdk-component fluid-kit-playground">
      <nav class="sdk-mobile-nav sdk-breadcrumbs" aria-label="Fluid Kit location">
        <a href={fluidKitRoot}>Fluid Kit</a>
      </nav>
      <header class="sdk-component-header">
        <h1>Playground</h1>
      </header>
      <div class="fluid-kit-workspace">
        <details
          class="fluid-kit-case-picker"
          open
          ref={(el) => {
            picker = el;
          }}
        >
          <summary>
            Case <strong>{current().title}</strong>
          </summary>
          <input
            type="search"
            aria-label="Search cases"
            placeholder="Search cases"
            value={query()}
            onInput={(event) => setQuery(event.currentTarget.value)}
          />
          <nav aria-label="Cases">
            <For each={groups()} fallback={<p>No case matches.</p>}>
              {(group) => (
                <div>
                  <strong>{group.title}</strong>
                  <For each={group.cases}>
                    {(c) => (
                      <a
                        href={fluidKitPlayground + '#' + c.id}
                        aria-current={current().id === c.id ? 'true' : undefined}
                        onClick={() => {
                          if (window.matchMedia('(max-width: 860px)').matches) picker.open = false;
                        }}
                      >
                        {c.title}
                      </a>
                    )}
                  </For>
                </div>
              )}
            </For>
          </nav>
        </details>
        <Show when={example()} keyed>
          {(item) => (
            <section class="fluid-kit-example" id={item.caseId}>
              <h2>{current().title}</h2>
              <p class="fluid-kit-case-tags">
                {[PACKAGES.find(([pkg]) => pkg === current().pkg)?.[1], ...current().tags].join(
                  ' · ',
                )}
              </p>
              <p>{current().expect}</p>
              <div
                class="fluid-kit-example-controls"
                ref={(element) => {
                  exampleControls = element;
                }}
              >
                <div class="fluid-kit-speed" role="group" aria-label="Speed">
                  <For each={PLAYGROUND_SPEEDS}>
                    {(option) => (
                      <button
                        type="button"
                        aria-pressed={speed() === option.value ? 'true' : 'false'}
                        onClick={() => {
                          setSpeed(option.value);
                          try {
                            window.localStorage.setItem(
                              PLAYGROUND_SPEED_KEY,
                              String(option.value),
                            );
                          } catch {
                            // The selected speed still applies for this page visit.
                          }
                        }}
                      >
                        {option.label}
                      </button>
                    )}
                  </For>
                </div>
                <div class="fluid-kit-backdrop" role="group" aria-label="Backdrop">
                  <For each={PLAYGROUND_BACKDROPS}>
                    {(option) => (
                      <button
                        type="button"
                        aria-pressed={backdrop() === option.value ? 'true' : 'false'}
                        onClick={() => {
                          setBackdrop(option.value);
                          try {
                            window.localStorage.setItem(PLAYGROUND_BACKDROP_KEY, option.value);
                          } catch {
                            // The selected backdrop still applies for this page visit.
                          }
                        }}
                      >
                        {option.label}
                      </button>
                    )}
                  </For>
                </div>
                <Show when={revision()} keyed>
                  {(_revision) => (
                    <FluidKitPlaygroundActions
                      caseId={current().id}
                      steps={current().steps}
                      speed={speed()}
                      allowedActionIds={previewFor(item.component, item.preview)?.actions ?? []}
                      frame={() => frame}
                    />
                  )}
                </Show>
                <button class="fluid-kit-reset" type="button" onClick={() => reset((n) => n + 1)}>
                  Reset
                </button>
                <FluidKitIssueReport
                  caseMeta={current()}
                  packageTitle={
                    PACKAGES.find(([pkg]) => pkg === current().pkg)?.[1] ?? current().pkg
                  }
                  component={item.component}
                  preview={previewFor(item.component, item.preview)}
                  speed={speed()}
                  nextStep={() =>
                    exampleControls
                      ?.querySelector<HTMLButtonElement>('button[aria-label^="Step:"]')
                      ?.textContent?.trim()
                  }
                  frame={() => exampleControls?.parentElement?.querySelector('iframe') ?? undefined}
                />
              </div>
              <Show
                when={previewFor(item.component, item.preview)}
                fallback={<p>Preview unavailable.</p>}
              >
                {(preview) => (
                  <Show when={revision()} keyed>
                    {(_revision) => (
                      <FocalUIPreview
                        preview={preview()}
                        title={current().title}
                        speed={speed()}
                        backdrop={backdrop()}
                        theme={theme()}
                        onFrame={(element) => {
                          frame = element;
                        }}
                      />
                    )}
                  </Show>
                )}
              </Show>
              <nav class="fluid-kit-jumps" aria-label="Example references">
                <a href={item.guide + '#' + item.caseId}>Component guide</a>
                <a href={fluidKitUpstream + '/playground/#' + item.caseId}>Upstream example</a>
              </nav>
            </section>
          )}
        </Show>
      </div>
    </article>
  );
}

function Index() {
  return (
    <article class="sdk-index fluid-kit-index">
      <h1>Fluid Kit</h1>
      <p>Glass, gesture, and motion components for FocalUI. Add <code>focal/fluid-kit</code> to the libraries your mod uses.</p>
      <h2>Guides and examples</h2>
      <ul>
        <For each={[playgroundLink, ...componentLinks]}>
          {(page) => (
            <li>
              <a href={page.href}>{page.title}</a>
            </li>
          )}
        </For>
      </ul>
      <Show when={apiLinks.length}>
        <h2 id="api">C API</h2>
        <ul><For each={apiLinks}>{(link) => <li><a href={link.href}>{link.title}</a></li>}</For></ul>
      </Show>
    </article>
  );
}

export default function FluidKitCompare() {
  const pathname = new URL(getRequestEvent()?.request.url ?? window.location.href).pathname;
  const path = pathname.endsWith('/') ? pathname : pathname + '/';
  const component = fluidKitPageAt(path);
  const reference = libraryReferences.find((entry) => componentHref(entry) === path);
  return (
    <SiteFrame class="sdk-docs">
      <DocsLayout
        title="Fluid Kit"
        home={{ title: 'Fluid Kit', href: fluidKitRoot }}
        index={{ title: 'Documentation', href: '/docs/' }}
        chapters={chapters}
        path={path}
      >
        <Show when={component} fallback={reference
          ? <ComponentReference component={reference} breadcrumbs={[{ title: 'Fluid Kit', href: fluidKitRoot }, { title: 'C API', href: fluidKitRoot + '#api' }]} />
          : path === fluidKitPlayground ? <Playground /> : <Index />}>
          {(found) => <ComponentDocs page={found()} />}
        </Show>
      </DocsLayout>
    </SiteFrame>
  );
}
