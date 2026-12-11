/* SAVE "<recipe>": choose the custom slot a recipe is saved to. */
import { Show } from 'solid-js';

import type { Legend } from '../../../design/kit/terms';

import { ListMenu, menuOf, plain } from './lists';
import { Html, type ViewRow } from './parts';

export interface SlotPickModel {
  view: 'slotpick';
  /** The screen behind, as the engine draws it. */
  behind: string;
  /** The panel; absent when there is no recipe to save. */
  panel: {
    recipe: string;
    rows: readonly ViewRow[];
    cur: number;
    scroll: number;
    /** How far the list moved since the last frame. */
    dy: number;
    slide: boolean;
  } | null;
}

const LEGEND: Legend = [
  { cap: 'ok', label: 'SAVE TO SLOT' },
  { cap: 'left-back', label: 'CANCEL' },
];

export function SlotPickView(props: { model: SlotPickModel }) {
  return (
    <>
      <Html html={props.model.behind} />
      <Show when={props.model.panel}>{(m) => <SlotPanel m={m()} />}</Show>
    </>
  );
}

function SlotPanel(props: { m: NonNullable<SlotPickModel['panel']> }) {
  const m = () => props.m;
  return (
    <>
      <div class="abs shade" data-t="out" style={{ inset: 0, background: 'rgba(0,0,0,.45)' }} />
      <div
        class="abs panel side popup"
        style={{
          right: 0,
          top: 0,
          width: '440px',
          height: '480px',
          background: 'rgba(27,27,27,.97)',
          'border-left': '1px solid #2c2c2c',
          '--pb-row': '22px',
          '--pb-width': '440px',
        }}
      >
        <ListMenu
          menu={menuOf(`SAVE "${m().recipe.toUpperCase()}"`, plain(m().rows))}
          cur={m().cur}
          scroll={m().scroll}
          dy={m().dy}
          slide={m().slide}
          counter={m().rows.length}
          legend={LEGEND}
        />
      </div>
    </>
  );
}
