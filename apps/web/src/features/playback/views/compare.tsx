/* COMPARE: two frames side by side at the same zoom. */
import { For, Show } from 'solid-js';

import { Badge, LegendBar, PhotoMark, TitleBar } from '../../../design/kit/pieces';
import type { Legend } from '../../../design/kit/terms';
import { ICONS } from '../icons';
import { Canvas, Html } from './parts';

export interface ComparePane {
  /** The frame's picture at the zoom and center, as the engine draws it. */
  scene: string;
  /** The frame is its group's key frame. */
  key: boolean;
  label: string;
  mark: 'reject' | 'pick' | 'none';
  /** The mark was just set and pops in. */
  pop: boolean;
}

export interface CompareBody {
  zoom: string;
  linked: boolean;
  panes: readonly [ComparePane, ComparePane];
  /** The pane OK moves in. */
  active: 0 | 1;
  legend: Legend;
}

export interface CompareModel {
  view: 'compare';
  body: CompareBody | null;
}

function Mark(props: { pane: ComparePane }) {
  return (
    <Show when={props.pane.mark !== 'none'} fallback={<div class="open" />}>
      <PhotoMark mark={props.pane.mark === 'reject' ? 'reject' : 'pick'} pop={props.pane.pop} />
    </Show>
  );
}

export function CompareView(props: { model: CompareModel }) {
  return (
    <Show when={props.model.body} fallback={<Canvas />}>
      {(b) => (
        <>
          <div class="abs" style={{ inset: '0', background: '#000' }} />
          <TitleBar title="COMPARE" style={{ height: '44px' }}>
            <div
              style={{
                display: 'flex',
                'align-items': 'center',
                gap: '8px',
                'font-size': '18px',
                color: '#ccc',
              }}
            >
              <Html html={ICONS.zoom} />
              <span>{`${b().zoom} · ${b().linked ? 'LINKED' : 'UNLINKED'}`}</span>
            </div>
          </TitleBar>
          <div
            style={{
              position: 'absolute',
              left: '0',
              top: '44px',
              width: '720px',
              height: '392px',
              display: 'flex',
              gap: '4px',
            }}
          >
            <For each={b().panes}>
              {(p, side) => (
                <div
                  class="cpane"
                  data-side={side()}
                  style={{
                    position: 'relative',
                    flex: '1 1 0',
                    overflow: 'hidden',
                    background: '#000',
                  }}
                >
                  <Html html={p.scene} />
                  <Badge
                    style={{ position: 'absolute', left: '12px', top: '12px', 'font-size': '17px' }}
                  >
                    <Show when={p.key}>
                      <Html html={ICONS.key()} />
                    </Show>
                    {p.label}
                  </Badge>
                  <div style={{ position: 'absolute', right: '12px', top: '12px' }}>
                    <Mark pane={p} />
                  </div>
                  <Show when={b().active === side()}>
                    <div
                      style={{
                        position: 'absolute',
                        inset: '0',
                        border: '3px solid #fff',
                        'pointer-events': 'none',
                      }}
                    />
                  </Show>
                </div>
              )}
            </For>
          </div>
          <LegendBar foot legend={b().legend} />
        </>
      )}
    </Show>
  );
}
