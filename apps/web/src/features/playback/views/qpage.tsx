/* The Q page: the frame's quick actions in a panel over the screen it
   opened from. */
import { Show } from 'solid-js';

import { menuOf, ListMenu } from './lists';
import { Html, type SecEntry } from './parts';

export interface QPageModel {
  view: 'qpage';
  /** The screen behind, as the engine draws it. */
  behind: string;
  /** The panel; absent when there is no frame to act on. */
  panel: {
    /** The frame number shown over the picture, when it is not covered. */
    fno: string | null;
    /** The panel sits over the info text and is opaque. */
    opaque: boolean;
    hasSwitch: boolean;
    label: string;
    cur: number;
    count: number;
    entries: readonly SecEntry[];
    scroll: number;
    /** How far the list moved since the last frame. */
    dy: number;
    slide: boolean;
  } | null;
}

export function QPageView(props: { model: QPageModel }) {
  const panel = () => props.model.panel;
  return (
    <>
      <Html html={props.model.behind} />
      <Show when={panel()}>
        {(p) => (
          <>
            <div
              class="abs shade"
              data-t="out"
              style={{ inset: 0, background: 'rgba(0,0,0,.38)' }}
            />
            <Show when={p().fno}>
              <div class="abs ov" style={{ left: '20px', top: '14px', 'font-size': '22px' }}>
                {p().fno}
              </div>
            </Show>
            <div
              class={`abs panel side${p().opaque ? ' popup' : ''}`}
              style={{
                right: 0,
                top: 0,
                width: '440px',
                height: '480px',
                background: p().opaque ? '#1b1b1b' : 'rgba(27,27,27,.95)',
                'border-left': '1px solid #2c2c2c',
                '--pb-row': '24px',
                '--pb-width': '440px',
              }}
            >
              <ListMenu
                menu={menuOf(p().label, p().entries, {
                  badge: 'Q',
                  scope: p().hasSwitch
                    ? { names: ['FRAME', 'GROUP'], index: 0, set: () => {} }
                    : undefined,
                })}
                cur={p().cur}
                scroll={p().scroll}
                dy={p().dy}
                slide={p().slide}
                counter={p().count}
              />
            </div>
          </>
        )}
      </Show>
    </>
  );
}
