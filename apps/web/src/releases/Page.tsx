import { createMemo, createSignal, For, onSettled, Show } from 'solid-js';
import { requestedBodies, releaseForBodies, setReleaseBodies } from '../bodies/routes';
import { ReleaseNotes } from '../cameras/ReleaseNotes';
import { validateCatalog, type Catalog } from '../catalog';
import { conflicting, releaseCameras, type CardCamera } from '../home/sd-boot-v2/plan';
import { SdBootV2Download } from '../home/sd-boot-v2/SdBootV2Download';
import { loadRelease, loadReleaseFiles, type ReleaseFiles } from '../patch/release';
import { loadLiveReleases, releaseHistory, releaseDate } from '../release-data';
import type { SiteRelease } from '../site-releases';
import { Breadcrumb } from '../ui/Breadcrumb';
import { SiteFrame } from '../ui/SiteFrame';
import '../home/site.css';
import './release.css';

declare const __FUJIMOD_INITIAL_CATALOG__: Catalog;
const catalog = validateCatalog(__FUJIMOD_INITIAL_CATALOG__).firmwares;

function Installation(props: {
  tag: string;
  files: ReleaseFiles;
  cameras: readonly CardCamera[];
  onChange: (models: readonly string[]) => void;
}) {
  const selected = requestedBodies(
    new URLSearchParams(location.search),
    props.cameras.map((c) => c.model),
  );
  const chosen = props.cameras.filter((c) => selected?.includes(c.model));
  const conflict = conflicting(chosen, chosen, props.files.sd_card_files ?? []).size > 0;
  onSettled(() => {
    if (location.hash === '#installation')
      document.getElementById('installation')?.scrollIntoView();
  });
  return (
    <section id="installation" aria-labelledby="installation-title">
      <h2 id="installation-title">Download &amp; install</h2>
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
            <For each={props.cameras}>
              {(c) => (
                <a href={releaseForBodies(props.tag, [c.model]) + '#installation'}>{c.model} ›</a>
              )}
            </For>
          </section>
        }
      >
        {(models) => (
          <SdBootV2Download
            selection={{ models, onChange: props.onChange }}
            release={props.files}
            catalog={catalog}
          />
        )}
      </Show>
    </section>
  );
}

export default function ReleasePage(props: { tag: string }) {
  const { tag } = props;
  const [latest, setLatest] = createSignal<SiteRelease>();
  const archived = () => releaseHistory().find((r) => r.version === tag);
  const entry = () => (tag === 'latest' ? latest() : archived());
  const [status, setStatus] = createSignal('Loading release…');
  const [files, setFiles] = createSignal<ReleaseFiles>();
  const install = createMemo(() => {
    const release = files();
    if (!release) return;
    const cameras = releaseCameras(release.firmwares, catalog, release.sd_card_files ?? []);
    return cameras.length ? { release, cameras } : undefined;
  });
  const [installHref, setInstallHref] = createSignal('');
  function updateSelection(models: readonly string[]) {
    const url = new URL(location.href);
    setReleaseBodies(url.searchParams, models);
    setInstallHref(url.pathname + url.search + '#installation');
    if (url.href !== location.href) history.replaceState(history.state, '', url);
  }
  async function load() {
    setInstallHref(location.pathname + location.search + '#installation');
    if (tag === 'latest') {
      const current = await loadRelease(document.baseURI);
      if (!current) return setStatus('No release is available yet.');
      if (!current.notesText?.trim()) await loadLiveReleases();
      const notes =
        current.notesText?.trim() ||
        releaseHistory().find((r) => r.version === current.tag)?.notes ||
        '';
      setLatest({ version: current.tag, publishedAt: current.published_at, notes });
      setFiles(current);
    } else {
      // Notes are available independently of older, incompatible or missing SD card files.
      await loadLiveReleases();
      if (!archived()) return setStatus('Release not found.');
      setFiles(await loadReleaseFiles(document.baseURI, tag));
    }
  }
  onSettled(() => {
    void load().catch(() => setStatus('Couldn’t load the release files.'));
  });
  return (
    <SiteFrame>
      <main class="release-page">
        <Show
          when={entry()}
          fallback={
            <p role="status">
              {status()} <a href="/releases">All releases ›</a>
            </p>
          }
        >
          {(info) => (
            <>
              <Breadcrumb
                parent={{ href: '/releases', label: 'Releases' }}
                current={info().version}
              />
              <div class="release-heading">
                <div>
                  <h1>Fujimod {info().version}</h1>
                  <time datetime={info().publishedAt}>
                    {releaseDate.format(new Date(info().publishedAt))}
                  </time>
                </div>
                <Show when={install()}>
                  <a href={installHref()}>Download &amp; install ↓</a>
                </Show>
              </div>
              <article class="home-release-notes">
                <h2>Release notes</h2>
                <ReleaseNotes title={'Fujimod ' + info().version} text={info().notes} />
              </article>
              <Show keyed when={install()}>
                {(data) => (
                  <Installation
                    tag={tag}
                    files={data.release}
                    cameras={data.cameras}
                    onChange={updateSelection}
                  />
                )}
              </Show>
            </>
          )}
        </Show>
      </main>
    </SiteFrame>
  );
}
