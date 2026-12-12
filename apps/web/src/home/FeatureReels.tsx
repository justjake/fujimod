import { Show, createSignal, onSettled } from 'solid-js';
import type { JSX } from '@solidjs/web';
import { ManualFeatureLink as Link } from '../ui/ManualFeatureLink';
import { ExposureDialDrawing } from '@fujimod/emulator-ui/ui/control-drawings';
import { player } from './reel-player';
import type { Group } from './reel-direction';

const titles = {
  shooting: 'Shooting tools',
  looks: 'Image looks + recipes',
  controls: 'Controls + system',
};

export function FeatureReels(props: { recipeCount: number }) {
  const [active, select] = createSignal<Group>('shooting');
  const [playing, playback] = createSignal(false);
  const [title, caption] = createSignal('65:24 panorama');
  let footage!: HTMLVideoElement, progress!: HTMLSpanElement, dial!: HTMLSpanElement;
  let reels: ReturnType<typeof player>;
  onSettled(() => {
    reels = player(footage, progress, dial, select, playback, caption);
    return () => reels.dispose();
  });
  function Reel(item: { id: Group; children: JSX.Element }) {
    return (
      <figure id={`reel-${item.id}`} class="home-reel">
        <figcaption>
          <h2>
            <button
              type="button"
              aria-pressed={active() === item.id ? 'true' : 'false'}
              onClick={() => reels.choose(item.id)}
            >
              <svg
                viewBox="0 0 24 24"
                width="22"
                height="22"
                fill="none"
                stroke="currentColor"
                stroke-width="1.7"
                aria-hidden="true"
              >
                <circle cx="12" cy="12" r="10" />
                <path d="M10 8v8l6-4Z" stroke="none" fill="currentColor" />
              </svg>
              {titles[item.id]}
            </button>
          </h2>
          <p>{item.children}</p>
        </figcaption>
      </figure>
    );
  }
  return (
    <section class="home-reels" aria-label="Features">
      <div class="reel-player">
        <div class="reel-frame">
          <video
            ref={(el) => {
              footage = el;
            }}
            aria-label={titles[active()] + ' walkthrough reel'}
            muted
            playsinline
            preload="metadata"
          />
          <span
            class="reel-dial"
            hidden
            aria-hidden="true"
            ref={(el) => {
              dial = el;
            }}
          >
            <ExposureDialDrawing />
          </span>
        </div>
        <div class="reel-transport">
          <button
            type="button"
            aria-label={playing() ? 'Pause reel' : 'Play reel'}
            onClick={() => reels.toggle()}
          >
            <svg width="18" height="18" viewBox="0 0 18 18" fill="currentColor" aria-hidden="true">
              <path d={playing() ? 'M3 2h4v14H3zm8 0h4v14h-4z' : 'M4 2v14l12-7z'} />
            </svg>
          </button>
          <div class="reel-timeline">
            <span
              ref={(el) => {
                progress = el;
              }}
            />
          </div>
          <strong>{title()}</strong>
          <button type="button" aria-label="Replay reel" onClick={() => reels.choose(active())}>
            <svg
              width="20"
              height="20"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              stroke-width="2"
              aria-hidden="true"
            >
              <path d="M4 4v6h6M4 10a8.5 8.5 0 1 1 1 7" />
            </svg>
          </button>
        </div>
      </div>
      <div class="reel-groups">
        <Reel id="shooting">
          Frame a panorama with{' '}
          <Link page="shape-aspect" row="ASPECT RATIO">
            ASPECT RATIO
          </Link>
          , meter for the brightest part of the scene with{' '}
          <Link page="metering" row="PHOTOMETRY" choice="HIGHLIGHT">
            HIGHLIGHT METERING
          </Link>
          , and crop in with the{' '}
          <Link page="the-digital-teleconverter" row="DIGITAL TELE-CONV.">
            DIGITAL TELECONVERTER
          </Link>{' '}
          in{' '}
          <Link page="image-size-and-image-quality" row="IMAGE QUALITY" choice="FINE+RAW">
            FINE+RAW
          </Link>
          .
        </Reel>
        <Reel id="looks">
          Pick from <Show when={props.recipeCount}>{props.recipeCount} </Show>
          <Link page="edit-save-custom-setting" row="LIBRARY">
            RECIPES
          </Link>{' '}
          by name and add a glow around highlights with{' '}
          <Link page="film-effects" row="HALATION">
            HALATION
          </Link>
          .
        </Reel>
        <Reel id="controls">
          Assign aspect ratio to the{' '}
          <Link page="button-dial-setting" row="EV DIAL">
            EV DIAL
          </Link>{' '}
          or{' '}
          <Link page="check-for-updates" row="CHECK FOR UPDATES">
            CHECK FOR UPDATES
          </Link>{' '}
          over Wi‑Fi.
        </Reel>
      </div>
    </section>
  );
}
