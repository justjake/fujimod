import { onSettled } from 'solid-js';
import { SiteFrame } from '../../../ui/SiteFrame';
import { mountLayers } from './prototype';
import css from './prototype.css?inline';

export default function LayerStudy() {
  let host!: HTMLDivElement;
  onSettled(() => {
    if (host.shadowRoot) return;
    // Keep the camera menu's typography and modal styles local to the study.
    const root = host.attachShadow({ mode: 'open' });
    const style = document.createElement('style');
    style.textContent = css;
    root.append(style);
    mountLayers(root);
  });
  return (
    <SiteFrame class="layer-study">
      <main class="mx-auto max-w-[540px] py-3">
        <a class="mx-4 text-sm underline" href="/docs/design/">
          Design
        </a>
        <h1 hidden>Custom settings layers</h1>
        <div ref={(node) => (host = node)} />
      </main>
    </SiteFrame>
  );
}
