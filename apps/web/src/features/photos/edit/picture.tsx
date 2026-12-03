/* The picture an edit makes. Normally the result: developed, cropped,
   straightened, turned and mirrored, fitted to the screen. While the crop is
   adjusted: the whole straightened photo with the crop frame over a dimmed
   outside, its handles and the chosen framing guideline; a drag inside moves the frame and a
   drag on a corner sizes it. */
import { For, Show, createMemo } from 'solid-js';

import { ASPECTS, initialFilmCatalog, type Film } from './develop/model';
import { Picture } from './develop/picture';
import './edit.css';
import { GuideLines, type GuideId } from './guides';
import { PHOTO_H, PHOTO_W, PUSH_ZERO, fitted, moved, type Crop, type Edit } from './edit';

const FILMS = initialFilmCatalog();
export const filmOf = (id: string): Film => (FILMS.find((f) => f.id === id) ?? FILMS[0]).film;
export const FILM_CATALOG = FILMS;

const SCREEN_W = 720;
const SCREEN_H = 480;
/** How much of the screen the whole photo takes while its crop is adjusted. */
const STAGE = 0.84;

/** The developed photo, the size of the photo's frame. Equal edits draw
 * nothing new. */
function Developed(props: { edit: Edit; photo: string; compare?: Edit }) {
  const keyOf = (e: Edit) => JSON.stringify([e.film, e.look ?? null, e.recipe]);
  const parse = (key: string) => {
    const [film, look, recipe] = JSON.parse(key) as [string, Film | null, Edit['recipe']];
    return { film: look ?? filmOf(film), recipe };
  };
  const look = createMemo(() => keyOf(props.edit));
  const developed = createMemo(() => parse(look()));
  const compareKey = createMemo(() => (props.compare ? keyOf(props.compare) : ''));
  const compared = createMemo(() =>
    compareKey() ? { ...parse(compareKey()), split: PHOTO_W / 2 } : undefined,
  );
  const shot = createMemo(() => ({ photo: props.photo, zoom: 1, x: 0.5, y: 0.5 }));
  /* Push/pull processing brightens or darkens the whole picture. */
  const exposure = () => 2 ** (((props.edit.push - PUSH_ZERO) / 3) * 0.6);
  return (
    <div
      class="absolute left-0 top-0"
      style={{ width: `${PHOTO_W}px`, height: `${PHOTO_H}px`, filter: `brightness(${exposure()})` }}
    >
      <Picture
        film={developed().film}
        recipe={developed().recipe}
        filmOnly={false}
        shot={shot()}
        compare={compared()}
      />
    </div>
  );
}

/** Where the crop's center sits, turned about the photo's center by the
 * straightening, in the photo's pixels. */
const cropCenter = (crop: Crop) => ({ x: crop.x * PHOTO_W, y: crop.y * PHOTO_H });

/** The cropped result, fitted to the screen. */
function Result(props: { edit: Edit; photo: string; compare?: Edit }) {
  const geometry = () => {
    const crop = props.edit.crop;
    const cw = crop.w * PHOTO_W;
    const ch = crop.h * PHOTO_H;
    const odd = crop.turns % 2 === 1;
    const k = odd ? Math.min(SCREEN_W / ch, SCREEN_H / cw) : Math.min(SCREEN_W / cw, SCREEN_H / ch);
    const w = cw * k;
    const h = ch * k;
    const center = cropCenter(crop);
    /* The photo's frame, scaled about its center and straightened, moved so
       the crop's center lands on the window's. */
    const tx = w / 2 - PHOTO_W / 2 - k * (center.x - PHOTO_W / 2);
    const ty = h / 2 - PHOTO_H / 2 - k * (center.y - PHOTO_H / 2);
    return { crop, w, h, k, tx, ty };
  };
  return (
    <div
      class="absolute overflow-hidden"
      style={{
        width: `${geometry().w}px`,
        height: `${geometry().h}px`,
        left: `${(SCREEN_W - geometry().w) / 2}px`,
        top: `${(SCREEN_H - geometry().h) / 2}px`,
        transform: `rotate(${geometry().crop.turns * 90}deg) scaleX(${geometry().crop.flip ? -1 : 1})`,
      }}
    >
      <div
        class="absolute left-0 top-0"
        style={{
          width: `${PHOTO_W}px`,
          height: `${PHOTO_H}px`,
          'transform-origin': `${PHOTO_W / 2}px ${PHOTO_H / 2}px`,
          transform: `translate(${geometry().tx}px, ${geometry().ty}px) scale(${geometry().k}) rotate(${geometry().crop.angle}deg)`,
        }}
      >
        <Developed edit={props.edit} photo={props.photo} compare={props.compare} />
      </div>
    </div>
  );
}

type Handle = 'move' | 'nw' | 'ne' | 'se' | 'sw';

