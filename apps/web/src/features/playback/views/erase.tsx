/* ERASE: what OK erases for the photo or group, over the screen it came
 * from. */
import type { Legend } from '../../../design/kit/terms';

import { ListMenu, menuOf, plain } from './lists';
import { Html, type ViewRow } from './parts';

export interface EraseModel {
  view: 'erase';
  /** The screen behind, as the engine draws it. */
  behind: string;
  info: string;
  rows: readonly ViewRow[];
  cur: number;
}

const LEGEND: Legend = [
  { cap: 'ok', label: 'CONFIRM' },
  { cap: 'back', label: 'CANCEL' },
];

export function EraseView(props: { model: EraseModel }) {
  const m = () => props.model;
  return (
    <>
      <Html html={m().behind} />
      <div class="abs shade" data-t="out" style={{ inset: 0 }} />
      <div class="abs pb-modal" style={{ width: '528px' }}>
        <ListMenu
          menu={menuOf('ERASE', plain(m().rows))}
          cur={m().cur}
          scroll={0}
          legend={LEGEND}
          note={m().info}
          fit
        />
      </div>
    </>
  );
}
