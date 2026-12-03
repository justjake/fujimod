/* The stack of screens every prototype shares: presenting and dismissing
   sheets, dialogs and panels with their motion, the one Notice, and keys
   going to the screen on top. */
import { For, Show, createSignal, type Accessor, type Setter } from 'solid-js';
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
  /** A sheet's width; full height from the right edge. A narrow sheet
   * leaves the page beside it as it was, so what it previews shows. */
  width?: number;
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

/** A stack that starts with the screen `first` makes for it. */
export function createScreens(first: (screens: Screens) => Screen): Screens {
  /* The first screen is made with the stack it starts, before the stack's
     signal exists; it only keeps the stack, so nothing reads it yet. */
  const held = {} as { stack: Accessor<Screen[]>; set: Setter<Screen[]> };
  const stack = () => held.stack();
  const setStack: Setter<Screen[]> = (next) => held.set(next);
  const [notice, setNotice] = createSignal<string | null>(null);
  let noticeTimer: ReturnType<typeof setTimeout> | undefined;
  const top = () => stack()[stack().length - 1];
  const pop = () => setStack((s) => (s.length > 1 ? s.slice(0, -1) : s));
  const screens: Screens = {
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
  const [stackSignal, setStackSignal] = createSignal<Screen[]>([first(screens)]);
  held.stack = stackSignal;
  held.set = setStackSignal;
  return screens;
}

/** Draws the stack: every screen stays alive while it is in the stack (a
 * page keeps what it drew), the last page shows, and what is presented over
 * it draws above it. */
export function ScreenStack(props: { screens: Screens }) {
  const lastPage = () => {
    const s = props.screens.stack();
    for (let i = s.length - 1; i >= 0; i--) if (s[i].presentation === 'page') return i;
    return 0;
  };
  const underSheet = () =>
    props.screens
      .stack()
      .slice(lastPage() + 1)
      .some((screen) => screen.presentation === 'sheet' && screen.width === undefined);
  return (
    <>
      <For each={props.screens.stack()}>
        {(screen, index) => {
          const shown = () => index() >= lastPage();
          const view = screen.view();
          return screen.presentation === 'page' ? (
            <div
              class={`k-page ${index() === lastPage() && underSheet() ? 'k-under-sheet' : ''}`}
              style={{ visibility: shown() ? 'visible' : 'hidden' }}
            >
              {view}
            </div>
          ) : (
            <div
              class="k-layer"
              style={{ visibility: shown() ? 'visible' : 'hidden' }}
              /* A tap beside a sheet or dialog is BACK. */
              onClick={(event) => {
                if (
                  event.target === event.currentTarget ||
                  (event.target instanceof HTMLElement &&
                    event.target.classList.contains('k-scrim'))
                )
                  props.screens.press('back');
              }}
            >
              <Show when={screen.presentation === 'dialog'}>
                <div class="k-scrim" />
              </Show>
              <div
                class={screen.presentation === 'sheet' ? 'k-sheet' : 'k-dialog'}
                style={
                  screen.presentation === 'sheet' && screen.width !== undefined
                    ? { left: `${720 - screen.width}px` }
                    : undefined
                }
              >
                {view}
              </div>
            </div>
          );
        }}
      </For>
      <Show when={props.screens.notice()}>{(text) => <div class="k-notice">{text()}</div>}</Show>
    </>
  );
}
