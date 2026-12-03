/* Playback's screens as components. The engine keeps the logic, the
   transitions between screens and the touch handling: it builds a screen's
   model and mounts its component into the screen's view. Touch still finds
   rows and the shade outside a popup by their data attributes, so the
   components keep them. */
import { For, Show } from 'solid-js';
import { render, type JSX } from '@solidjs/web';

import { ICONS } from '../icons';

/** One row of a list: its label and, on the right, its value and chevron. */
export interface ViewRow {
  label: string;
  value?: string;
  cls?: string;
  dim?: boolean;
  noChev?: boolean;
}

/** Markup a screen still takes from the engine as HTML, such as the screen
 * behind a popup, until that screen is a component too. */
export function Html(props: { html: string }) {
  return <div style={{ display: 'contents' }} innerHTML={props.html} />;
}

/** A list's rows; the focused one is `cur`. */
export function Rows(props: {
  rows: readonly ViewRow[];
  cur: number;
  size?: number;
  /** The focus bar slides from the row it left. */
  slide?: boolean;
}) {
  return (
    <For each={props.rows}>
      {(row, i) => (
        <div
          data-i={i()}
          class={`row${i() === props.cur ? (props.slide ? ' f bmv' : ' f') : ''}${row.dim ? ' dim' : ''}`}
          style={props.size ? { 'font-size': `${props.size}px` } : undefined}
        >
          <span>{row.label}</span>
          <span class="val">
            <span class={row.cls ?? ''}>{row.value ?? ''}</span>
            <Show when={!row.noChev}>
              <Html html={ICONS.chev} />
            </Show>
          </span>
        </div>
      )}
    </For>
  );
}

/** A key and its action at the foot of a popup. */
function KeyAction(props: { cap: string; children: JSX.Element; end?: boolean }) {
  return (
    <div style={props.end ? { 'margin-left': 'auto' } : undefined}>
      <span class="k">{props.cap}</span>
      {props.children}
    </div>
  );
}

/** ERASE: what OK erases for the photo or group, over the screen it came
 * from. */
export interface EraseModel {
  view: 'erase';
  /** The screen behind, as the engine draws it. */
  behind: string;
  info: string;
  rows: readonly ViewRow[];
  cur: number;
  slide: boolean;
}

function EraseView(props: { model: EraseModel }) {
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
        }}
      >
        <div class="title" style={{ position: 'relative' }}>
          <div class="t">ERASE</div>
          <span style={{ 'font-size': '18px', color: '#a0a0a0' }}>{m().info}</span>
        </div>
        <Rows rows={m().rows} cur={m().cur} size={23} slide={m().slide} />
        <div
          style={{
            height: '44px',
            display: 'flex',
            'align-items': 'center',
            gap: '22px',
            padding: '0 20px',
            'font-size': '18px',
            color: '#ccc',
          }}
        >
          <KeyAction cap="OK">CONFIRM</KeyAction>
          <KeyAction cap="BACK" end>
            CANCEL
          </KeyAction>
        </div>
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

/** A screen the engine can mount as a component. */
export type ViewModel = EraseModel;
export type ComponentView = ViewModel['view'];
const COMPONENT_VIEWS: readonly string[] = ['erase'] satisfies ComponentView[];
export const isComponentView = (view: string): view is ComponentView =>
  COMPONENT_VIEWS.includes(view);

/** Mounts a screen into its view; the returned function unmounts it. */
export function mountView(el: HTMLElement, model: ViewModel): () => void {
  return render(() => <EraseView model={model} />, el);
}
