/* GROUP ACTIONS: what can be done to a whole group, in a side panel over the
 * screen it opened from (the Q drawer). */
import { Show } from 'solid-js';

import { ICONS } from '../icons';
import { ListMenu, menuOf } from './lists';
import { Canvas, Html, type SecEntry } from './parts';

/** The group, as both layouts summarize it. */
export interface ActionsGroup {
  label: string;
  frames: number;
  time: string;
  picked: number;
  rejected: number;
}

export interface ActionsDrawer {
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

export interface ActionsModel {
  view: 'actions';
  /** Absent when there is no group to act on. */
  body: ActionsDrawer | null;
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
          '--pb-row': '24px',
          '--pb-width': '440px',
        }}
      >
        <ListMenu
          menu={menuOf('THIS GROUP', d().entries, {
            badge: 'Q',
            scope: d().hasSwitch
              ? { names: ['FRAME', 'GROUP'], index: 1, set: () => {} }
              : undefined,
          })}
          cur={d().cur}
          scroll={d().scroll}
          dy={d().dy}
          slide={d().slide}
          counter={d().count}
        />
      </div>
    </>
  );
}

export function ActionsView(props: { model: ActionsModel }) {
  return (
    <Show when={props.model.body} fallback={<Canvas />}>
      {(d) => <Drawer d={d()} />}
    </Show>
  );
}
