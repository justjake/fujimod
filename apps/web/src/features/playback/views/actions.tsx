/* GROUP ACTIONS: what can be done to a whole group. Drawn as a side panel
 * over the screen it opened from (the Q drawer), or as its own page. */
import { Match, Show, Switch } from 'solid-js';

import { ICONS } from '../icons';
import {
  Canvas,
  Html,
  Pg,
  QScope,
  Rows,
  ScrollPane,
  SecRows,
  Title,
  type SecEntry,
  type ViewRow,
} from './parts';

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
  /** The panel sits over the info text and is opaque. */
  opaque: boolean;
  /** The group card sits above the foot bar of the stack behind. */
  aboveBar: boolean;
  /** One frame can be acted on instead: the FRAME and GROUP switch. */
  hasSwitch: boolean;
  group: ActionsGroup;
  cur: number;
  count: number;
  entries: readonly SecEntry[];
  scroll: number;
  /** How far the list moved since the last frame. */
  dy: number;
  slide: boolean;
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
  dy: number;
  slide: boolean;
}

export interface ActionsModel {
  view: 'actions';
  /** Absent when there is no group to act on. */
  body: ActionsDrawer | ActionsPage | null;
}

function Pick(props: { size?: number; check: string }) {
  return (
    <span
      class="pick"
      style={props.size ? { width: `${props.size}px`, height: `${props.size}px` } : undefined}
      innerHTML={props.check}
    />
  );
}

function Rej(props: { size?: number; x: string }) {
  return (
    <span
      class="rej"
      style={props.size ? { width: `${props.size}px`, height: `${props.size}px` } : undefined}
      innerHTML={props.x}
    />
  );
}

function Drawer(props: { d: ActionsDrawer }) {
  const d = () => props.d;
  return (
    <>
      <Html html={d().behind} />
      <div class="abs shade" data-t="out" style={{ inset: 0, background: 'rgba(0,0,0,.42)' }} />
      <Show when={d().fno}>
        <div class="abs ov" style={{ left: '20px', top: '14px', 'font-size': '22px' }}>
          {d().fno}
        </div>
      </Show>
      <div
        class={`abs gcard${d().opaque ? ' popup' : ''}`}
        style={{
          left: '16px',
          bottom: `${d().aboveBar ? 54 : 18}px`,
          width: '248px',
          background: d().opaque ? '#181818' : 'rgba(18,18,18,.88)',
          border: '1px solid #3a3a3a',
          'border-radius': '6px',
          padding: '12px 14px',
          'box-sizing': 'border-box',
          display: 'flex',
          'flex-direction': 'column',
          gap: '6px',
          'font-size': '17px',
        }}
      >
        <div style={{ display: 'flex', 'align-items': 'center', gap: '8px', 'font-size': '19px' }}>
          <Html html={ICONS.stack('#fff', 17)} />
          <span
            style={{ overflow: 'hidden', 'text-overflow': 'ellipsis', 'white-space': 'nowrap' }}
          >
            {d().group.label}
          </span>
        </div>
        <div class="muted">{`${d().group.frames} FRAMES · ${d().group.time}`}</div>
        <div style={{ display: 'flex', 'align-items': 'center', gap: '14px', 'margin-top': '2px' }}>
          <span style={{ display: 'inline-flex', 'align-items': 'center', gap: '6px' }}>
            <Pick size={18} check={ICONS.check('#fff', 11)} />
            {`${d().group.picked} PICKED`}
          </span>
          <span style={{ display: 'inline-flex', 'align-items': 'center', gap: '6px' }}>
            <Rej size={18} x={ICONS.x(10)} />
            {`${d().group.rejected} REJ`}
          </span>
        </div>
      </div>
      <div
        class={`abs panel side${d().opaque ? ' popup' : ''}`}
        style={{
          right: 0,
          top: 0,
          width: '440px',
          height: '480px',
          background: d().opaque ? '#1b1b1b' : 'rgba(27,27,27,.95)',
          'border-left': '1px solid #2c2c2c',
        }}
      >
        <Title right={<Pg a={d().cur + 1} b={d().count} />}>
          <QScope active="group" hasSwitch={d().hasSwitch} label="THIS GROUP" />
        </Title>
        <ScrollPane width={440} height={432} scroll={d().scroll} dy={d().dy}>
          <SecRows entries={d().entries} cur={d().cur} width={440} size={24} slide={d().slide} />
        </ScrollPane>
      </div>
    </>
  );
}

function Page(props: { p: ActionsPage }) {
  const p = () => props.p;
  return (
    <>
      <Canvas />
      <Title right={<Pg a={p().cur + 1} b={p().rows.length} />}>GROUP ACTIONS</Title>
      <div
        class="abs info-side"
        style={{
          left: 0,
          top: '48px',
          width: '260px',
          height: '432px',
          'border-right': '1px solid #2c2c2c',
          padding: '18px 18px 0 20px',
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
              background: '#3b3b3b',
            }}
          />
          <div
            style={{
              position: 'absolute',
              left: '4px',
              top: '-4px',
              width: '214px',
              height: '148px',
              background: '#5a5a5a',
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
            <Pick check={ICONS.check()} />
            <span>{`${p().group.picked} PICKED`}</span>
          </div>
          <div style={{ display: 'flex', 'align-items': 'center', gap: '8px' }}>
            <Rej x={ICONS.x()} />
            <span>{`${p().group.rejected} REJECTS`}</span>
          </div>
        </div>
      </div>
      <div
        class="abs"
        style={{ left: '260px', top: '48px', width: '460px', height: '432px', overflow: 'hidden' }}
      >
        <div
          class={`sc${p().dy ? ' scrolly' : ''}`}
          style={{
            ...(p().dy ? { '--dy': `${p().dy}px` } : {}),
            position: 'absolute',
            left: '0',
            top: `${-p().scroll}px`,
            width: '460px',
          }}
        >
          <Rows rows={p().rows} cur={p().cur} size={24} slide={p().slide} />
        </div>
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
