/* COMPARE: two frames side by side at the same zoom. */
import { For, Show } from 'solid-js';

import { ICONS } from '../icons';
import { Bar, Canvas, Html } from './parts';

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
  bar: readonly (readonly [string, string])[];
}

export interface CompareModel {
  view: 'compare';
  body: CompareBody | null;
}

function Mark(props: { pane: ComparePane }) {
  const cls = (name: string) => `${name}${props.pane.pop ? ' bpop' : ''}`;
  return (
    <Show when={props.pane.mark !== 'none'} fallback={<div class="open k-round" />}>
      <Show
        when={props.pane.mark === 'reject'}
        fallback={
          <span class={cls('pick k-round')} aria-label="Picked" innerHTML={ICONS.check()} />
        }
      >
        <span class={cls('rej k-round')} aria-label="Reject" innerHTML={ICONS.x()} />
      </Show>
    </Show>
  );
}

export function CompareView(props: { model: CompareModel }) {
  return (
    <Show when={props.model.body} fallback={<Canvas />}>
      {(b) => (
        <>
          <div class="abs" style={{ inset: '0', background: '#000' }} />
          <div class="title" style={{ height: '44px' }}>
            <div class="t">COMPARE</div>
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
          </div>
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
                  <div
                    class="badge"
                    style={{ position: 'absolute', left: '12px', top: '12px', 'font-size': '17px' }}
                    innerHTML={`${p.key ? `${ICONS.key()} ` : ''}${p.label}`}
                  />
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
          <Bar items={b().bar} />
        </>
      )}
    </Show>
  );
}