/** The whole straightened photo and the crop frame over it. */
function Adjusting(props: {
  edit: Edit;
  photo: string;
  guide: GuideId;
  set: (crop: Crop) => void;
}) {
  const crop = () => props.edit.crop;
  const odd = () => crop().turns % 2 === 1;
  /* The stage turns with the crop's quarter turns; turned on its side it is
     scaled to stay on the screen. */
  const fit = () => (odd() ? Math.min(SCREEN_W / SCREEN_H, SCREEN_H / SCREEN_W) : 1);
  const s = () => STAGE * fit();
  const frame = () => {
    const c = crop();
    return {
      left: SCREEN_W / 2 + (c.x - 0.5) * PHOTO_W * s() - (c.w * PHOTO_W * s()) / 2,
      top: SCREEN_H / 2 + (c.y - 0.5) * PHOTO_H * s() - (c.h * PHOTO_H * s()) / 2,
      width: c.w * PHOTO_W * s(),
      height: c.h * PHOTO_H * s(),
    };
  };
  /** The frame's size as it is seen, on its side after an odd quarter turn. */
  const seen = () =>
    odd() ? { w: frame().height, h: frame().width } : { w: frame().width, h: frame().height };
  let drag: { handle: Handle; x: number; y: number; start: Crop; scale: number } | undefined;
  /** A drag on screen, in fractions of the photo, turned back through the
   * stage's quarter turns and mirror. */
  const delta = (dx: number, dy: number) => {
    let x = dx;
    let y = dy;
    for (let i = 0; i < crop().turns; i++) [x, y] = [y, -x];
    if (crop().flip) x = -x;
    return { x: x / (PHOTO_W * s()), y: y / (PHOTO_H * s()) };
  };
  const ratio = (c: Crop) => ASPECTS.find((a) => a.id === c.aspect)?.ratio ?? null;
  const onMove = (event: PointerEvent) => {
    if (!drag) return;
    const d = delta((event.clientX - drag.x) / drag.scale, (event.clientY - drag.y) / drag.scale);
    const start = drag.start;
    if (drag.handle === 'move') {
      props.set(moved(start, d.x, d.y));
      return;
    }
    /* A corner: the opposite corner stays where it was. */
    const sx = drag.handle.includes('e') ? 1 : -1;
    const sy = drag.handle.includes('s') ? 1 : -1;
    let w = Math.max(0.08, start.w + sx * d.x);
    let h = Math.max(0.08, start.h + sy * d.y);
    const r = ratio(start);
    if (r) {
      /* A fixed aspect follows the larger change. */
      const hFromW = (w * PHOTO_W) / r / PHOTO_H;
      if (hFromW >= h) h = hFromW;
      else w = (h * PHOTO_H * r) / PHOTO_W;
    }
    const next = {
      ...start,
      w,
      h,
      x: start.x + (sx * (w - start.w)) / 2,
      y: start.y + (sy * (h - start.h)) / 2,
    };
    props.set(fitted(next));
  };
  const begin = (handle: Handle) => (event: PointerEvent) => {
    event.stopPropagation();
    const target = event.currentTarget as HTMLElement;
    target.setPointerCapture(event.pointerId);
    const stage = target.closest('.edit-stage') as HTMLElement | null;
    const scale = stage ? stage.getBoundingClientRect().width / SCREEN_W : 1;
    drag = { handle, x: event.clientX, y: event.clientY, start: crop(), scale };
  };
  const end = () => (drag = undefined);
  const handlers = (handle: Handle) => ({
    onPointerDown: begin(handle),
    onPointerMove: onMove,
    onPointerUp: end,
    onPointerCancel: end,
  });
  return (
    <div
      class="edit-stage absolute inset-0"
      style={{
        transform: `rotate(${crop().turns * 90}deg) scaleX(${crop().flip ? -1 : 1})`,
      }}
    >
      <div
        class="absolute left-0 top-0"
        style={{
          width: `${PHOTO_W}px`,
          height: `${PHOTO_H}px`,
          'transform-origin': `${PHOTO_W / 2}px ${PHOTO_H / 2}px`,
          transform: `translate(${(SCREEN_W - PHOTO_W) / 2}px, ${(SCREEN_H - PHOTO_H) / 2}px) scale(${s()}) rotate(${crop().angle}deg)`,
        }}
      >
        <Developed edit={props.edit} photo={props.photo} />
      </div>
      <div
        class="edit-crop-frame"
        style={{
          left: `${frame().left}px`,
          top: `${frame().top}px`,
          width: `${frame().width}px`,
          height: `${frame().height}px`,
        }}
        {...handlers('move')}
      >
        {/* The guide is drawn as the frame is seen: turned back through the
            stage's quarter turns and mirror. */}
        <div
          class="absolute left-1/2 top-1/2"
          style={{
            width: `${seen().w}px`,
            height: `${seen().h}px`,
            transform: `translate(-50%, -50%) scaleX(${crop().flip ? -1 : 1}) rotate(${-crop().turns * 90}deg)`,
          }}
        >
          <GuideLines
            id={props.guide}
            w={seen().w}
            h={seen().h}
            ink="rgb(255 255 255 / 0.5)"
            stroke={1}
            shade="#000"
            dot={2.5}
          />
        </div>
        <For each={['nw', 'ne', 'se', 'sw'] as const}>
          {(corner) => (
            <span class={`edit-crop-handle edit-crop-${corner}`} {...handlers(corner)} />
          )}
        </For>
      </div>
    </div>
  );
}

/** The picture an edit makes, as the result or while its crop is adjusted.
 * With `compare`, the right half shows that edit's tones. */
export function EditPicture(props: {
  edit: Edit;
  photo: string;
  adjusting?: boolean;
  /** The guide over the crop's frame while it is adjusted. */
  guide?: GuideId;
  compare?: Edit;
  setCrop?: (crop: Crop) => void;
}) {
  return (
    <div class="edit-picture absolute inset-0 overflow-hidden bg-black">
      <Show
        when={props.adjusting}
        fallback={<Result edit={props.edit} photo={props.photo} compare={props.compare} />}
      >
        <Adjusting
          edit={props.edit}
          photo={props.photo}
          guide={props.guide ?? 'grid9'}
          set={(c) => props.setCrop?.(c)}
        />
      </Show>
    </div>
  );
}
