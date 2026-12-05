/* A prototype's rear controls, drawn with the emulator's own control faces and
   arranged by a device panel. Each control a prototype answers sends that
   prototype's key; the rest are left out. */
import { For, Match, Show, Switch } from 'solid-js';
import type { JSX } from '@solidjs/web';
import type { PhysicalControls } from 'fujimod';
import { ControlFace, KeyFace } from '@fujimod/emulator-ui/ui/control-faces';
import { panelMarking } from '@fujimod/emulator-ui/ui/control-part';
import type { ControlNode } from '@fujimod/emulator-ui/ui/layout';

import './camera-back.css';

const HOLD_MS = 600;

/** What a control sends: a key, and a key for a hold. */
export interface Binding<K extends string> {
  key: K;
  hold?: K;
}

interface BackProps<K extends string> {
  /** The device panel's nodes for the body's back. */
  layout: readonly ControlNode[];
  /** The body's catalog controls, which name and mark them; without them, each
   * control is named by what the panel prints on it. */
  controls?: PhysicalControls;
  /** Panel input ids (`selector.up`, `delete_button`) to what they send. */
  bindings: Readonly<Record<string, Binding<K>>>;
  send: (key: K) => void;
  /** An extra class for the part bound to a key, such as a highlight. */
  mark?: (key: K) => string | undefined;
}

/** One pressable part: a tap sends its key, a hold its held key. */
function Press<K extends string>(props: {
  binding: Binding<K>;
  label: string;
  class: string;
  send: (key: K) => void;
  mark?: (key: K) => string | undefined;
  children: JSX.Element;
}) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let held = false;
  return (
    <button
      type="button"
      class={[props.class, props.mark?.(props.binding.key)].filter(Boolean).join(' ')}
      data-key={props.binding.key}
      aria-label={props.label}
      onPointerDown={() => {
        held = false;
        const hold = props.binding.hold;
        if (!hold) return;
        timer = setTimeout(() => {
          held = true;
          props.send(hold);
        }, HOLD_MS);
      }}
      onPointerUp={() => clearTimeout(timer)}
      onPointerCancel={() => clearTimeout(timer)}
      onPointerLeave={() => clearTimeout(timer)}
      onContextMenu={(event) => event.preventDefault()}
      onClick={() => {
        if (!held) props.send(props.binding.key);
      }}
    >
      {props.children}
    </button>
  );
}

/** Whether a node, or anything in it, is bound. */
function bound(node: ControlNode, bindings: Readonly<Record<string, unknown>>): boolean {
  if (node.id && bindings[node.id]) return true;
  if (Object.values(node.bindings ?? {}).some((id) => bindings[id])) return true;
  return (node.children ?? []).some((child) => bound(child, bindings));
}

/** A control's name: the catalog's, else what the panel prints on it. */
const controlName = (controls: PhysicalControls | undefined, id: string, printed?: string) =>
  controls?.controls[id.split('.')[0]!]?.name ?? printed ?? id;

/** One key of a rocker or pad, pressing the control its slot binds. */
function SlotKey<K extends string>(
  props: BackProps<K> & {
    slots: Record<string, string>;
    /** What the cluster prints, such as REAR DIAL. */
    printed?: string;
    action: string;
    class: string;
    children: JSX.Element;
  },
) {
  const id = () =>
    props.slots[
      { decrease: 'left', increase: 'right', press: 'center' }[props.action] ?? props.action
    ];
  const binding = () => {
    const slotId = id();
    return slotId ? props.bindings[slotId] : undefined;
  };
  return (
    <Show when={binding()} fallback={<span class={props.class}>{props.children}</span>}>
      {(bound) => (
        <Press
          binding={bound()}
          label={`${controlName(props.controls, id()!, props.printed)} ${props.action}`}
          class={props.class}
          send={props.send}
          mark={props.mark}
        >
          {props.children}
        </Press>
      )}
    </Show>
  );
}

function BackNode<K extends string>(props: BackProps<K> & { node: ControlNode }) {
  const label = (id: string) =>
    controlName(props.controls, id, props.node.face?.join(' ') ?? props.node.icon);
  /* Two dials look alike; each says which it is. */
  const caption = () => {
    if (props.node.caption) return props.node.caption;
    if (props.node.kind !== 'command') return undefined;
    const id = props.node.bindings?.center?.split('.')[0];
    return id ? props.controls?.controls[id]?.short_name : undefined;
  };
  const renderKey =
    (slots: Record<string, string>) =>
    (action: string, className: string, content: JSX.Element) => (
      <SlotKey
        {...props}
        slots={slots}
        printed={caption() ?? props.node.face?.join(' ')}
        action={action}
        class={className}
      >
        {content}
      </SlotKey>
    );
  return (
    <Show when={bound(props.node, props.bindings)}>
      <Switch>
        <Match
          when={
            props.node.kind === 'command' ||
            props.node.kind === 'rocker' ||
            props.node.kind === 'dpad'
          }
        >
          <div class="camera-back-cluster">
            <Show when={caption()}>
              <div class="camera-back-caption">{caption()}</div>
            </Show>
            <ControlFace
              part={{
                kind:
                  props.node.kind === 'dpad'
                    ? 'pad'
                    : props.node.kind === 'command'
                      ? 'command'
                      : 'rocker',
                marking: panelMarking(
                  props.controls,
                  props.node.bindings?.center ?? props.node.bindings?.up ?? '',
                  props.node,
                ),
              }}
              size="panel"
              renderKey={renderKey(props.node.bindings ?? {})}
            />
          </div>
        </Match>
        <Match when={props.node.kind === 'control' && props.node.id}>
          {(id) => (
            <Press
              binding={props.bindings[id()]}
              label={label(id())}
              class="camera-back-key"
              send={props.send}
              mark={props.mark}
            >
              <KeyFace
                part={{ kind: 'key', marking: panelMarking(props.controls, id(), props.node) }}
                size="panel"
                hint={props.node.hint}
              />
            </Press>
          )}
        </Match>
        <Match when={props.node.children}>
          <div class={`camera-back-${props.node.kind} camera-back-${props.node.className ?? ''}`}>
            <For each={props.node.children}>{(child) => <BackNode {...props} node={child} />}</For>
          </div>
        </Match>
      </Switch>
    </Show>
  );
}

export function CameraBack<K extends string>(props: BackProps<K>) {
  return (
    <div class="camera-back">
      <For each={props.layout}>{(node) => <BackNode {...props} node={node} />}</For>
    </div>
  );
}
