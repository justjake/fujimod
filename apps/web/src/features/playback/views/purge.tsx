/* ERASE REJECTS: the rejected frames and the answers to erasing them. */
import { For, Show } from 'solid-js';

import { QuestionView } from '../../../design/kit/question';
import type { Question } from '../../../design/kit/terms';

import { Html, type ViewRow } from './parts';

export interface PurgeModel {
  view: 'purge';
  /** Size of the rejects, such as `37 MB`. */
  size: string;
  /** Thumbnails of the first rejects, as the engine draws them. */
  thumbs: readonly string[];
  /** How many rejects have no thumbnail. */
  more: number;
  /** The answers, CANCEL first. */
  rows: readonly ViewRow[];
  cur: number;
  slide: boolean;
}

const nothing = () => {};

export function PurgeView(props: { model: PurgeModel }) {
  const m = () => props.model;
  const top = () => Math.max(24, 240 - (48 + 56 + m().rows.length * 57 + 44) / 2);
  const question = (): Question => ({
    title: 'ERASE REJECTS',
    note: m().size,
    message: 'Protected frames are kept.',
    answers: m().rows.map((row) => ({
      label: row.label,
      detail: row.value || undefined,
      opens: !row.noChev,
      destroys: row.cls === 'danger',
      run: nothing,
    })),
    safe: 0,
  });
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
        <QuestionView
          question={question()}
          focus={m().cur}
          moved={m().slide}
          detail={
            <>
              <For each={m().thumbs}>
                {(t) => (
                  <div
                    style={{
                      position: 'relative',
                      width: '40px',
                      height: '27px',
                      overflow: 'hidden',
                    }}
                  >
                    <Html html={t} />
                  </div>
                )}
              </For>
              <Show when={m().more > 0}>
                <span>+{m().more}</span>
              </Show>
            </>
          }
        />
      </div>
    </>
  );
}
