/* ZOOM: the photo magnified, with a thumbnail of where the view is. */
import { Show } from 'solid-js';

import { ICONS } from '../icons';
import { Bar, Canvas, Html } from './parts';

export interface ZoomBody {
  /** The magnified picture, as the engine draws it. */
  scene: string;
  /** The magnification, as shown. */
  level: number;
  /** 100 % pixels are on screen. */
  full: boolean;
  /** The mark on the frame, as the engine draws it. */
  marks: string;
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

const ZOOM_BAR = [
  ['REAR', 'ZOOM · FIT'],
  ['▲▼◀▶', 'PAN'],
  ['FRONT', 'NEXT'],
  ['AE-L', 'PICK'],
] as const;

export function ZoomView(props: { model: ZoomModel }) {
  return (
    <Show when={props.model.body} fallback={<Canvas />}>
      {(b) => (
        <>
          <Html html={b().scene} />
          <div class="scrimT" style={{ height: '70px' }} />
          <div
            class="abs ov"
            style={{
              left: '20px',
              top: '14px',
              width: '680px',
              display: 'flex',
              'justify-content': 'space-between',
              'align-items': 'center',
            }}
          >
            <div
              style={{ display: 'flex', 'align-items': 'center', gap: '10px', 'font-size': '22px' }}
            >
              <Html html={ICONS.zoom} />
              <span>{`×${b().level}`}</span>
              <span class="ov-md" style={{ color: '#e6e6e6', 'font-size': '18px' }}>
                {b().full ? '· 100 %' : ''}
              </span>
            </div>
            <div
              class="ov-md"
              style={{ display: 'flex', 'align-items': 'center', gap: '10px', 'font-size': '20px' }}
            >
              <Html html={b().marks} />
              <span>{b().fno}</span>
            </div>
          </div>
          <div
            class="abs"
            style={{
              right: '20px',
              bottom: '60px',
              width: '120px',
              height: '80px',
              border: '1.5px solid rgba(255,255,255,.85)',
              overflow: 'hidden',
            }}
          >
            <Html html={b().thumb} />
            <div
              style={{
                position: 'absolute',
                left: `${b().box.x}px`,
                top: `${b().box.y}px`,
                width: `${b().box.w}px`,
                height: `${b().box.h}px`,
                border: '1.5px solid #fff',
                background: 'rgba(255,255,255,.25)',
                'box-sizing': 'border-box',
              }}
            />
          </div>
          <Bar items={ZOOM_BAR} />
        </>
      )}
    </Show>
  );
}
