import { For } from 'solid-js';
import { SiteFrame } from '../ui/SiteFrame';
import { DocsLayout } from './DocsLayout';
import { sdkDirectory, sdkHome } from './sdk-directory';
import { cameraIconsRoot } from './sdk-routes';
import './docs-overview.css';
import './camera-icons.css';

const sources = import.meta.glob<string>('../../../../packages/camera-icons/{svg,controls}/*.svg', {
  eager: true,
  query: '?url&no-inline',
  import: 'default',
});

const menu = [
  ['Film simulation', ['film-simulation', 'hide-films', 'film-editor', 'film-icons']],
  ['Camera', ['camera', 'hide-features', 'fujimod', 'dev-tools']],
  ['Tone', ['shadows', 'shadow-hue', 'highlights', 'highlight-hue']],
  ['Shooting', ['snap-focus', 'zone-focus', 'halation', 'pixel-mapping']],
  ['Display and recipes', ['hud-layout', 'recipe-in-exif', 'hidden']],
] as const;

const labels: Record<string, string> = {
  fujimod: 'FujiMod',
  'recipe-in-exif': 'Recipe in EXIF',
  'hud-layout': 'HUD Layout',
  film_raw: 'Film RAW',
  wifi: 'Wi-Fi',
  wifi_1: 'Wi-Fi 1',
  wifi_2: 'Wi-Fi 2',
};

function title(id: string) {
  return (
    labels[id] ??
    id
      .split(/[-_]/)
      .map((word) => word[0].toUpperCase() + word.slice(1))
      .join(' ')
  );
}

function catalog(folder: string) {
  return new Map(
    Object.entries(sources)
      .filter(([path]) => path.includes('/' + folder + '/'))
      .map(([path, url]) => [
        path.slice(path.lastIndexOf('/') + 1).replace(/(?:\.generated)?\.svg$/, ''),
        url,
      ]),
  );
}

const plates = catalog('svg');
const controls = catalog('controls');

function Gallery(props: { names: readonly string[]; files: Map<string, string> }) {
  return (
    <ul class="camera-icon-grid">
      <For each={props.names}>
        {(id) => {
          const src = props.files.get(id);
          if (!src) throw new Error('Missing camera icon ' + id);
          return (
            <li>
              <a href={src} download={id + '.svg'} aria-label={`Download ${title(id)} SVG`}>
                <span class="camera-icon-sample">
                  <img src={src} alt="" />
                </span>
                <span>{title(id)}</span>
                <span class="camera-icon-format" aria-hidden="true">
                  SVG
                </span>
              </a>
            </li>
          );
        }}
      </For>
    </ul>
  );
}

export default function CameraIcons() {
  return (
    <SiteFrame class="sdk-docs">
      <DocsLayout home={sdkHome} sections={sdkDirectory} path={cameraIconsRoot}>
        <article class="docs-landing camera-icons">
          <h1>Camera Icons</h1>
          <p>
            Keep the subject full size and place the action over its lower-right corner. Hide Films
            and Hide Features share a closed eye. Film Editor replaces the eye with a pencil.
          </p>
          <div class="camera-icon-toolbar">
            <div role="group" aria-label="Menu palette">
              <label>
                <input type="radio" name="palette" value="normal" checked />
                Normal
              </label>
              <label>
                <input type="radio" name="palette" value="selected" />
                Selected
              </label>
            </div>
            <div role="group" aria-label="Preview scale">
              <label>
                <input type="radio" name="scale" value="1" />
                1×
              </label>
              <label>
                <input type="radio" name="scale" value="2" checked />
                2×
              </label>
            </div>
          </div>
          <For each={menu}>
            {([name, icons]) => (
              <section>
                <h2>{name}</h2>
                <Gallery names={icons} files={plates} />
              </section>
            )}
          </For>
          <section class="camera-icon-controls">
            <h2>Controls</h2>
            <Gallery names={Array.from(controls.keys()).sort()} files={controls} />
          </section>
          <section class="camera-icon-guidelines">
            <h2>Drawing for the camera</h2>
            <p>
              Menu icons use a 45 × 30 LCD grid for a 40 × 30 overlay cell. Cut the subject out of a
              44 × 30 rounded plate with an even-odd fill. Keep strokes and gaps about two pixels
              wide.
            </p>
            <p>
              Clear the area behind a modifier. Preserve the details that identify the subject, like
              the spindle and perforations on the film canister. Check both palettes at 1×.
            </p>
            <p>
              Draw controls in white on a transparent 24 × 24 grid. Simplify details at this size.
              The film roll keeps two perforations along the top instead of three.
            </p>
          </section>
        </article>
      </DocsLayout>
    </SiteFrame>
  );
}
