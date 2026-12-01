/* The stack of screens every prototype shares: presenting and dismissing
   sheets, dialogs and panels with their motion, the one Notice, and keys
   going to the screen on top. */
import { For, Show, createSignal } from 'solid-js';
import type { JSX } from '@solidjs/web';

import type { Key } from './keys';
import type { Legend } from './terms';

/** How a screen enters over the one under it. */
export type Presentation =
  /** It replaces the screen under it. */
  | 'page'
  /** Full height from the right while the page under it shrinks back. */
  | 'sheet'
  /** Centered over a scrim. */
  | 'dialog';

/** A screen: what it declares (its view), what each key does, and its
 * Legend. What it remembers lives in its closure. */
export interface Screen {
  presentation: Presentation;
  view: () => JSX.Element;
  /** Answers a key; false when the screen has no use for it. */
  key: (key: Key) => boolean;
  legend: () => Legend;
}

export interface Screens {
  stack: () => Screen[];
  top: () => Screen;
  push: (screen: Screen) => void;
  /** Closes the screen on top. */
  pop: () => void;
  /** Replaces the screen on top. */
  replace: (screen: Screen) => void;
  /** Closes every screen above the first. */
  home: () => void;
  /** Sends a key to the screen on top. BACK closes it when it has no use
   * for BACK. */
  press: (key: Key) => void;
  notice: () => string | null;
  /** Shows one line for a few seconds. */
  notify: (text: string) => void;
}

const NOTICE_MS = 2200;

export function createScreens(first: Screen): Screens {
  const [stack, setStack] = createSignal<Screen[]>([first]);
  const [notice, setNotice] = createSignal<string | null>(null);
  let noticeTimer: ReturnType<typeof setTimeout> | undefined;
  const top = () => stack()[stack().length - 1];
  const pop = () => setStack((s) => (s.length > 1 ? s.slice(0, -1) : s));
  return {
    stack,
    top,
    push: (screen) => setStack((s) => [...s, screen]),
    pop,
    replace: (screen) => setStack((s) => [...s.slice(0, -1), screen]),
    home: () => setStack((s) => s.slice(0, 1)),
    press: (key) => {
      if (top().key(key)) return;
      if (key === 'back') pop();
    },
    notice,
    notify: (text) => {
      setNotice(text);
      clearTimeout(noticeTimer);
      noticeTimer = setTimeout(() => setNotice(null), NOTICE_MS);
    },
  };
}

/** Draws the stack: the last page, then whatever is presented over it. */
export function ScreenStack(props: { screens: Screens }) {
  const lastPage = () => {
    const s = props.screens.stack();
    for (let i = s.length - 1; i >= 0; i--) if (s[i].presentation === 'page') return i;
    return 0;
  };
  const page = () => props.screens.stack()[lastPage()];
  const over = () => props.screens.stack().slice(lastPage() + 1);
  const underSheet = () => over().some((screen) => screen.presentation === 'sheet');
  return (
    <>
      <div class={`k-page ${underSheet() ? 'k-under-sheet' : ''}`}>{page().view()}</div>
      <For each={over()}>
        {(screen) => (
          <div class="k-layer">
            <Show when={screen.presentation === 'dialog'}>
              <div class="k-scrim" />
            </Show>
            <div class={screen.presentation === 'sheet' ? 'k-sheet' : 'k-dialog'}>{screen.view()}</div>
          </div>
        )}
      </For>
      <Show when={props.screens.notice()}>{(text) => <div class="k-notice">{text()}</div>}</Show>
    </>
  );
}
