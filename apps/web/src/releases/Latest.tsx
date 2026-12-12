import { SegmentedControl } from '@fujimod/emulator-ui/ui/SegmentedControl';
import { createSignal, For, onSettled, Show } from 'solid-js';
import { bodyPath, bodySlug, latestReleasePath } from '../bodies/routes';
import { ReleaseNotes } from '../cameras/ReleaseNotes';
import { validateCatalog, type Catalog } from '../catalog';
import { releaseCameras } from '../home/sd-boot-v2/plan';
import { SdBootV2Download } from '../home/sd-boot-v2/SdBootV2Download';
import { loadRelease, type LoadedRelease } from '../patch/release';
import { releaseDate } from '../release-data';
import { SiteFrame } from '../ui/SiteFrame';
import '../home/site.css';
import './latest.css';

declare const __FUJIMOD_INITIAL_CATALOG__: Catalog;

function Release(props: { release: LoadedRelease }) {
  const { release } = props;
  const catalog = validateCatalog(__FUJIMOD_INITIAL_CATALOG__).firmwares;
  const cameras = releaseCameras(release.firmwares, catalog, release.sd_card_files ?? []);
  const requested = new URLSearchParams(location.search).get('camera')?.toLowerCase();
  const camera = cameras.find((c) => bodySlug(c.model) === requested);
  const [notes, setNotes] = createSignal(false);
  return (
    <>
      <nav aria-label="Breadcrumb">
        <a href={camera ? bodyPath(camera.model) : '/'}>‹ {camera?.model ?? 'Fujimod'}</a>
        <a href="/releases">All releases ›</a>
      </nav>
      <h1>Fujimod {release.release}</h1>
      <time datetime={release.published_at}>
        {releaseDate.format(new Date(release.published_at))}
      </time>
      <Show when={release.notesText}>
        <SegmentedControl
          label="Release"
          options={[
            { value: false, label: 'Installation' },
            { value: true, label: 'Release notes' },
          ]}
          value={notes()}
          onSelect={setNotes}
        />
      </Show>
      <div hidden={notes()}>
        <Show
          when={camera}
          fallback={
            <section class="release-picker">
              <h2>{requested ? 'This camera isn’t in this release.' : 'Choose your camera'}</h2>
              <For each={cameras} fallback={<p>No SD card downloads available.</p>}>
                {(c) => <a href={latestReleasePath(c.model)}>{c.model} ›</a>}
              </For>
            </section>
          }
        >
          {(selected) => (
            <SdBootV2Download initialModel={selected().model} release={release} catalog={catalog} />
          )}
        </Show>
      </div>
      <Show when={notes() && release.notesText}>
        {(text) => (
          <article class="home-release-notes">
            <ReleaseNotes title={'Fujimod ' + release.release} text={text()} />
          </article>
        )}
      </Show>
    </>
  );
}

export default function LatestRelease() {
  const [release, setRelease] = createSignal<LoadedRelease>();
  const [status, setStatus] = createSignal('Loading release…');
  onSettled(() => {
    void loadRelease(document.baseURI)
      .then((current) => {
        if (current) setRelease(current);
        else setStatus('No release is available yet.');
      })
      .catch(() => setStatus('Couldn’t load the latest release. Try reloading this page.'));
  });
  return (
    <SiteFrame>
      <main class="latest-release">
        <Show
          when={release()}
          fallback={
            <p role="status">
              {status()} <a href="/releases">All releases ›</a>
            </p>
          }
        >
          {(current) => <Release release={current()} />}
        </Show>
      </main>
    </SiteFrame>
  );
}
