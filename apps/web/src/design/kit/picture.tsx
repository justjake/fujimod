/* A Picture's facts over the photo: what it is at the top left, the marks
   and the file at the top right, the exposure at the bottom left and the
   look at the bottom right. The theme's table decides how they stay legible:
   a shadow, or a plate behind each. */
import { For, Show } from 'solid-js';

import { Badge, GroupGlyph, LockGlyph, PhotoMark, Stars } from './pieces';
import type { Picture } from './terms';

export function PictureView(props: { picture: Picture }) {
  const p = () => props.picture;
  return (
    <div
      class="k-picture"
      data-testid="picture"
      data-tone={p().tone}
      data-tall={p().tall ? '' : undefined}
    >
      <div class="k-picture-top">
        <div class="k-picture-what">
          <div class="k-picture-line">
            <span class="k-over k-picture-title">{p().title}</span>
            <Show when={p().belongs}>
              {(belongs) => (
                <Badge part="belongs">
                  <Show when={belongs().group}>
                    <GroupGlyph />
                  </Show>
                  {belongs().text}
                </Badge>
              )}
            </Show>
            <Show when={p().version}>{(version) => <Badge part="version">{version()}</Badge>}</Show>
            <Show when={p().opens}>
              <span class="k-over k-picture-opens">▲ OPEN</span>
            </Show>
          </div>
          <Show when={p().when}>
            <span class="k-over k-picture-when">{p().when}</span>
          </Show>
        </div>
        <div class="k-picture-line k-picture-marks">
          <Show when={p().rating}>
            {(rating) => (
              <span class="k-over k-picture-stars">
                <Stars count={rating()} max={5} />
              </span>
            )}
          </Show>
          <Show when={p().protected}>
            <span class="k-over k-picture-lock">
              <LockGlyph />
            </span>
          </Show>
          <PhotoMark mark={p().mark ?? null} pop={p().markPop} />
          <span class="k-over k-picture-file">{p().file}</span>
        </div>
      </div>
      <Show when={p().exposure?.length || p().look}>
        <div class="k-picture-bottom">
          <div class="k-picture-line" data-empty={p().exposure?.length ? undefined : ''}>
            <For each={p().exposure ?? []}>
              {(fact) => <span class="k-over k-picture-exposure">{fact}</span>}
            </For>
          </div>
          <Show when={p().look}>
            {(look) => (
              <div class="k-picture-line k-picture-recipe">
                <Show when={look().slot}>
                  <Badge>{look().slot}</Badge>
                </Show>
                <span class="k-over k-picture-look">{look().recipe}</span>
                <span class="k-over k-picture-size">{look().size}</span>
              </div>
            )}
          </Show>
        </div>
      </Show>
    </div>
  );
}
