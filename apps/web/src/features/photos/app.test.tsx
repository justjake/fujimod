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

test('playback is home; Q is a kit menu; RAW CONVERSION opens the editor and BACK returns', () => {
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
    expect(focused()).toBe('RAW CONVERSION');
    press('Enter');
    /* The editor is on top, opened on the frame: its RAW CONVERSION names the file. */
    const visiblePages = () =>
      [...host.querySelectorAll<HTMLElement>('.k-page')].filter(
        (page) => page.style.visibility !== 'hidden',
      );
    expect(visiblePages()).toHaveLength(1);
    expect(visiblePages()[0].textContent).toContain('.RAF');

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
      (el) => el.querySelector('.k-row-label')?.textContent === 'RAW CONVERSION',
    );
    row?.click();
    flush();
    const top = [...host.querySelectorAll<HTMLElement>('.k-page')].filter(
      (page) => page.style.visibility !== 'hidden',
    );
    expect(top).toHaveLength(1);
    expect(top[0].textContent).toContain('.RAF');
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
