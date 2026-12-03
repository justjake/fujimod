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
  slide: boolean;
}

const LEGEND: Legend = [
  { cap: 'ok', label: 'CONFIRM' },
  { cap: 'back', label: 'CANCEL' },
];

export function EraseView(props: { model: EraseModel }) {
  const m = () => props.model;
  const top = () => Math.max(18, 228 - (48 + m().rows.length * 57 + 44) / 2);
  return (
    <>
      <Html html={m().behind} />
      <div class="abs shade" data-t="out" style={{ inset: 0, background: 'rgba(0,0,0,.55)' }} />
      <div
        class="abs panel popup"
        style={{
          left: '96px',
          top: `${top()}px`,
          width: '528px',
          background: '#1b1b1b',
          border: '1px solid #3a3a3a',
          'border-radius': '6px',
          overflow: 'hidden',
          '--pb-row': '23px',
        }}
      >
        <ListMenu
          menu={menuOf('ERASE', plain(m().rows))}
          cur={m().cur}
          slide={m().slide}
          legend={LEGEND}
          note={m().info}
          fit
        />
      </div>
      <div
        class="abs ov ov-sm"
        style={{
          left: '40px',
          top: '444px',
          width: '640px',
          'font-size': '17px',
          color: '#e4e4e4',
          'text-align': 'center',
        }}
      >
        Short ERASE marks a reject · ERASE REJECTS deletes them.
      </div>
    </>
  );
}
