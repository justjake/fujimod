/* ERASE REJECTS: the rejected frames and the answers to erasing them. */
import { For, Show } from 'solid-js';

import { QuestionView } from '../../../design/kit/question';
import type { Question } from '../../../design/kit/terms';

import { Html, type ViewRow } from './parts';

export interface PurgeModel {
  view: 'purge';
  /** The screen behind, as the engine draws it. */
  behind: string;
  /** How many rejects there are. */
  count: number;
  /** Size of the rejects, such as `37 MB`. */
  size: string;
  /** Thumbnails of the first rejects, as the engine draws them. */
  thumbs: readonly string[];
  /** How many rejects have no thumbnail. */
  more: number;
  /** The answers, CANCEL first. */
  rows: readonly ViewRow[];
  cur: number;
}

const nothing = () => {};

export function PurgeView(props: { model: PurgeModel }) {
  const m = () => props.model;
  const question = (): Question => ({
    title: 'ERASE REJECTS',
    message: `${m().count} FRAMES · ${m().size}\nCANNOT UNDO`,
    answers: m().rows.map((row) => ({
      label: row.label,
      destroys: row.cls === 'danger',
      run: nothing,
    })),
    safe: 0,
  });
  return (
    <>
      <Html html={m().behind} />
      <div class="abs shade" data-t="out" style={{ inset: 0 }} />
      <div class="abs pb-modal" style={{ width: '480px' }}>
        <QuestionView
          question={question()}
          focus={m().cur}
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
