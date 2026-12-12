import { For } from 'solid-js';
import { SiteFrame } from '../ui/SiteFrame';
import { DocsLayout } from './DocsLayout';
import { sdkDirectory, sdkHome } from './sdk-directory';
import { cameraIconsRoot } from './sdk-routes';
import './docs-overview.css';
import './camera-icons.css';

const sources = import.meta.glob<string>('../../../../packages/camera-icons/svg/*.svg', {
  eager: true,
  query: '?url&no-inline',
  import: 'default',
});

const gallery = [
  {
    title: 'Visibility',
    icons: [
      ['film-simulation', 'Film Simulation'],
      ['hidden', 'Hidden'],
      ['hide-films', 'Hide Films'],
      ['hide-features', 'Hide Features'],
    ],
  },
  {
    title: 'Camera and tools',
    icons: [
      ['fujimod', 'FujiMod'],
      ['dev-tools', 'Dev Tools'],
      ['film-editor', 'Film Editor'],
      ['film-icons', 'Film Icons'],
      ['recipe-in-exif', 'Recipe in EXIF'],
      ['hud-layout', 'HUD Layout'],
      ['pixel-mapping', 'Pixel Mapping'],
    ],
  },
  {
    title: 'Shooting',
    icons: [
      ['snap-focus', 'Snap Focus'],
      ['zone-focus', 'Zone Focus'],
      ['halation', 'Halation'],
    ],
  },
];

const icons = Object.fromEntries(
  Object.entries(sources).map(([path, url]) => [
    path.slice(path.lastIndexOf('/') + 1).replace(/(?:\.generated)?\.svg$/, ''),
    url,
  ]),
);

export default function CameraIcons() {
  return (
    <SiteFrame class="sdk-docs">
      <DocsLayout home={sdkHome} sections={sdkDirectory} path={cameraIconsRoot}>
        <article class="docs-landing camera-icons">
          <h1>Camera Icons</h1>
          <p>Download SVGs for camera menus and see how they read in both menu palettes.</p>
          <For each={gallery}>
            {(group) => (
              <section>
                <h2>{group.title}</h2>
                <ul class="camera-icon-grid">
                  <For each={group.icons}>
                    {([id, title]) => (
                      <li>
                        <a
                          href={icons[id]}
                          download={id + '.svg'}
                          aria-label={`Download ${title} SVG`}
                        >
                          <span class="camera-icon-palettes" aria-hidden="true">
                            <img src={icons[id]} alt="" width="45" height="30" />
                            <img src={icons[id]} alt="" width="45" height="30" />
                          </span>
                          <span>{title}</span>
                          <span class="camera-icon-format" aria-hidden="true">
                            SVG
                          </span>
                        </a>
                      </li>
                    )}
                  </For>
                </ul>
              </section>
            )}
          </For>
          <section class="camera-icon-guidelines">
            <h2>Drawing for the camera</h2>
            <p>
              Use a 45 × 30 LCD grid for a 40 × 30 overlay cell. Draw a 44 × 30 rounded plate and
              cut the subject out with an even-odd fill. Leave about two pixels for strokes and
              gaps. Check every icon at camera size in both palettes.
            </p>
            <p>
              Choose a photographic subject and keep its silhouette consistent across menus. The
              film canister denotes film simulation, the pencil denotes editing, and the closed eye
              denotes hiding. For a compound icon, put the subject on the left and the action on the
              right.
            </p>
          </section>
        </article>
      </DocsLayout>
    </SiteFrame>
  );
}
