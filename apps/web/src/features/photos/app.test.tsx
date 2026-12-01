// @vitest-environment jsdom
import { flush } from 'solid-js';
import { render } from '@solidjs/web';
import { expect, test } from 'vite-plus/test';

import { PhotosApp } from './app';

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

test('held ERASE opens the erase dialog with CANCEL in focus', () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <PhotosApp />, host);
  flush();
  try {
    press('x', true);
    const dialog = host.querySelector('.k-dialog');
    expect(dialog?.querySelector('.k-title-text')?.textContent).toBe('ERASE');
    expect(dialog?.querySelector('.k-row[data-focus] .k-row-label')?.textContent).toBe('CANCEL');
    press('Escape');
    expect(host.querySelector('.k-dialog')).toBeNull();
  } finally {
    dispose();
    host.remove();
  }
});
