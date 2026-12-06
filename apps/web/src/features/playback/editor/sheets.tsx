/* The editor's sheets and questions, drawn with the kit as the custom
   settings editor draws them: the frame's actions, SAVE TO and COPY FROM
   FRAME slide in as sheets over the editor, and APPLY C3? and SAVE TO C3?
   are asked as the camera asks. The keys stay with the editor's state. */
import { Show } from 'solid-js';

import type { Key } from '../../../design/kit/keys';
import { useScreen } from '../../../design/kit/screen';
import { MenuView, followFocus } from '../../../design/kit/menu';
import { QuestionView } from '../../../design/kit/question';
import type { Action, Legend, Menu, Question } from '../../../design/kit/terms';
import { CUSTOM_SLOTS } from '../types';
import { sheetArea, type Rect } from './screen';
import {
  answerCustomQuestion,
  copyFromSource,
  customQuestion,
  frameActions,
  runFrameAction,
  stateSavedRecipes,
  type PickerState,
  type UnifiedState,
} from './model';

/** The version being edited, by name: a shot's first version is AS SHOT. */
export const versionName = (s: UnifiedState, index: number) =>
  index === 0 && s.frame ? 'AS SHOT' : (s.versions?.[index]?.label ?? 'AS SHOT');

const row = (at: number) => `row:${at}`;

/** The sheet the editor's list is drawn as, with each row's action. */
export function editorSheet(s: UnifiedState, update: (s: UnifiedState) => void): Menu | undefined {
  const p = s.picker;
  if (!p) return undefined;
  const choose = (at: number, run: () => UnifiedState) => ({
    id: row(at),
    run: () => update(run()),
  });
  if (p.kind === 'frame-actions') {
    const rows = frameActions(s).map((r, at): Action => ({
      term: 'action',
      label: r.label,
      detail: r.detail,
      disabled: r.dim,
      follows: 'done',
      ...choose(at, () => runFrameAction(s, r)),
    }));
    const edits = rows.filter((_, at) => frameActions(s)[at].action.id !== 'from');
    const from = rows.filter((_, at) => frameActions(s)[at].action.id === 'from');
    return {
      title: `${s.frame?.name ?? ''} · ${versionName(s, s.activeVersion ?? 0)}`,
      sections: [{ items: edits }, ...(from.length ? [{ title: 'VARIANTS', items: from }] : [])],
    };
  }
  if (p.kind === 'save-to') {
    const saved = stateSavedRecipes(s);
    return {
      title: 'SAVE TO',
      sections: [
        {
          items: CUSTOM_SLOTS.map((slot, at): Action => ({
            term: 'action',
            label: slot,
            detail: saved.find((r) => r.slot === slot)?.name,
            follows: 'done',
            ...choose(at, () => ({
              ...s,
              picker: null,
              ask: { kind: 'save', slot, at: 1 },
            })),
          })),
        },
      ],
    };
  }
  if (p.kind === 'copy-frame') {
    return {
      title: 'COPY FROM FRAME',
      sections: [
        {
          items: (s.copySources ?? []).map((c, at): Action => ({
            term: 'action',
            label: c.name,
            detail: s.films.find((f) => f.id === c.filmId)?.name.toUpperCase(),
            follows: 'done',
            ...choose(at, () => copyFromSource({ ...s, picker: null }, at)),
          })),
        },
      ],
    };
  }
  return undefined;
}

/** OK only while a row that can be chosen has the focus. */
const sheetLegend = (choosable: boolean): Legend => [
  ...(choosable ? [{ cap: 'ok' as const, label: 'SELECT' }] : []),
  { cap: 'back', label: 'BACK' },
];

/** The sheet or question over the editor, if one is open. */
/** A sheet's place on the screen. */
export const areaStyle = (area: Rect) => ({
  left: `${area.x}px`,
  top: `${area.y}px`,
  width: `${area.w}px`,
  height: `${area.h}px`,
});

export function EditorSheets(props: { s: UnifiedState; update: (s: UnifiedState) => void }) {
  const screen = useScreen();
  let scroll = 0;
  const menu = () => editorSheet(props.s, props.update);
  const rows = () => menu()?.sections.flatMap((section) => section.items) ?? [];
  const run = (at: number) => {
    const item = rows()[at];
    if (item?.term === 'action' && !item.disabled) item.run();
  };
  const send = (key: Key) => {
    if (key === 'ok') run(props.s.picker?.at ?? 0);
    else if (key === 'back') props.update({ ...props.s, picker: null });
  };
  const question = (): Question | undefined => {
    const ask = props.s.ask;
    if (!ask) return undefined;
    const q = customQuestion(props.s, ask);
    return { ...q, answers: q.answers.map((a) => ({ ...a, run: () => {} })) };
  };
  return (
    <>
      <Show when={menu()}>
        {(m) => {
          const focus = () => row(props.s.picker?.at ?? 0);
          return (
            <div
              class="k-layer"
              onClick={(event) => {
                if (event.target === event.currentTarget) send('back');
              }}
            >
              <div class="k-sheet" style={areaStyle(sheetArea(screen()))}>
                <MenuView
                  menu={m()}
                  focus={focus()}
                  scroll={(scroll = followFocus(m(), focus(), scroll))}
                  legend={sheetLegend(
                    (() => {
                      const item = rows()[props.s.picker?.at ?? -1];
                      return item?.term === 'action' && !item.disabled;
                    })(),
                  )}
                  send={send}
                  tap={(id) => run(Number(id.slice('row:'.length)))}
                  scrolled={(to) => (scroll = to)}
                />
              </div>
            </div>
          );
        }}
      </Show>
      <Show when={question()}>
        {(q) => (
          <div class="k-layer">
            <div class="k-scrim" />
            <div class="k-dialog">
              <QuestionView
                question={q()}
                focus={props.s.ask?.at ?? 0}
                tap={(at) => props.update(answerCustomQuestion(props.s, at))}
              />
            </div>
          </div>
        )}
      </Show>
    </>
  );
}

type SheetKind = 'frame-actions' | 'save-to' | 'copy-frame';
const SHEET_KINDS: readonly string[] = ['frame-actions', 'save-to', 'copy-frame'];

/** The editor's open list when it is drawn beside its row rather than as a sheet. */
export function besideRow(s: UnifiedState) {
  const p = s.picker;
  return p && !SHEET_KINDS.includes(p.kind)
    ? (p as Exclude<PickerState, { kind: SheetKind }>)
    : null;
}

/** A sheet is over the editor: the editor steps back under it. */
export const sheetOpen = (s: UnifiedState) => Boolean(editorSheet(s, () => {}));
