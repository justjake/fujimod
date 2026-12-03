import { For, Show } from 'solid-js';

import { designLook, isMenuLook } from './looks';
import { VALUE } from './materials';

export interface ConfirmationAction {
  label: string;
}

/** A confirmation over the screen. In the Fujimod look it is the camera's own: a title bar in
 * the menu's color, the message on a light plate and dark choices under it, the cursor the
 * menu's bar and stripe. In the other looks it is the fly-out's surface with the look's title
 * and cursor. */
export function Confirmation(props: {
  title: string;
  message?: string;
  actions: readonly ConfirmationAction[];
  focused: number;
  dark?: boolean;
  onSelect: (index: number) => void;
  onCancel?: () => void;
}) {
  const camera = () => !props.dark && isMenuLook(designLook().look);
  return (
    <div
      class="absolute inset-0 z-40 flex items-center justify-center"
      style={{ background: 'rgba(0, 0, 0, 0.62)' }}
      onClick={() => props.onCancel?.()}
    >
      <Show
        when={camera()}
        fallback={
          <div
            class="flex w-[410px] flex-col overflow-hidden rounded-[12px] p-[1px]"
            style={{
              background: 'var(--m-popup)',
              'box-shadow': 'var(--m-popup-edge), 0 18px 40px rgba(0, 0, 0, 0.72)',
            }}
            onClick={(e) => e.stopPropagation()}
          >
            <div
              class={`flex h-[40px] items-center px-[16px] font-medium tracking-[0.04em] text-white ${VALUE}`}
              style={{
                background: 'var(--m-title)',
                'box-shadow': 'inset 0 -1px 0 var(--m-separator)',
              }}
            >
              {props.title}
            </div>
            <Show when={props.message}>
              <div
                class="px-[16px] py-[12px] text-[17px] leading-[1.35] text-white/80"
                style={{
                  'text-transform': 'none',
                  'text-wrap': 'balance',
                  'box-shadow': 'inset 0 -1px 0 var(--m-separator)',
                }}
              >
                {props.message}
              </div>
            </Show>
            <div class="flex flex-col">
              <For each={props.actions}>
                {(action, i) => {
                  const active = () => props.focused === i();
                  return (
                    <button
                      type="button"
                      class={`flex h-[40px] w-full items-center px-[16px] text-left tracking-[0.03em] ${VALUE}`}
                      style={{
                        background: active() ? 'var(--m-cursor)' : 'transparent',
                        'box-shadow':
                          [
                            active() ? 'var(--m-cursor-edge)' : '',
                            i() > 0 ? 'inset 0 1px 0 var(--m-separator)' : '',
                          ]
                            .filter(Boolean)
                            .join(', ') || 'none',
                        color: active() ? '#fff' : 'rgb(255 255 255 / 0.88)',
                      }}
                      onClick={() => props.onSelect(i())}
                    >
                      {action.label}
                    </button>
                  );
                }}
              </For>
            </div>
          </div>
        }
      >
        <div
          class="flex w-[420px] flex-col pb-[8px]"
          style={{ background: '#c8c8c8', 'box-shadow': '0 16px 44px rgba(0, 0, 0, 0.75)' }}
          onClick={(e) => e.stopPropagation()}
        >
          <div
            class="flex h-[44px] items-center px-[16px] text-[22px] leading-none font-medium tracking-[0.03em] text-white"
            style={{ background: 'var(--m-accent)' }}
          >
            {props.title}
          </div>
          <Show when={props.message}>
            <div
              class="px-[16px] pt-[11px] pb-[13px] text-[19px] leading-[1.35] text-[#111]"
              style={{
                background: '#e4e4e4',
                'text-transform': 'none',
                'text-wrap': 'balance',
                'box-shadow': 'inset 0 0 0 1px var(--m-accent)',
              }}
            >
              {props.message}
            </div>
          </Show>
          <For each={props.actions}>
            {(action, i) => {
              const active = () => props.focused === i();
              return (
                <button
                  type="button"
                  class={`mx-[8px] mt-[6px] flex h-[40px] items-center px-[16px] text-left tracking-[0.03em] text-white ${VALUE}`}
                  style={{
                    background: active() ? '#3a3a3c' : '#1c1c1c',
                    'box-shadow': active() ? 'inset 0 0 0 2px #fff' : 'none',
                  }}
                  onClick={() => props.onSelect(i())}
                >
                  {action.label}
                </button>
              );
            }}
          </For>
        </div>
      </Show>
    </div>
  );
}
