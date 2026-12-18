import { getRequestEvent, type JSX } from '@solidjs/web';
import { createSignal, For } from 'solid-js';
import { isDevToolsPath } from '../dev-tools/routes';
import { isManualPath, manualRoot } from '../docs/manual-routes';
import './site-frame.css';

export function SiteFrame(props: {
  class?: string;
  localEmulator?: boolean;
  children: JSX.Element;
}) {
  const path = new URL(getRequestEvent()?.request.url ?? window.location.href).pathname;
  const [expanded, setExpanded] = createSignal(false);
  const primary = [
    { label: 'Cameras', href: '/#camera-table', current: path.startsWith('/bodies/') },
    { label: 'Releases', href: '/releases', current: /^\/releases(?:\/|$)/.test(path) },
    { label: 'Manual', href: manualRoot, current: isManualPath(path) },
    {
      label: 'Emulator',
      get href() {
        return props.localEmulator ? path + '#software' : '/#software';
      },
    },
  ];
  const secondary = [
    { label: 'Safety', href: '/safety', current: /^\/safety\/?$/.test(path) },
    { label: 'Recovery', href: '/recovery/', current: /^\/recovery\/?$/.test(path) },
    {
      label: 'SDK',
      href: '/docs/',
      current: /^\/docs(?:\/?$|\/(?:sdk|fluid-kit)(?:\/|$))/.test(path),
    },
    { label: 'Dev Tools', href: '/dev-tools/', current: isDevToolsPath(path) },
  ];

  return (
    <div class={['shell', props.class]}>
      <header class="site-header">
        <a class="site-brand" href="/">
          <img src="/brand.png" alt="Fujimod" width="110" height="28" />
        </a>
        <nav class="site-nav" aria-label="Pages">
          <For each={primary}>
            {(page) => (
              <a href={page.href} aria-current={page.current ? 'page' : undefined}>
                {page.label}
              </a>
            )}
          </For>
          <button
            class="site-more"
            type="button"
            aria-expanded={expanded() ? 'true' : 'false'}
            aria-controls="site-secondary"
            onClick={() => setExpanded(!expanded())}
          >
            More
          </button>
          <div id="site-secondary">
            <For each={secondary}>
              {(page) => (
                <a href={page.href} aria-current={page.current ? 'page' : undefined}>
                  {page.label}
                </a>
              )}
            </For>
          </div>
        </nav>
        <nav class="site-external" aria-label="Community">
          <a href="https://github.com/openfugaku/openfugaku-tools">GitHub</a>
          <a href="https://discord.gg/jWvFPakw7X">Discord</a>
        </nav>
      </header>
      {props.children}
    </div>
  );
}
