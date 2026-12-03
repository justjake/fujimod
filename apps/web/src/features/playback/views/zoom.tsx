/* ZOOM: the photo magnified, with a thumbnail of where the view is. */
import { Show } from 'solid-js';

import { PictureView } from '../../../design/kit/picture';
import { LegendBar } from '../../../design/kit/pieces';
import type { Legend, Picture } from '../../../design/kit/terms';
import { Canvas, Html } from './parts';

export interface ZoomBody {
  /** The magnified picture, as the engine draws it. */
  scene: string;
  /** The magnification, as shown. */
  level: number;
  /** 100 % pixels are on screen. */
  full: boolean;
  /** The mark on the frame. */
  mark: 'pick' | 'reject' | null;
  fno: string;
  /** The thumbnail's picture, as the engine draws it. */
  thumb: string;
  /** The viewed area inside the thumbnail, in thumbnail pixels. */
  box: { x: number; y: number; w: number; h: number };
}

export interface ZoomModel {
  view: 'zoom';
  /** Absent when there is no photo to zoom. */
  body: ZoomBody | null;
}

const ZOOM_LEGEND: Legend = [
  { cap: 'rear', label: 'ZOOM · FIT' },
  { cap: 'arrows', label: 'PAN' },
  { cap: 'front', label: 'NEXT' },
  { cap: 'ael', label: 'PICK' },
];

/** The magnification and the frame it magnifies, as the kit's Picture term. */
function pictureOf(b: ZoomBody): Picture {
  return {
    title: `×${b.level}`,
    belongs: b.full ? { text: '100 %', group: false } : undefined,
    mark: b.mark,
    file: b.fno,
  };
}

export function ZoomView(props: { model: ZoomModel }) {
  return (
    <Show when={props.model.body} fallback={<Canvas />}>
      {(b) => (
        <>
          <Html html={b().scene} />
          <PictureView picture={pictureOf(b())} />
          <div class="abs pb-loupe">
            <Html html={b().thumb} />
            <div
              class="pb-loupe-box"
              style={{
                left: `${b().box.x}px`,
                top: `${b().box.y}px`,
                width: `${b().box.w}px`,
                height: `${b().box.h}px`,
              }}
            />
          </div>
          <div class="abs" style={{ left: 0, bottom: 0, width: '720px' }}>
            <LegendBar legend={ZOOM_LEGEND} />
          </div>
        </>
      )}
    </Show>
  );
}
