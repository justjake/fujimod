import { createSignal, For, onSettled, Show } from 'solid-js';
import { SiteFrame } from '../../../ui/SiteFrame';
import { destination, study } from './study';
import './page.css';

const stops = [
  ['camera', 'Camera'],
  ['rec', 'Record'],
  ['review', 'Review'],
  ['settings', 'Settings'],
  ['library', 'Library'],
  ['look7', 'Custom setting'],
  ['diff00', 'Resolve conflicts'],
];

// The exported screenshots are 2x. Reassemble repeated strips at integer
// pixel boundaries before the browser scales the panel to the viewport.
function Capture(props: {
  image: string;
  left: number;
  top: number;
  height: number;
  width: number;
}) {
  const frame = study.images[props.image];
  let canvas: HTMLCanvasElement | undefined;
  onSettled(() => {
    const source = new Image();
    source.onload = () => {
      const context = canvas?.getContext('2d');
      if (!context) return;
      const strip = source.naturalHeight / frame.count;
      for (const [i, row] of frame.rows.entries()) {
        context.drawImage(
          source,
          props.left * 2,
          row * strip,
          props.width * 2,
          92,
          0,
          i * 92 - props.top * 2,
          props.width * 2,
          92,
        );
      }
    };
    source.src = '/docs/design/app/' + frame.sheet + '.webp';
    return () => {
      source.onload = null;
    };
  });
  return (
    <canvas
      ref={(element) => (canvas = element)}
      width={props.width * 2}
      height={props.height * 2}
    />
  );
}

function Panel(props: { id: number }) {
  const region = study.regions[props.id];
  return (
    <div class="study-panel">
      <For each={region.captures}>
        {(c) => (
          <Capture
            left={c.left}
            image={c.image}
            height={c.height}
            top={c.top}
            width={region.width}
          />
        )}
      </For>
      <For each={region.links}>
        {({ to, label, box: [x, y, w, h] }) => (
          <a
            aria-label={label}
            href={'/docs/design/app/#' + to}
            style={{
              left: (x / region.width) * 100 + '%',
              top: (y / region.height) * 100 + '%',
              width: (w / region.width) * 100 + '%',
              height: (h / region.height) * 100 + '%',
            }}
          />
        )}
      </For>
    </div>
  );
}

function Phone(props: { hash: string }) {
  const { screen, key, menu, end, mode } = destination(props.hash);
  return (
    <div class="study-phone" data-screen={key}>
      {screen.header != null && <Panel id={screen.header} />}
      <div class={end ? 'study-scroll study-end' : 'study-scroll'}>
        <Panel id={screen.body} />
      </div>
      {screen.footer != null && <Panel id={screen.footer} />}
      {menu != null && (
        <div class="study-menu">
          <a href={'/docs/design/app/#' + key} aria-label="Dismiss" />
          <div class={'study-' + mode}>
            <Panel id={menu} />
          </div>
        </div>
      )}
    </div>
  );
}

export default function CompanionDesign() {
  const [hash, setHash] = createSignal('camera');
  onSettled(() => {
    const read = () => setHash(location.hash.slice(1) || 'camera');
    read();
    window.addEventListener('hashchange', read);
    return () => window.removeEventListener('hashchange', read);
  });
  return (
    <SiteFrame class="companion-design">
      <main>
        <div class="study-index">
          <a href="/docs/design/">Design</a>
          <h1>Companion app</h1>
          <p>iPhone prototype with sample photos and cameras.</p>
          <nav aria-label="Prototype screens">
            <For each={stops}>
              {([id, label]) => (
                <a
                  href={'/docs/design/app/#' + id}
                  aria-current={hash() === id ? 'location' : undefined}
                >
                  {label}
                </a>
              )}
            </For>
          </nav>
        </div>
        <Show when={hash()} keyed>
          {(id) => <Phone hash={id} />}
        </Show>
      </main>
    </SiteFrame>
  );
}
