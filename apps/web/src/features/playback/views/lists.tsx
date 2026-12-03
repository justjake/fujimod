/* A list the engine keeps the cursor of, declared as the kit's Menu. The
   engine resolves keys and taps itself, so the terms' callbacks do nothing;
   touch finds a row by the `data-i` the kit draws. */
import { MenuView } from '../../../design/kit/menu';
import type { Action, Legend, Menu, Section } from '../../../design/kit/terms';

import type { SecEntry, ViewRow } from './parts';

const nothing = () => {};

/** A row of a list as an Action. */
export function rowAction(row: ViewRow, i: number): Action {
  const marked = row.icon !== undefined && row.icon !== '';
  return {
    term: 'action',
    id: String(i),
    label: row.label,
    detail: row.value || undefined,
    follows: row.noChev ? 'done' : 'opens',
    checked: marked,
    quiet: row.cls === 'muted',
    warns: row.cls === 'danger',
    current: row.check,
    disabled: row.dim,
    run: nothing,
  };
}

/** A list's headings and rows as a Menu; a row's id is its index. */
export function menuOf(
  title: string,
  entries: readonly SecEntry[],
  extra?: Pick<Menu, 'badge' | 'scope'>,
): Menu {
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
  return { title, sections, ...extra };
}

/** The entries of a list without headings. */
export const plain = (rows: readonly ViewRow[]): SecEntry[] =>
  rows.map((row, i) => ({ row, i, y: 0 }));

export function ListMenu(props: {
  menu: Menu;
  /** The row the cursor is on. */
  cur: number;
  scroll?: number;
  /** How far the rows moved since the last drawing. */
  dy?: number;
  /** The cursor's bar slides from the row it left. */
  slide?: boolean;
  legend?: Legend;
  /** The position at the title's right: 3 of 12. */
  counter?: number;
  /** At the title's right, such as what a dialog acts on. */
  note?: string;
  /** Sized to its rows, as a dialog is. */
  fit?: boolean;
}) {
  return (
    <MenuView
      menu={props.menu}
      focus={String(props.cur)}
      scroll={props.scroll ?? 0}
      eased={props.dy}
      moved={props.slide}
      legend={props.legend ?? []}
      counter={props.counter ? [props.cur + 1, props.counter] : undefined}
      note={props.note}
      fit={props.fit}
      still
    />
  );
}
