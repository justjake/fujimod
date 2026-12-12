import { For, onSettled, Show } from 'solid-js';
import { releasePath } from '../patch/releases';
import { loadLiveReleases, releaseHistory, releaseDate } from '../release-data';
import { Breadcrumb } from '../ui/Breadcrumb';
import { SiteFrame } from '../ui/SiteFrame';
import './releases.css';

export default function Releases() {
  onSettled(() => void loadLiveReleases());
  return (
    <SiteFrame>
      <main class="releases-page">
        <Breadcrumb current="Releases" />
        <h1>Releases</h1>
        <ol>
          <For each={releaseHistory()} fallback={<li>No releases yet.</li>}>
            {(entry, index) => (
              <li>
                <a href={releasePath(entry.version)}>
                  <strong>Fujimod {entry.version}</strong>
                  <Show when={index() === 0}>
                    <span>Latest</span>
                  </Show>
                  <time datetime={entry.publishedAt}>
                    {releaseDate.format(new Date(entry.publishedAt))}
                  </time>
                </a>
              </li>
            )}
          </For>
        </ol>
      </main>
    </SiteFrame>
  );
}
