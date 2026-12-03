/* A setting's choices in a sheet over the screen it was opened from. */
import { Show } from 'solid-js';

import type { Legend } from '../../../design/kit/terms';

import { ListMenu, menuOf, plain } from './lists';
import { Html, type ViewRow } from './parts';

export interface PickerModel {
  view: 'picker';
  /** The screen behind, as the engine draws it. */
  behind: string;
  /** The sheet; absent when the setting has no choices to show. */
  drawer: {
    title: string;
    /** The choice in effect carries `check`. */
    rows: readonly ViewRow[];
    cur: number;
    scroll: number;
  } | null;
}

const LEGEND: Legend = [
  { cap: 'ok', label: 'SET' },
  { cap: 'back', label: 'CANCEL' },
];

export function PickerView(props: { model: PickerModel }) {
  return (
    <>
      <Html html={props.model.behind} />
      <Show when={props.model.drawer}>
        {(d) => (
          <>
            <div class="abs shade" data-t="out" style={{ inset: 0 }} />
            <div class="abs pb-sheet" style={{ width: '360px' }}>
              <ListMenu
                menu={menuOf(d().title, plain(d().rows))}
                cur={d().cur}
                scroll={d().scroll}
                legend={LEGEND}
                counter
              />
            </div>
          </>
        )}
      </Show>
    </>
  );
}
