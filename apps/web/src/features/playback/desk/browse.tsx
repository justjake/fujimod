/* The browser's parts that every window arranges: the thumbnails under
   their headers, the bar that acts on the chosen frames with its menus, and
   the erase question. Thumbnails are the camera's own. */
import { For, Show } from 'solid-js';

import { SectionHeader } from '../../../design/kit/pieces';
import { QuestionView } from '../../../design/kit/question';
import type { Photo } from '../types';
import { Cell, thumbCell } from '../views/cell';
import type { Browser } from './browser';
import { chosenLabel, folderName, moveTo, pick, protect, rate, reject, type Tile } from './library';

/** The photo a tile shows: its version's picture in RECENT EDITS. */
function shown(t: Tile): Photo {
  const v = t.version !== undefined ? t.photo.versions?.[t.version] : undefined;
  return v ? { ...t.photo, developedUrl: v.developedUrl ?? t.photo.developedUrl } : t.photo;
}

/** The thumbnails under their headers, `cols` across `width` screen pixels. */
export function ThumbGrid(props: {
  browser: Browser;
  width: number;
  cols: number;
  gap: number;
  /** A double click: open the frame. */
  open?: (p: Photo) => void;
}) {
  const b = () => props.browser;
  const tileW = () => Math.floor((props.width - (props.cols - 1) * props.gap) / props.cols);
  const cell = (t: Tile) => {
    b().tick();
    const small = tileW() < 110;
    return thumbCell(
      {
        photo: shown(t),
        stack: t.stack ? { short: t.stack.short, frames: t.frames } : null,
        info: b().lib.S.info,
        layers: false,
        small,
        tiny: tileW() < 60,
        chosen: b().chosen(t),
        version: t.version !== undefined ? t.photo.versions?.[t.version]?.label : undefined,
        versions: t.version === undefined ? (t.photo.versions?.length ?? 1) - 1 : 0,
      },
      tileW(),
      Math.round((tileW() * 2) / 3),
    );
  };
  return (
    <div class="dk-thumbs">
      <For each={b().bands()}>
        {(band) => (
          <>
            <Show when={band.head}>
              {(head) => (
                <SectionHeader
                  title={head()}
                  note={String(band.tiles.reduce((n, t) => n + t.frames.length, 0))}
                />
              )}
            </Show>
            <div
              class="dk-tiles"
              style={{
                'grid-template-columns': `repeat(${props.cols}, ${tileW()}px)`,
                gap: `${props.gap}px`,
              }}
            >
              <For each={band.tiles}>
                {(t) => (
                  <button
                    type="button"
                    class="dk-tile"
                    data-focused={b().isFocused(t) ? '' : undefined}
                    onClick={(e) => b().tap(t, e)}
                    onDblClick={() => props.open?.(t.photo)}
                  >
                    <Cell cell={cell(t)} />
                    <Show when={b().isFocused(t)}>
                      <div class="ring" />
                    </Show>
                  </button>
                )}
              </For>
            </div>
          </>
        )}
      </For>
      <Show when={b().tiles().length === 0}>
        <div class="dk-empty">NO FRAMES</div>
      </Show>
    </div>
  );
}

/** The bar over the thumbnails while frames are chosen: what it does to
 * them, with the rating and folder menus under it. `edit` adds EDIT for one
 * frame. */
export function SelectionBar(props: { browser: Browser; edit?: (p: Photo) => void }) {
  const b = () => props.browser;
  const one = () => (b().frames().length === 1 ? b().frames()[0] : null);
  const toggle = (m: 'rate' | 'move') => b().setMenu(b().menu() === m ? null : m);
  return (
    <Show when={b().barShown()}>
      <div class="dk-bar">
        <span class="dk-bar-count">{chosenLabel(b().frames().length)}</span>
        <Show when={props.edit && one()?.type !== 'movie' && one()}>
          {(p) => (
            <button type="button" onClick={() => props.edit?.(p())}>
              EDIT
            </button>
          )}
        </Show>
        <button type="button" onClick={() => b().act(pick)}>
          PICK
        </button>
        <button type="button" onClick={() => b().act(reject)}>
          REJECT
        </button>
        <button
          type="button"
          aria-expanded={b().menu() === 'rate' ? 'true' : 'false'}
          onClick={() => toggle('rate')}
        >
          RATING
        </button>
        <button type="button" onClick={() => b().act(protect)}>
          PROTECT
        </button>
        <button
          type="button"
          aria-expanded={b().menu() === 'move' ? 'true' : 'false'}
          onClick={() => toggle('move')}
        >
          MOVE TO FOLDER
        </button>
        <button type="button" class="dk-danger" onClick={() => b().setMenu('erase')}>
          ERASE
        </button>
      </div>
      <Show when={b().menu() === 'rate'}>
        <div class="dk-menu">
          <For each={[0, 1, 2, 3, 4, 5]}>
            {(n) => (
              <button type="button" onClick={() => b().act((f) => rate(f, n))}>
                {n === 0 ? 'NONE' : '★'.repeat(n)}
              </button>
            )}
          </For>
        </div>
      </Show>
      <Show when={b().menu() === 'move'}>
        <div class="dk-menu">
          <For each={b().folders()}>
            {(f) => (
              <button type="button" onClick={() => b().act((fr) => moveTo(fr, f.folder))}>
                {folderName(f.folder)}
              </button>
            )}
          </For>
          <button type="button" onClick={() => b().act((fr) => moveTo(fr, b().newFolder()))}>
            + NEW FOLDER
          </button>
        </div>
      </Show>
    </Show>
  );
}

/** ERASE asks first, as on the camera; CANCEL has the focus. */
export function EraseQuestion(props: { browser: Browser }) {
  const b = () => props.browser;
  return (
    <Show when={b().menu() === 'erase'}>
      <div class="dk-scrim" onClick={() => b().setMenu(null)}>
        <div onClick={(e) => e.stopPropagation()}>
          <QuestionView
            question={{
              title: 'ERASE',
              message: `ERASE ${chosenLabel(b().acting().length)}?`,
              answers: [
                { label: 'CANCEL', run: () => b().setMenu(null) },
                { label: 'ERASE', destroys: true, run: () => b().eraseActing() },
              ],
              safe: 0,
            }}
            focus={0}
            tap={(i) => (i === 0 ? b().setMenu(null) : b().eraseActing())}
          />
        </div>
      </div>
    </Show>
  );
}
