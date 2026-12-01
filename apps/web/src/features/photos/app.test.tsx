// @vitest-environment jsdom
import { flush } from 'solid-js';
import { render } from '@solidjs/web';
import { expect, test } from 'vite-plus/test';

import { KEYBOARD } from '../../design/kit/keys';
import { BINDINGS, PhotosApp } from './app';

function press(key: string, shiftKey = false) {
  document.dispatchEvent(new KeyboardEvent('keydown', { key, shiftKey, bubbles: true }));
  flush();
}

test('playback is home; Q is a kit menu; EDIT opens the editor and BACK returns', () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <PhotosApp />, host);
  flush();
  try {
    const screen = () => host.querySelector('.k-screen');
    expect(screen()?.querySelector('.pb-screen')).toBeTruthy();
    expect(screen()?.querySelector('.k-menu')).toBeNull();

    press('q');
    const title = () => screen()?.querySelector('.k-sheet .k-title-text')?.textContent;
    expect(title()).toBe('THIS FRAME');
    const focused = () =>
      screen()?.querySelector('.k-sheet .k-row[data-focus] .k-row-label')?.textContent;
    expect(focused()).toBe('PICK');

    for (let i = 0; i < 4; i++) press('ArrowDown');
    expect(focused()).toBe('EDIT');
    press('Enter');
    /* The editor is on top, opened on the frame. */
    const visiblePages = () =>
      [...host.querySelectorAll<HTMLElement>('.k-page')].filter(
        (page) => page.style.visibility !== 'hidden',
      );
    expect(visiblePages()).toHaveLength(1);
    expect(visiblePages()[0].querySelector('[data-testid="editor"]')).toBeTruthy();
    expect(visiblePages()[0].textContent).toContain('100-0378');

    press('p');
    expect(visiblePages()[0].querySelector('.pb-screen')).toBeTruthy();
  } finally {
    dispose();
    host.remove();
  }
});

test('held ERASE asks with CANCEL in focus; a tapped row is chosen', () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <PhotosApp />, host);
  flush();
  try {
    press('x', true);
    const dialog = host.querySelector('.k-dialog');
    expect(dialog?.querySelector('.k-question-title')?.textContent).toBe('ERASE');
    expect(dialog?.querySelector('.k-answer[data-focus]')?.textContent).toBe('CANCEL');
    press('Escape');
    expect(host.querySelector('.k-dialog')).toBeNull();

    /* Touch: a tap on a sheet's row chooses it, a tap beside it goes back. */
    press('q');
    const row = [...host.querySelectorAll<HTMLElement>('.k-sheet .k-row')].find(
      (el) => el.querySelector('.k-row-label')?.textContent === 'EDIT',
    );
    row?.click();
    flush();
    const top = [...host.querySelectorAll<HTMLElement>('.k-page')].filter(
      (page) => page.style.visibility !== 'hidden',
    );
    expect(top).toHaveLength(1);
    expect(top[0].querySelector('[data-testid="editor"]')).toBeTruthy();
  } finally {
    dispose();
    host.remove();
  }
});

test('every camera key has a control under the screen, and a tap on one presses it', () => {
  const sent = new Set(Object.values(BINDINGS).flatMap((b) => [b.key, b.hold ?? b.key]));
  expect([...new Set(Object.values(KEYBOARD))].filter((key) => !sent.has(key))).toEqual([]);

  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <PhotosApp />, host);
  flush();
  try {
    const labels = [...host.querySelectorAll('.camera-back button')].map((b) =>
      b.getAttribute('aria-label'),
    );
    expect(labels).toContain('Front command dial increase');
    expect(labels).toContain('Rear command dial press');
    host
      .querySelector<HTMLElement>('.camera-back button[aria-label="Q (quick menu) button"]')
      ?.click();
    flush();
    expect(host.querySelector('.k-sheet .k-title-text')?.textContent).toBe('THIS FRAME');
  } finally {
    dispose();
    host.remove();
  }
});

test('an edit is kept as it changes; SAVE keeps a version and stays; BACK loses nothing', () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <PhotosApp />, host);
  flush();
  try {
    const openEditor = () => {
      press('q');
      for (let i = 0; i < 4; i++) press('ArrowDown');
      press('Enter');
    };
    const over = () => host.querySelector('.edit-over-line')?.textContent ?? '';
    openEditor();
    expect(over()).toContain('AS SHOT');

    /* The film simulation changes at once and the edit is unsaved: V1. */
    press('ArrowRight');
    expect(over()).toContain('V1');

    /* Q: SAVE JPEG keeps V1 and the editor stays. */
    press('q');
    expect(host.querySelector('.k-sheet .k-title-text')?.textContent).toBe('THIS EDIT');
    press('Enter');
    expect(host.querySelector('.k-sheet')).toBeNull();
    expect(over()).toContain('V1');
    expect(host.querySelector('.edit-over .k-edited')).toBeNull();
    expect(host.querySelector('[data-testid="editor"]')).toBeTruthy();

    /* A new change starts V2; Fn undoes it. */
    press('ArrowRight');
    expect(over()).toContain('V2');
    press('f');
    expect(over()).toContain('V1');
    expect(host.querySelector('.edit-over .k-edited')).toBeNull();

    /* BACK leaves; coming back finds the edit as it was. */
    press('ArrowRight');
    press('Escape');
    const visible = () =>
      [...host.querySelectorAll<HTMLElement>('.k-page')].filter(
        (page) => page.style.visibility !== 'hidden',
      );
    expect(visible()[0].querySelector('.pb-screen')).toBeTruthy();
    openEditor();
    expect(over()).toContain('V2');
  } finally {
    dispose();
    host.remove();
  }
});
