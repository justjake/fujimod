/* GROUP ACTIONS: what can be done to a whole group. Drawn as a sheet over
 * the screen it opened from (the Q drawer), or as its own page. The group
 * card and the key frame's stack are not terms of the kit: they read the
 * theme's values themselves. */
import { Match, Show, Switch } from 'solid-js';

import { PhotoMark } from '../../../design/kit/pieces';
import type { Legend, Menu } from '../../../design/kit/terms';

import { ICONS } from '../icons';

import { ListMenu, menuOf, plain } from './lists';
import { Canvas, Html, type SecEntry, type ViewRow } from './parts';

/** The group, as both layouts summarize it. */
export interface ActionsGroup {
  label: string;
  frames: number;
  time: string;
  picked: number;
  rejected: number;
}

export interface ActionsDrawer {
  layout: 'drawer';
  /** The screen behind, as the engine draws it. */
  behind: string;
  /** The frame number shown over the picture, when it is not covered. */
  fno: string | null;
  /** The group card sits above the foot bar of the stack behind. */
  aboveBar: boolean;
  /** One frame can be acted on instead: the FRAME and GROUP switch. */
  hasSwitch: boolean;
  group: ActionsGroup;
  cur: number;
  entries: readonly SecEntry[];
  scroll: number;
}

export interface ActionsPage {
  layout: 'page';
  group: ActionsGroup;
  /** The key frame's picture, as the engine draws it, and its number. */
  scene: string;
  keyNo: string;
  rows: readonly ViewRow[];
  cur: number;
  scroll: number;
}

export interface ActionsModel {
  view: 'actions';
  /** Absent when there is no group to act on. */
  body: ActionsDrawer | ActionsPage | null;
}

const LEGEND: Legend = [
  { cap: 'ok', label: 'SELECT' },
  { cap: 'back', label: 'BACK' },
];

/** What the drawer acts on: the group, or one frame of it. */
const GROUP_SCOPE: Menu['scope'] = { names: ['FRAME', 'GROUP'], index: 1, set: () => {} };

function Marks(props: { group: ActionsGroup; rejects: string }) {
  return (
    <>
      <span style={{ display: 'inline-flex', 'align-items': 'center', gap: '6px' }}>
        <PhotoMark mark="pick" />
        {`${props.group.picked} PICKED`}
      </span>
      <span style={{ display: 'inline-flex', 'align-items': 'center', gap: '6px' }}>
        <PhotoMark mark="reject" />
        {`${props.group.rejected} ${props.rejects}`}
      </span>
    </>
  );
}

function Drawer(props: { d: ActionsDrawer }) {
  const d = () => props.d;
  return (
    <>
      <Html html={d().behind} />
      <div class="abs shade" data-t="out" style={{ inset: 0 }} />
      <Show when={d().fno}>
        <div class="abs ov" style={{ left: '20px', top: '14px', 'font-size': '22px' }}>
          {d().fno}
        </div>
      </Show>
      <div
        class="abs gcard"
        style={{
          left: '16px',
          bottom: `${d().aboveBar ? 54 : 18}px`,
          width: '248px',
          padding: '12px 14px',
          'box-sizing': 'border-box',
          display: 'flex',
          'flex-direction': 'column',
          gap: '6px',
          'font-size': '17px',
        }}
      >
        <div style={{ display: 'flex', 'align-items': 'center', gap: '8px', 'font-size': '19px' }}>
          <Html html={ICONS.stack('currentColor', 17)} />
          <span
            style={{ overflow: 'hidden', 'text-overflow': 'ellipsis', 'white-space': 'nowrap' }}
          >
            {d().group.label}
          </span>
        </div>
        <div class="muted">{`${d().group.frames} FRAMES · ${d().group.time}`}</div>
        <div style={{ display: 'flex', 'align-items': 'center', gap: '14px', 'margin-top': '2px' }}>
          <Marks group={d().group} rejects="REJ" />
        </div>
      </div>
      <div class="abs pb-sheet" style={{ width: '440px' }}>
        <ListMenu
          menu={menuOf(
            d().hasSwitch ? 'ACTIONS' : 'THIS GROUP',
            d().entries,
            d().hasSwitch ? GROUP_SCOPE : undefined,
          )}
          cur={d().cur}
          scroll={d().scroll}
          legend={LEGEND}
          counter
        />
      </div>
    </>
  );
}

function Page(props: { p: ActionsPage }) {
  const p = () => props.p;
  return (
    <>
      <Canvas />
      <div
        class="abs info-side"
        style={{
          left: 0,
          top: 0,
          width: '260px',
          height: '480px',
          padding: '66px 18px 0 20px',
          'box-sizing': 'border-box',
          display: 'flex',
          'flex-direction': 'column',
          gap: '14px',
        }}
      >
        <div style={{ position: 'relative', width: '222px', height: '148px' }}>
          <div
            style={{
              position: 'absolute',
              left: '8px',
              top: '-8px',
              width: '206px',
              height: '148px',
              background: 'var(--k-track)',
            }}
          />
          <div
            style={{
              position: 'absolute',
              left: '4px',
              top: '-4px',
              width: '214px',
              height: '148px',
              background: 'var(--k-ink-dim)',
            }}
          />
          <div style={{ position: 'absolute', inset: 0, overflow: 'hidden' }}>
            <Html html={p().scene} />
          </div>
          <div style={{ position: 'absolute', left: '6px', top: '6px' }} class="badge">
            <Html html={ICONS.key()} />
            <span>{`KEY ${p().keyNo}`}</span>
          </div>
        </div>
        <div
          style={{ display: 'flex', 'flex-direction': 'column', gap: '6px', 'font-size': '19px' }}
        >
          <div>{p().group.label}</div>
          <div class="muted">{`${p().group.frames} FRAMES · ${p().group.time}`}</div>
          <div
            style={{ display: 'flex', 'align-items': 'center', gap: '8px', 'margin-top': '6px' }}
          >
            <PhotoMark mark="pick" />
            <span>{`${p().group.picked} PICKED`}</span>
          </div>
          <div style={{ display: 'flex', 'align-items': 'center', gap: '8px' }}>
            <PhotoMark mark="reject" />
            <span>{`${p().group.rejected} REJECTS`}</span>
          </div>
        </div>
      </div>
      <div class="abs" style={{ left: '260px', top: 0, width: '460px', height: '480px' }}>
        <ListMenu
          menu={menuOf('GROUP ACTIONS', plain(p().rows))}
          cur={p().cur}
          scroll={p().scroll}
          legend={LEGEND}
          counter
        />
      </div>
    </>
  );
}

export function ActionsView(props: { model: ActionsModel }) {
  return (
    <Show when={props.model.body} fallback={<Canvas />}>
      {(b) => (
        <Switch>
          <Match when={b().layout === 'drawer' && (b() as ActionsDrawer)}>
            {(d) => <Drawer d={d()} />}
          </Match>
          <Match when={b().layout === 'page' && (b() as ActionsPage)}>
            {(p) => <Page p={p()} />}
          </Match>
        </Switch>
      )}
    </Show>
  );
}
