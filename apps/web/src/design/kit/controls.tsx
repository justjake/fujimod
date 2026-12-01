/* The camera's controls beside a prototype's screen, for touch and mouse. */
import { For } from 'solid-js';

import type { Key } from './keys';

const HOLD_MS = 600;

function Control(props: {
  label: string;
  key: Key;
  hold?: Key;
  send: (key: Key) => void;
  wide?: boolean;
}) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let held = false;
  return (
    <button
      type="button"
      class={`flex h-[48px] items-center justify-center rounded-[12px] bg-[#2c2c2e] px-[10px] text-[16px] font-semibold tracking-[0.04em] text-white active:bg-[#48484a] ${props.wide ? 'col-span-2' : ''}`}
      aria-label={props.label}
      onPointerDown={() => {
        held = false;
        if (!props.hold) return;
        timer = setTimeout(() => {
          held = true;
          props.send(props.hold as Key);
        }, HOLD_MS);
      }}
      onPointerUp={() => clearTimeout(timer)}
      onPointerLeave={() => clearTimeout(timer)}
      onClick={() => {
        if (!held) props.send(props.key);
      }}
    >
      {props.label}
    </button>
  );
}

export function CameraControls(props: { send: (key: Key) => void }) {
  const pad: ([string, Key] | null)[] = [
    null,
    ['▲', 'up'],
    null,
    ['◀', 'left'],
    ['OK', 'ok'],
    ['▶', 'right'],
    null,
    ['▼', 'down'],
    null,
  ];
  const keys: [string, Key, Key?][] = [
    ['FRONT −', 'front-'],
    ['FRONT +', 'front+'],
    ['REAR −', 'rear-'],
    ['REAR +', 'rear+'],
    ['PUSH', 'rear-push'],
    ['Q', 'q'],
    ['Fn', 'fn'],
    ['AE-L', 'ael'],
    ['AF-L', 'afl'],
    ['ERASE', 'erase', 'erase-hold'],
    ['DISP/BACK', 'back'],
    ['PLAY', 'play'],
  ];
  return (
    <div class="flex flex-wrap items-start gap-[16px]">
      <div class="grid w-[168px] grid-cols-3 gap-[6px]">
        <For each={pad}>
          {(cell) =>
            cell ? <Control label={cell[0]} key={cell[1]} send={props.send} /> : <span />
          }
        </For>
      </div>
      <div class="grid w-[260px] grid-cols-3 gap-[6px]">
        <For each={keys}>
          {([label, key, hold]) => (
            <Control label={label} key={key} hold={hold} send={props.send} />
          )}
        </For>
      </div>
    </div>
  );
}
