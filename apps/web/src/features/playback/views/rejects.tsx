/* REJECTS: the frames marked as rejects, in a grid. The title, its counter,
   the reject marks and the legend are the kit's; the grid of thumbnails is
   1079's drawing. */
import { For, Show } from 'solid-js';

import { Counter, LegendBar, PhotoMark, TitleBar } from '../../../design/kit/pieces';
import type { Legend } from '../../../design/kit/terms';
import { Canvas, Html } from './parts';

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

const LEGEND: Legend = [
  { cap: 'ok', label: 'INSPECT' },
  { cap: 'erase', label: 'UN-REJECT' },
  { cap: 'ael', label: 'PICK' },
  { cap: 'q', label: 'ERASE ALL' },
];

/** The foot of the screen: the legend, as the kit lays it at the bottom. */
function Foot(props: { legend: Legend }) {
  return (
    <div class="abs" style={{ left: '0', right: '0', bottom: '0' }}>
      <LegendBar legend={props.legend} />
    </div>
  );
}

export function RejectsView(props: { model: RejectsModel }) {
  const m = () => props.model;
  return (
    <>
      <Canvas />
      <Show
        when={m().tiles.length}
        fallback={
          <>
            <TitleBar title="REJECTS">
              <Counter at={0} of={0} />
            </TitleBar>
            <div
              class="abs"
              style={{
                left: '40px',
                top: '190px',
                width: '640px',
                'text-align': 'center',
                'font-size': '22px',
                color: 'var(--k-ink-muted)',
              }}
            >
              No rejects left.
            </div>
            <Foot legend={[{ cap: 'back', label: 'CLOSE' }]} />
          </>
        }
      >
        <TitleBar title={`REJECTS · ${m().mb} MB`}>
          <Counter at={m().cur + 1} of={m().tiles.length} />
        </TitleBar>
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
                    <PhotoMark mark="reject" />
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
        <Foot legend={LEGEND} />
      </Show>
    </>
  );
}
