/* A Picture's facts over the photo: what it is at the top left, the marks
   and the file at the top right, the exposure at the bottom left and the
   look at the bottom right. The theme's table decides how they stay legible:
   a shadow, or a plate behind each. */
import { For, Show } from 'solid-js';

import { PhotoMark, Stars } from './pieces';
import type { Picture } from './terms';

function GroupGlyph() {
  return (
    <svg
      width="20"
      height="20"
      viewBox="0 0 20 20"
      fill="none"
      stroke="currentColor"
      stroke-width="1.7"
      aria-hidden="true"
    >
      <rect x="2" y="6" width="12" height="11" rx="1" />
      <path d="M5 3.5h11.5v11" />
    </svg>
  );
}

function LockGlyph() {
  return (
    <svg
      width="18"
      height="18"
      viewBox="0 0 20 20"
      fill="none"
      stroke="currentColor"
      stroke-width="1.8"
      role="img"
      aria-label="Protected"
    >
      <rect x="4" y="9" width="12" height="9" rx="1" />
      <path d="M7 9V6a3 3 0 0 1 6 0v3" />
    </svg>
  );
}

export function PictureView(props: { picture: Picture }) {
  const p = () => props.picture;
  return (
    <div class="k-picture" data-testid="picture">
      <div class="k-picture-top">
        <div class="k-picture-what">
          <div class="k-picture-line">
            <span class="k-over k-picture-title">{p().title}</span>
            <Show when={p().belongs}>
              {(belongs) => (
                <span class="k-badge" data-part="belongs">
                  <Show when={belongs().group}>
                    <GroupGlyph />
                  </Show>
                  {belongs().text}
                </span>
              )}
            </Show>
          </div>
          <Show when={p().when}>
            <span class="k-over k-picture-when">{p().when}</span>
          </Show>
        </div>
        <div class="k-picture-line k-picture-marks">
          <Show when={p().rating}>
            {(rating) => (
              <span class="k-over">
                <Stars count={rating()} max={5} />
              </span>
            )}
          </Show>
          <Show when={p().protected}>
            <span class="k-over">
              <LockGlyph />
            </span>
          </Show>
          <PhotoMark mark={p().mark ?? null} />
          <span class="k-over k-picture-file">{p().file}</span>
        </div>
      </div>
      <div class="k-picture-bottom">
        <div class="k-picture-line">
          <For each={p().exposure ?? []}>
            {(fact) => <span class="k-over k-picture-exposure">{fact}</span>}
          </For>
        </div>
        <Show when={p().look}>
          {(look) => (
            <div class="k-picture-line">
              <Show when={look().slot}>
                <span class="k-badge">{look().slot}</span>
              </Show>
              <span class="k-over k-picture-look">{look().recipe}</span>
              <span class="k-over k-picture-size">{look().size}</span>
            </div>
          )}
        </Show>
      </div>
    </div>
  );
}
