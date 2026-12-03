/* A drawer: one row of tools, each an icon over its name, risen from the
   bottom edge over the picture it acts on. ◀▶ move along the tools and OK
   uses one; a tool that is on (a pick, a reject, protection) shows it. */
import { For, Match, Show, Switch } from 'solid-js';
import type { JSX } from '@solidjs/web';

import type { Key } from './keys';
import { LegendBar } from './pieces';
import type { Legend, Menu } from './terms';

export type ToolIcon =
  | 'pick'
  | 'rating'
  | 'protect'
  | 'reject'
  | 'edit'
  | 'versions'
  | 'resize'
  | 'recipe'
  | 'send'
  | 'still'
  | 'trim'
  | 'menu';

export interface Tool {
  id: string;
  label: string;
  icon: ToolIcon;
  /** On, for a tool that toggles. */
  on?: boolean;
  /** The stars, for RATING. */
  stars?: number;
  disabled?: boolean;
}

const STROKE = {
  fill: 'none',
  stroke: 'currentColor',
  'stroke-width': '2',
  'stroke-linecap': 'round',
  'stroke-linejoin': 'round',
} as const;

const STAR = 'M12 2.6l2.9 6 6.6.9-4.8 4.6 1.2 6.5L12 17.5l-5.9 3.1 1.2-6.5L2.5 9.5l6.6-.9z';

const ICONS: Record<ToolIcon, () => JSX.Element> = {
  pick: () => (
    <>
      <circle cx="12" cy="12" r="9.5" />
      <path d="M7.5 12.5l3 3 6-6.5" />
    </>
  ),
  rating: () => <path d={STAR} />,
  protect: () => (
    <>
      <rect x="5" y="10.5" width="14" height="10" rx="1.5" />
      <path d="M8 10.5V7.5a4 4 0 0 1 8 0v3" />
    </>
  ),
  reject: () => (
    <>
      <circle cx="12" cy="12" r="9.5" />
      <path d="M8.5 8.5l7 7M15.5 8.5l-7 7" />
    </>
  ),
  edit: () => (
    <>
      <path d="M4 6.5h16M4 12h16M4 17.5h16" />
      <circle cx="9" cy="6.5" r="2" fill="currentColor" />
      <circle cx="15" cy="12" r="2" fill="currentColor" />
      <circle cx="10.5" cy="17.5" r="2" fill="currentColor" />
    </>
  ),
  versions: () => (
    <>
      <rect x="3.5" y="8" width="13" height="12" rx="1.5" />
      <path d="M7 4.5h13.5v12" />
    </>
  ),
  resize: () => (
    <>
      <rect x="3.5" y="3.5" width="17" height="17" rx="1.5" />
      <path d="M9 15l6-6M10.5 9H15v4.5" />
    </>
  ),
  recipe: () => (
    <>
      <rect x="3.5" y="5" width="17" height="14" rx="1.5" />
      <path d="M14.5 9.6a3.4 3.4 0 1 0 0 4.8" />
    </>
  ),
  send: () => (
    <>
      <rect x="6.5" y="2.5" width="11" height="19" rx="2" />
      <path d="M12 15V7.5M9 10.5l3-3 3 3" />
    </>
  ),
  still: () => (
    <>
      <rect x="3.5" y="5.5" width="17" height="13" rx="1.5" />
      <circle cx="12" cy="12" r="3.2" />
    </>
  ),
  trim: () => (
    <>
      <circle cx="6.5" cy="17" r="2.6" />
      <circle cx="17.5" cy="17" r="2.6" />
      <path d="M8.4 15.2L17 4M15.6 15.2L7 4" />
    </>
  ),
  menu: () => <path d="M4 7h16M4 12h16M4 17h16" />,
};

export function ToolGlyph(props: { icon: ToolIcon; size?: number }) {
  return (
    <svg
      width={props.size ?? 30}
      height={props.size ?? 30}
      viewBox="0 0 24 24"
      aria-hidden="true"
      {...STROKE}
    >
      {ICONS[props.icon]()}
    </svg>
  );
}

export function DrawerView(props: {
  title: string;
  scope?: Menu['scope'];
  tools: Tool[];
  focus: number;
  /** RATING is open: the stars stand in for the tools. */
  rating?: number;
  legend: Legend;
  send?: (key: Key) => void;
  tap: (index: number) => void;
  tapStar: (stars: number) => void;
  tapScope?: (index: number) => void;
}) {
  return (
    <div class="k-drawer" role="menu" aria-label={props.title}>
      <div class="k-drawer-head">
        <span class="k-title-text">{props.title}</span>
        <Show when={props.scope}>
          {(scope) => (
            <span class="k-scope">
              <For each={scope().names}>
                {(name, i) => (
                  <span
                    data-scope={i()}
                    data-on={i() === scope().index ? '' : undefined}
                    onClick={() => props.tapScope?.(i())}
                  >
                    {name}
                  </span>
                )}
              </For>
            </span>
          )}
        </Show>
      </div>
      <Switch>
        <Match when={props.rating !== undefined}>
          <div class="k-drawer-stars" role="radiogroup" aria-label="RATING">
            <For each={[1, 2, 3, 4, 5]}>
              {(n) => (
                <button
                  type="button"
                  class="k-drawer-star"
                  role="radio"
                  aria-checked={n === props.rating ? 'true' : 'false'}
                  aria-label={`${n} of 5`}
                  data-star={n}
                  data-on={n <= (props.rating ?? 0) ? '' : undefined}
                  onClick={() => props.tapStar(n)}
                >
                  <svg width="40" height="40" viewBox="0 0 24 24" aria-hidden="true">
                    <path
                      d={STAR}
                      fill={n <= (props.rating ?? 0) ? 'currentColor' : 'none'}
                      stroke="currentColor"
                      stroke-width="1.5"
                    />
                  </svg>
                </button>
              )}
            </For>
          </div>
        </Match>
        <Match when={props.rating === undefined}>
          <div class="k-drawer-tools">
            <For each={props.tools}>
              {(tool, i) => (
                <button
                  type="button"
                  class="k-drawer-tool"
                  role="menuitem"
                  aria-label={tool.label}
                  data-i={i()}
                  data-icon={tool.icon}
                  data-focus={i() === props.focus ? '' : undefined}
                  data-on={tool.on ? '' : undefined}
                  disabled={tool.disabled}
                  onClick={() => props.tap(i())}
                >
                  <Show when={tool.stars} fallback={<ToolGlyph icon={tool.icon} />}>
                    {(stars) => (
                      /* A rated frame: the star filled, its count inside. */
                      <svg width="30" height="30" viewBox="0 0 24 24" aria-hidden="true">
                        <path d={STAR} fill="currentColor" />
                        <text
                          x="12"
                          y="15.2"
                          text-anchor="middle"
                          font-size="8.5"
                          font-weight="700"
                          fill="var(--k-page)"
                        >
                          {stars()}
                        </text>
                      </svg>
                    )}
                  </Show>
                  <span class="k-drawer-label">{tool.label}</span>
                </button>
              )}
            </For>
          </div>
        </Match>
      </Switch>
      <LegendBar legend={props.legend} send={props.send} />
    </div>
  );
}
