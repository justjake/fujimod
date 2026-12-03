/* REJECTS: the frames marked as rejects, in a grid. */
import { For, Show } from 'solid-js';

import { ICONS } from '../icons';
import { Bar, Canvas, Html, Pg, Title } from './parts';

export interface RejectTile {
  no: string;
  /** The frame's picture, as the engine draws it. */
  scene: string;
}

/** The focus ring over the tile the cursor is on. */
export interface RejectRing {
  x: number;
  y: number;
  /** How far the ring moves from where it was, for the stylesheet to ease. */
  dx: number;
  dy: number;
}

export interface RejectsModel {
  view: 'rejects';
  tiles: readonly RejectTile[];
  mb: number;
  cur: number;
  scroll: number;
  /** How far the grid moved since the last frame. */
  dy: number;
  ring: RejectRing;
}

const TILE_W = 161;
const TILE_H = 107;

export function RejectsView(props: { model: RejectsModel }) {
  const m = () => props.model;
  return (
    <>
      <Canvas />
      <Show
        when={m().tiles.length}
        fallback={
          <>
            <Title right={<Pg a={0} b={0} />}>REJECTS</Title>
            <div
              class="abs"
              style={{
                left: '40px',
                top: '190px',
                width: '640px',
                'text-align': 'center',
                'font-size': '22px',
                color: '#bbb',
              }}
            >
              No rejects left.
              <br />
              Press DISP/BACK to return.
            </div>
            <Bar items={[['BACK', 'CLOSE']]} />
          </>
        }
      >
        <Title right={<Pg a={m().cur + 1} b={m().tiles.length} />}>REJECTS · {m().mb} MB</Title>
        <div
          style={{
            position: 'absolute',
            left: '0',
            top: '48px',
            width: '720px',
            height: '388px',
            overflow: 'hidden',
          }}
        >
          <div
            class={`sc${m().dy ? ' scrolly' : ''}`}
            style={`${m().dy ? `--dy:${m().dy}px;` : ''}position:absolute;left:20px;top:${14 - m().scroll}px;width:680px`}
          >
            <For each={m().tiles}>
              {(t, i) => (
                <div
                  data-i={i()}
                  style={{
                    position: 'absolute',
                    left: `${(i() % 4) * 173}px`,
                    top: `${Math.floor(i() / 4) * 119}px`,
                    width: `${TILE_W}px`,
                    height: `${TILE_H}px`,
                  }}
                >
                  <div style={{ position: 'absolute', inset: '0', overflow: 'hidden' }}>
                    <Html html={t.scene} />
                    <div
                      style={{ position: 'absolute', inset: '0', background: 'rgba(0,0,0,.35)' }}
                    />
                  </div>
                  <div class="fnum">{t.no}</div>
                  <div style={{ position: 'absolute', right: '6px', top: '6px' }}>
                    <span class="rej k-round" innerHTML={ICONS.x()} />
                  </div>
                </div>
              )}
            </For>
            <div
              class={`ring${m().ring.dx || m().ring.dy ? ' rmv' : ''}`}
              style={`left:${m().ring.x - 5}px;top:${m().ring.y - 5}px;right:auto;bottom:auto;width:${TILE_W + 10}px;height:${TILE_H + 10}px;--fx:${m().ring.dx}px;--fy:${m().ring.dy}px;z-index:3`}
            />
          </div>
        </div>
        <Bar
          items={[
            ['OK', 'INSPECT'],
            ['ERASE', 'UN-REJECT'],
            ['AE-L', 'PICK'],
            ['Q', 'ERASE ALL'],
          ]}
        />
      </Show>
    </>
  );
}
