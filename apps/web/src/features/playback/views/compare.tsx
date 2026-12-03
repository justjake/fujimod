/* COMPARE: two frames side by side at the same zoom. */
import { For, Show } from 'solid-js';

import { LegendBar, PhotoMark, TitleBar } from '../../../design/kit/pieces';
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

export function CompareView(props: { model: CompareModel }) {
  return (
    <Show when={props.model.body} fallback={<Canvas />}>
      {(b) => (
        <>
          <div class="abs" style={{ inset: '0', background: 'var(--k-backdrop)' }} />
          <div class="abs" style={{ left: 0, top: 0, width: '720px' }}>
            <TitleBar title="COMPARE">
              {`${b().zoom} · ${b().linked ? 'LINKED' : 'UNLINKED'}`}
            </TitleBar>
          </div>
          <div
            style={{
              position: 'absolute',
              left: '0',
              top: '48px',
              width: '720px',
              height: '388px',
              display: 'flex',
              gap: '4px',
            }}
          >
            <For each={b().panes}>
              {(p, side) => (
                <div
                  class="cpane"
                  data-side={side()}
                  data-active={b().active === side() ? '' : undefined}
                >
                  <Html html={p.scene} />
                  <span class="k-badge pb-pane-label">
                    <Show when={p.key}>
                      <Html html={ICONS.key()} />
                    </Show>
                    {p.label}
                  </span>
                  <div style={{ position: 'absolute', right: '12px', top: '12px' }}>
                    <Show
                      when={p.mark !== 'none' && p.mark}
                      fallback={<div class="open k-round" />}
                    >
                      {(mark) => <PhotoMark mark={mark()} pop={p.pop} />}
                    </Show>
                  </div>
                </div>
              )}
            </For>
          </div>
          <div class="abs" style={{ left: 0, bottom: 0, width: '720px' }}>
            <LegendBar legend={b().legend} />
          </div>
        </>
      )}
    </Show>
  );
}
