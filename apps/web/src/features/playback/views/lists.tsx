/* A list the engine keeps the cursor of, drawn as the kit's Menu. The engine
   resolves keys and taps itself, so the terms' callbacks do nothing; touch
   finds a row by the `data-i` the kit draws. */
import { MenuView } from '../../../design/kit/menu';
import type { Action, Legend, Menu, Section } from '../../../design/kit/terms';

import type { SecEntry, ViewRow } from './parts';

const nothing = () => {};

/** A row of a list as an Action: red when it cannot be undone, a chevron when
 * it opens something, a check when it is the choice in effect. */
function rowAction(row: ViewRow, i: number): Action {
  return {
    term: 'action',
    id: String(i),
    label: row.label,
    detail: row.value || undefined,
    follows: row.cls === 'danger' ? 'destroys' : row.noChev ? 'done' : 'opens',
    checked: row.check,
    disabled: row.dim,
    run: nothing,
  };
}

/** A list's headings and rows as a Menu; a row's id is its index. */
export function menuOf(title: string, entries: readonly SecEntry[], scope?: Menu['scope']): Menu {
  const sections: Section[] = [];
  let open: Section | undefined;
  for (const entry of entries) {
    if ('sec' in entry) {
      open = { title: entry.sec, items: [] };
      sections.push(open);
    } else {
      if (!open) {
        open = { items: [] };
        sections.push(open);
      }
      open.items.push(rowAction(entry.row, entry.i));
    }
  }
  return { title, sections, scope };
}

/** The entries of a list without headings. */
export const plain = (rows: readonly ViewRow[]): SecEntry[] =>
  rows.map((row, i) => ({ row, i, y: 0 }));

export function ListMenu(props: {
  menu: Menu;
  /** The row the cursor is on. */
  cur: number;
  scroll: number;
  legend: Legend;
  /** "3/12" at the title's right. */
  counter?: boolean;
  /** At the title's right, such as what the dialog acts on. */
  note?: string;
  /** Sized to its rows, as a dialog is. */
  fit?: boolean;
}) {
  const count = () => props.menu.sections.reduce((n, section) => n + section.items.length, 0);
  return (
    <MenuView
      menu={props.menu}
      focus={String(props.cur)}
      scroll={props.scroll}
      legend={props.legend}
      counter={props.counter ? [props.cur + 1, count()] : undefined}
      note={props.note}
      fit={props.fit}
    />
  );
}
