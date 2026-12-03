/* A setting's choices in a drawer over the screen it was opened from. */
import { Show } from 'solid-js';

import { Html, KeyAction, Pg, Rows, Title, type ViewRow } from './parts';

export interface PickerModel {
  view: 'picker';
  /** The screen behind, as the engine draws it. */
  behind: string;
  /** The drawer; absent when the setting has no choices to show. */
  drawer: {
    title: string;
    rows: readonly ViewRow[];
    cur: number;
    slide: boolean;
  } | null;
}

export function PickerView(props: { model: PickerModel }) {
  return (
    <>
      <Html html={props.model.behind} />
      <Show when={props.model.drawer}>{(d) => <PickerDrawer d={d()} />}</Show>
    </>
  );
}

function PickerDrawer(props: { d: NonNullable<PickerModel['drawer']> }) {
  const d = () => props.d;
  return (
    <>
      <div class="abs shade" data-t="out" style={{ inset: 0, background: 'rgba(0,0,0,.42)' }} />
      <div
        class="abs panel side popup"
        style={{
          right: 0,
          top: 0,
          width: '360px',
          height: '480px',
          background: 'rgba(27,27,27,.97)',
          'border-left': '1px solid #2c2c2c',
        }}
      >
        <Title right={<Pg a={d().cur + 1} b={d().rows.length} />}>{d().title}</Title>
        <div
          style={{
            position: 'absolute',
            left: 0,
            top: '48px',
            width: '360px',
            height: '388px',
            overflow: 'hidden',
          }}
        >
          <Rows rows={d().rows} cur={d().cur} size={24} slide={d().slide} />
        </div>
        <div
          class="pfoot"
          style={{
            position: 'absolute',
            left: 0,
            bottom: 0,
            width: '360px',
            height: '44px',
            background: '#111',
            display: 'flex',
            'align-items': 'center',
            gap: '18px',
            padding: '0 18px',
            'box-sizing': 'border-box',
            'font-size': '17px',
            color: '#ccc',
          }}
        >
          <KeyAction cap="OK">SET</KeyAction>
          <KeyAction cap="◀ / BACK" end>
            CANCEL
          </KeyAction>
        </div>
      </div>
    </>
  );
}
