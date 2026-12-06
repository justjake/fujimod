/* A setting's choices in a drawer over the screen it was opened from. */
import { Show } from 'solid-js';

import type { Legend } from '../../../design/kit/terms';

import { ListMenu, menuOf, plain } from './lists';
import { Html, type ViewRow } from './parts';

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

const LEGEND: Legend = [
  { cap: 'ok', label: 'SET' },
  { cap: 'left-back', label: 'CANCEL' },
];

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
          '--pb-row': '24px',
          '--pb-width': '360px',
        }}
      >
        <ListMenu
          menu={menuOf(d().title, plain(d().rows))}
          cur={d().cur}
          slide={d().slide}
          counter={d().rows.length}
          legend={LEGEND}
        />
      </div>
    </>
  );
}
