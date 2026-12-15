import { downloadableModels } from '../bodies/availability';
import { Show, onSettled, createMemo } from 'solid-js';
import { CameraSession } from './CameraSession';
import { ReleasePersonalNote } from '../ui/ReleasePersonalNote';
import { CameraTable } from '../ui/cameras';
import { cameraProgress } from '../ui/catalog-progress';
import generations from '../../devices/generations.generated.json';
import releaseBodies from '../../devices/release-bodies.generated.json';
import { ReleaseNotes } from '../cameras/ReleaseNotes';
import { loadLiveReleases, releaseData, releaseDate } from '../release-data';
import { manualMenus } from '../docs/manual-routes';
import { FeatureReels } from './FeatureReels';
import { SdBootV2Download } from './sd-boot-v2/SdBootV2Download';
import { recipeCatalog } from './sd-boot-v2/plan';

/** Firmware IDs of the bodies the next release ships; the camera table outlines them. */
const nextRelease: ReadonlySet<string> = new Set(releaseBodies);

export default function Home() {
  onSettled(() => {
    void loadLiveReleases();
  });
  return (
    <CameraSession>
      {(state, emulator) => {
        const downloads = createMemo(() => downloadableModels(state));
        return (
          <>
            <ReleasePersonalNote />
            <FeatureReels recipeCount={recipeCatalog(state.release?.sd_card_files).length} />
            <section class="home-release">
              <Show when={releaseData().current}>
                {(release) => (
                  <h2 class="home-release-title">
                    Fujimod {release().version}
                    <time datetime={release().publishedAt}>
                      {releaseDate.format(new Date(release().publishedAt))}
                    </time>
                  </h2>
                )}
              </Show>
              <SdBootV2Download release={state.release} catalog={state.catalog.firmwares} />
              <Show when={releaseData().current}>
                {(release) => (
                  <article class="home-release-notes">
                    <p class="home-release-scope">
                      These notes cover changes since the last release.{' '}
                      <a href="/releases">See all releases</a>.{' '}
                      <a href={manualMenus}>See the full features list in the manual</a>.
                    </p>
                    <h3 class="home-release-notes-title">Release Notes</h3>
                    <ReleaseNotes title={`Fujimod ${release().version}`} text={release().notes} />
                  </article>
                )}
              </Show>
            </section>
            {emulator}
            <CameraTable
              downloadable={downloads()}
              allBodies
              columns={generations}
              progress={cameraProgress}
              nextRelease={nextRelease}
            />
          </>
        );
      }}
    </CameraSession>
  );
}
