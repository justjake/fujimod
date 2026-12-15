import { For, onSettled, Show } from 'solid-js';
import { releasePath } from '../patch/releases';
import { loadLiveReleases, releaseHistory, releaseDate } from '../release-data';
import { SiteFrame } from '../ui/SiteFrame';
import './releases.css';

export default function Releases() {
  onSettled(() => void loadLiveReleases());
  return (
    <SiteFrame>
      <main class="releases-page">
        <h1>Releases</h1>
        <ol>
          <For each={releaseHistory()} fallback={<li>No releases yet.</li>}>
            {(entry, index) => (
              <li>
                <a href={releasePath(entry.version)}>
                  <span class="release-title">
                    <strong>Fujimod {entry.version}</strong>
                    <Show when={index() === 0}>
                      <span class="release-latest">Latest</span>
                    </Show>
                  </span>
                  <time datetime={entry.publishedAt}>
                    {releaseDate.format(new Date(entry.publishedAt))}
                  </time>
                  <Show when={entry.models?.length}>
                    <span class="release-models">
                      <For each={entry.models}>
                        {(model, i) => (
                          <>
                            {i() ? ', ' : ''}
                            <span>{model}</span>
                          </>
                        )}
                      </For>
                      {entry.version === '0.0.0' && ' (emulator only)'}
                    </span>
                  </Show>
                </a>
              </li>
            )}
          </For>
        </ol>
      </main>
    </SiteFrame>
  );
}
