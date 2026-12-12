import { SegmentedControl } from '@fujimod/emulator-ui/ui/SegmentedControl';
import { createSignal, For, onSettled, Show } from 'solid-js';
import { requestedBodies, latestReleasePath, setReleaseBodies } from '../bodies/routes';
import { ReleaseNotes } from '../cameras/ReleaseNotes';
import { validateCatalog, type Catalog } from '../catalog';
import { conflicting, releaseCameras } from '../home/sd-boot-v2/plan';
import { SdBootV2Download } from '../home/sd-boot-v2/SdBootV2Download';
import { loadRelease, type LoadedRelease } from '../patch/release';
import { releaseDate } from '../release-data';
import { Breadcrumb } from '../ui/Breadcrumb';
import { SiteFrame } from '../ui/SiteFrame';
import '../home/site.css';
import './latest.css';

declare const __FUJIMOD_INITIAL_CATALOG__: Catalog;

function Release(props: { release: LoadedRelease }) {
  const { release } = props;
  const catalog = validateCatalog(__FUJIMOD_INITIAL_CATALOG__).firmwares;
  const cameras = releaseCameras(release.firmwares, catalog, release.sd_card_files ?? []);
  const selected = requestedBodies(
    new URLSearchParams(location.search),
    cameras.map((c) => c.model),
  );
  const chosen = cameras.filter((c) => selected?.includes(c.model));
  const conflict = conflicting(chosen, chosen, release.sd_card_files ?? []).size > 0;
  function updateSelection(models: readonly string[]) {
    const url = new URL(location.href);
    setReleaseBodies(url.searchParams, models);
    if (url.href !== location.href) history.replaceState(history.state, '', url);
  }
  const [notes, setNotes] = createSignal(false);
  return (
    <>
      <Breadcrumb parent={{ href: '/releases', label: 'Releases' }} current={release.release} />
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
          keyed
          when={selected?.length && !conflict ? selected : undefined}
          fallback={
            <section class="release-picker">
              <h2>
                {conflict
                  ? 'These cameras require separate SD cards.'
                  : !selected
                    ? 'Some requested cameras aren’t in this release.'
                    : 'Choose your camera'}
              </h2>
              <For each={cameras} fallback={<p>No SD card downloads available.</p>}>
                {(c) => <a href={latestReleasePath(c.model)}>{c.model} ›</a>}
              </For>
            </section>
          }
        >
          {(models) => (
            <SdBootV2Download
              selection={{ models, onChange: updateSelection }}
              release={release}
              catalog={catalog}
            />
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
          keyed
          when={release()}
          fallback={
            <p role="status">
              {status()} <a href="/releases">All releases ›</a>
            </p>
          }
        >
          {(current) => <Release release={current} />}
        </Show>
      </main>
    </SiteFrame>
  );
}
