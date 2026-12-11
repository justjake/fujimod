import { For } from 'solid-js';
import { SiteFrame } from '../../ui/SiteFrame';
import { PlaybackDemo } from './PlaybackDemo';
import '../../home/site.css';

/** Concept art for playback on a large screen, at 2560 by 1440. */
const CONCEPTS = [
  { file: 'library', name: 'Library' },
  { file: 'calendar', name: 'Calendar' },
  { file: 'editor', name: 'Editor' },
];

export default function PlaybackFeature() {
  return (
    <SiteFrame>
      <main class="feature-page playback-page">
        <PlaybackDemo />
        <section class="pb-concepts">
          <h2>Desktop concepts</h2>
          <For each={CONCEPTS}>
            {(c) => (
              <figure>
                <a href={`/features/playback/concepts/${c.file}.webp`}>
                  <img
                    src={`/features/playback/concepts/${c.file}.webp`}
                    alt={c.name}
                    width="2560"
                    height="1440"
                    loading="lazy"
                  />
                </a>
                <figcaption>{c.name}</figcaption>
              </figure>
            )}
          </For>
        </section>
      </main>
    </SiteFrame>
  );
}
