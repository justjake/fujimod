/* SAVE "<recipe>": choose the custom slot a recipe is saved to. */
import { Show } from 'solid-js';

import type { Legend } from '../../../design/kit/terms';

import { ListMenu, menuOf, plain } from './lists';
import { Html, type ViewRow } from './parts';

export interface SlotPickModel {
  view: 'slotpick';
  /** The screen behind, as the engine draws it. */
  behind: string;
  /** The sheet; absent when there is no recipe to save. */
  panel: {
    recipe: string;
    /** A slot that holds the recipe already carries `check`. */
    rows: readonly ViewRow[];
    cur: number;
    scroll: number;
  } | null;
}

const LEGEND: Legend = [
  { cap: 'ok', label: 'SAVE TO SLOT' },
  { cap: 'back', label: 'CANCEL' },
];

export function SlotPickView(props: { model: SlotPickModel }) {
  return (
    <>
      <Html html={props.model.behind} />
      <Show when={props.model.panel}>
        {(m) => (
          <>
            <div class="abs shade" data-t="out" style={{ inset: 0 }} />
            <div class="abs pb-sheet" style={{ width: '440px' }}>
              <ListMenu
                menu={menuOf(`SAVE "${m().recipe.toUpperCase()}"`, plain(m().rows))}
                cur={m().cur}
                scroll={m().scroll}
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
