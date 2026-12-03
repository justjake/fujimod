/* STACK: a group's frames in a grid, the focused one ringed. */
import { For, Show } from 'solid-js';

import { ICONS } from '../icons';
import { Bar, Canvas, Html, Pg, Title } from './parts';

export interface StackFrame {
  /** Column and row cell, in pixels inside the grid. */
  x: number;
  y: number;
  /** The frame's picture, as the engine draws it. */
  scene: string;
  rejected: boolean;
  caption: string;
  key: boolean;
  mark: 'reject' | 'pick' | 'none';
}

export interface StackBody {
  label: string;
  time: string;
  cur: number;
  count: number;
  scroll: number;
  /** How far the grid moved since the last frame. */
  dy: number;
  frames: readonly StackFrame[];
  /** The focus ring: its cell and how far it moved since the last frame. */
  ring: { x: number; y: number; w: number; h: number; dx: number; dy: number } | null;
}

export interface StackModel {
  view: 'stack';
  /** Absent when there is no group to show. */
  body: StackBody | null;
}

const STACK_BAR = [
  ['OK', 'OPEN'],
  ['AE-L', 'PICK'],
  ['Fn', 'SET KEY'],
  ['Q', 'EDIT RAW'],
  ['AF-L', 'COMPARE'],
] as const;

export function StackView(props: { model: StackModel }) {
  return (
    <>
      <Canvas />
      <Show when={props.model.body}>
        {(b) => (
          <>
            <Title right={<Pg a={b().cur + 1} b={b().count} />}>
              <span style={{ display: 'inline-flex', 'align-items': 'center', gap: '10px' }}>
                <Html html={ICONS.stack('#ddd', 22)} />
                {`${b().label} · ${b().time}`}
              </span>
            </Title>
            <div
              style={{
                position: 'absolute',
                left: '0',
                top: '48px',
                width: '720px',
                height: '388px',
                overflow: 'hidden',
              }}
            >
              <div
                class={`sc${b().dy ? ' scrolly' : ''}`}
                style={{
                  ...(b().dy ? { '--dy': `${b().dy}px` } : {}),
                  position: 'absolute',
                  left: '20px',
                  top: `${14 - b().scroll}px`,
                  width: '680px',
                }}
              >
                <For each={b().frames}>
                  {(f, i) => (
                    <div
                      data-i={i()}
                      style={{
                        position: 'absolute',
                        left: `${f.x}px`,
                        top: `${f.y}px`,
                        width: '161px',
                        height: '107px',
                      }}
                    >
                      <div style={{ position: 'absolute', inset: 0, overflow: 'hidden' }}>
                        <Html html={f.scene} />
                        <Show when={f.rejected}>
                          <div
                            style={{
                              position: 'absolute',
                              inset: 0,
                              background: 'rgba(0,0,0,.45)',
                            }}
                          />
                        </Show>
                      </div>
                      <div class="fnum">{f.caption}</div>
                      <Show when={f.key}>
                        <div
                          style={{ position: 'absolute', left: '6px', top: '6px' }}
                          class="badge"
                        >
                          <Html html={ICONS.key()} />
                          <span>KEY</span>
                        </div>
                      </Show>
                      <div style={{ position: 'absolute', right: '6px', top: '6px' }}>
                        <Show when={f.mark !== 'none'} fallback={<div class="open k-round" />}>
                          <Show
                            when={f.mark === 'reject'}
                            fallback={<span class="pick k-round" innerHTML={ICONS.check()} />}
                          >
                            <span class="rej k-round" innerHTML={ICONS.x()} />
                          </Show>
                        </Show>
                      </div>
                    </div>
                  )}
                </For>
                <Show when={b().ring}>
                  {(r) => (
                    <div
                      class={`ring${r().dx || r().dy ? ' rmv' : ''}`}
                      style={{
                        left: `${r().x - 5}px`,
                        top: `${r().y - 5}px`,
                        right: 'auto',
                        bottom: 'auto',
                        width: `${r().w + 10}px`,
                        height: `${r().h + 10}px`,
                        '--fx': `${r().dx}px`,
                        '--fy': `${r().dy}px`,
                        'z-index': 3,
                      }}
                    />
                  )}
                </Show>
              </div>
            </div>
            <Bar items={STACK_BAR} />
          </>
        )}
      </Show>
    </>
  );
}
