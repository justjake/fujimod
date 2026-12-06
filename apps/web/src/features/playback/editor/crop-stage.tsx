/* The whole straightened photo with its crop over a dimmed outside, the
   crop's handles and the chosen framing guideline. A drag inside moves the
   crop; a drag on a corner sizes it. */
import { For, createSignal } from 'solid-js';

import { ASPECTS, PHOTO_H, PHOTO_W, fitted, moved, type Crop } from './crop';
import './crop-stage.css';
import { GuideLines, type GuideId } from './guides';
import type { Film, RecipeValues } from './model';
import { Picture, type Shot } from './picture';
import { Screen } from '../../../design/kit/screen';
import type { Rect } from './screen';

/** The room the stage keeps around the whole photo for the handles. */
const HANDLE_ROOM = 14;

type Handle = 'move' | 'nw' | 'ne' | 'se' | 'sw';

export function CropStage(props: {
  crop: Crop;
  guide: GuideId;
  /** The stage on the screen. */
  area: Rect;
  /** A band at the area's foot the frame stays clear of. */
  foot?: number;
  film: Film;
  recipe: RecipeValues;
  filmOnly: boolean;
  shot: Shot;
  set: (crop: Crop) => void;
}) {
  /* A drag moves the crop here and sets it once, as the finger lifts: one
     edit, and one step to undo, for the whole drag. */
  const [dragged, setDragged] = createSignal<Crop | null>(null);
  const crop = () => dragged() ?? props.crop;
  /** Where the whole frame fits: the area above its foot. */
  const area = () => ({ ...props.area, h: props.area.h - (props.foot ?? 0) });
  const odd = () => crop().turns % 2 === 1;
  /* The whole photo fits the stage, on its side after an odd quarter turn. */
  const s = () => {
    const a = area();
    const w = a.w - 2 * HANDLE_ROOM;
    const h = a.h - 2 * HANDLE_ROOM;
    return odd() ? Math.min(w / PHOTO_H, h / PHOTO_W) : Math.min(w / PHOTO_W, h / PHOTO_H);
  };
  const frame = () => {
    const c = crop();
    return {
      left: area().w / 2 + (c.x - 0.5) * PHOTO_W * s() - (c.w * PHOTO_W * s()) / 2,
      top: area().h / 2 + (c.y - 0.5) * PHOTO_H * s() - (c.h * PHOTO_H * s()) / 2,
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
      setDragged(moved(start, d.x, d.y));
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
    setDragged(
      fitted({
        ...start,
        w,
        h,
        x: start.x + (sx * (w - start.w)) / 2,
        y: start.y + (sy * (h - start.h)) / 2,
      }),
    );
  };
  const begin = (handle: Handle) => (event: PointerEvent) => {
    event.stopPropagation();
    const target = event.currentTarget as HTMLElement;
    target.setPointerCapture(event.pointerId);
    /* The stage's holder is not turned, so its width gives the page's scale. */
    const holder = target.closest('.crop-stage')?.parentElement;
    const scale = holder ? holder.getBoundingClientRect().width / area().w : 1;
    drag = { handle, x: event.clientX, y: event.clientY, start: crop(), scale };
  };
  const end = () => {
    drag = undefined;
    const done = dragged();
    if (done) props.set(done);
    setDragged(null);
  };
  const handlers = (handle: Handle) => ({
    onPointerDown: begin(handle),
    onPointerMove: onMove,
    onPointerUp: end,
    onPointerCancel: end,
  });
  return (
    <div
      class="absolute overflow-hidden bg-black"
      style={{
        left: `${props.area.x}px`,
        top: `${props.area.y}px`,
        width: `${props.area.w}px`,
        height: `${props.area.h}px`,
      }}
    >
      <div class="absolute inset-x-0 top-0" style={{ height: `${area().h}px` }}>
        <div
          class="crop-stage absolute inset-0"
          style={{ transform: `rotate(${crop().turns * 90}deg) scaleX(${crop().flip ? -1 : 1})` }}
        >
          <div
            class="absolute top-0 left-0"
            style={{
              width: `${PHOTO_W}px`,
              height: `${PHOTO_H}px`,
              'transform-origin': `${PHOTO_W / 2}px ${PHOTO_H / 2}px`,
              transform: `translate(${(area().w - PHOTO_W) / 2}px, ${(area().h - PHOTO_H) / 2}px) scale(${s()}) rotate(${crop().angle}deg)`,
            }}
          >
            {/* The whole photo at its own size; the stage scales it. */}
            <Screen value={() => ({ w: PHOTO_W, h: PHOTO_H })}>
              <Picture
                film={props.film}
                recipe={props.recipe}
                filmOnly={props.filmOnly}
                shot={props.shot}
              />
            </Screen>
          </div>
          <div
            class="crop-frame"
            style={{
              left: `${frame().left}px`,
              top: `${frame().top}px`,
              width: `${frame().width}px`,
              height: `${frame().height}px`,
            }}
            {...handlers('move')}
          >
            {/* The guide is drawn as the frame is seen: turned back through
                the stage's quarter turns and mirror. */}
            <div
              class="absolute"
              style={{
                left: '50%',
                top: '50%',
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
              {(corner) => <span class={`crop-handle crop-${corner}`} {...handlers(corner)} />}
            </For>
          </div>
        </div>
      </div>
    </div>
  );
}
