/* ERASE REJECTS: the rejected frames and what erasing them does. */
import { For, Show } from 'solid-js';

import { Html, Rows, Title, type ViewRow } from './parts';

export interface PurgeModel {
  view: 'purge';
  /** Size of the rejects, such as `37 MB`. */
  size: string;
  /** Thumbnails of the first rejects, as the engine draws them. */
  thumbs: readonly string[];
  /** How many rejects have no thumbnail. */
  more: number;
  rows: readonly ViewRow[];
  cur: number;
  slide: boolean;
}

export function PurgeView(props: { model: PurgeModel }) {
  const m = () => props.model;
  const top = () => Math.max(24, 240 - (48 + 56 + m().rows.length * 57 + 44) / 2);
  return (
    <>
      <div class="abs shade" data-t="out" style={{ inset: 0, background: 'rgba(14,14,14,.86)' }} />
      <div
        class="abs panel popup"
        style={{
          left: '110px',
          top: `${top()}px`,
          width: '500px',
          background: '#1b1b1b',
          border: '1px solid #3a3a3a',
          'border-radius': '6px',
          overflow: 'hidden',
        }}
      >
        <Title right={<span style={{ 'font-size': '18px', color: '#a0a0a0' }}>{m().size}</span>}>
          ERASE REJECTS
        </Title>
        <div style={{ display: 'flex', gap: '6px', padding: '14px 20px', 'flex-wrap': 'wrap' }}>
          <For each={m().thumbs}>
            {(t) => (
              <div
                style={{ position: 'relative', width: '40px', height: '27px', overflow: 'hidden' }}
              >
                <Html html={t} />
              </div>
            )}
          </For>
          <Show when={m().more > 0}>
            <span style={{ 'font-size': '18px', color: '#aaa', 'align-self': 'center' }}>
              +{m().more}
            </span>
          </Show>
        </div>
        <Rows rows={m().rows} cur={m().cur} slide={m().slide} />
        <div style={{ padding: '12px 20px', 'font-size': '17px', color: '#aaa' }}>
          Protected frames are kept.
        </div>
      </div>
    </>
  );
}
