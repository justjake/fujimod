// @vitest-environment jsdom
import { flush } from 'solid-js';
import { render } from '@solidjs/web';
import { expect, test } from 'vite-plus/test';

import { KEYBOARD } from '../../design/kit/keys';
import { BINDINGS, PhotosApp } from './app';

/* The editor's column scrolls to its focus; jsdom does not scroll. */
if (!('scrollTo' in Element.prototype)) Object.assign(Element.prototype, { scrollTo() {} });

function press(key: string, shiftKey = false) {
  document.dispatchEvent(new KeyboardEvent('keydown', { key, shiftKey, bubbles: true }));
  flush();
}

test('playback is home; the frame actions are a kit menu below the photo; EDIT opens the editor', () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <PhotosApp />, host);
  flush();
  try {
    const screen = () => host.querySelector('.k-screen');
    expect(screen()?.querySelector('.pb-screen')).toBeTruthy();
    expect(screen()?.querySelector('.k-menu')).toBeNull();

    /* ▼ to the clean photo, ▼ again raises the drawer of the frame's
       tools. */
    press('ArrowDown');
    expect(screen()?.querySelector('.k-drawer')).toBeNull();
    press('ArrowDown');
    const title = () => screen()?.querySelector('.k-drawer .k-title-text')?.textContent;
    expect(title()).toBe('THIS FRAME');
    const focused = () =>
      screen()?.querySelector('.k-drawer-tool[data-focus]')?.getAttribute('aria-label');
    expect(focused()).toBe('PICK');

    /* RATING opens its stars; ◀▶ set them and OK puts them away. */
    press('ArrowRight');
    press('Enter');
    const stars = () => screen()?.querySelectorAll('.k-drawer-star[data-on]').length;
    const before = stars() ?? 0;
    press('ArrowRight');
    expect(stars()).toBe(Math.min(5, before + 1));
    press('Enter');
    expect(focused()).toBe('RATING');

    for (let i = 0; i < 3; i++) press('ArrowRight');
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

    /* Touch: a tap on one of the drawer's tools uses it. */
    press('ArrowDown');
    press('ArrowDown');
    host.querySelector<HTMLElement>('.k-drawer-tool[aria-label="EDIT"]')?.click();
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
    /* Q opens the editor on the frame, as stock Q opens RAW CONVERSION. */
    const top = [...host.querySelectorAll<HTMLElement>('.k-page')].filter(
      (page) => page.style.visibility !== 'hidden',
    );
    expect(top[0]?.querySelector('[data-testid="editor"]')).toBeTruthy();
  } finally {
    dispose();
    host.remove();
  }
});

/** In the editor: a change to FILE TYPE, from its list. */
function changeEdit(host: HTMLElement) {
  host.querySelector<HTMLElement>('[data-testid="editor"] [data-anchor="raw-2"]')?.click();
  flush();
  press('ArrowDown');
  press('Enter');
}

/** In the editor: SAVE AS, THIS FRAME's save row. */
function createJpeg(host: HTMLElement) {
  host.querySelector<HTMLElement>('[data-testid="editor"] [data-anchor="raw-create"]')?.click();
  flush();
}

test('an edit is kept as it changes; SAVE AS keeps a version and stays; leaving loses nothing', () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <PhotosApp />, host);
  flush();
  try {
    const openEditor = () => press('q');
    const editor = () => host.querySelector('[data-testid="editor"]');
    const frame = () => editor()?.querySelector('[data-anchor="raw-frame"]')?.textContent ?? '';
    const save = () => editor()?.querySelector('[data-anchor="raw-create"]')?.textContent ?? '';
    openEditor();
    expect(frame()).toContain('100-0378 · AS SHOT');

    /* THIS FRAME, then CROP; PUSH/PULL is LIGHT's EXPOSURE, at its top. */
    expect(editor()?.textContent).toContain('THIS FRAME');
    expect(editor()?.textContent).not.toContain('RAW CONVERSION');
    expect(editor()?.querySelector('[data-anchor="raw-0"]')).toBeNull();
    expect(editor()?.textContent).toContain('REVERT TO AS SHOT');
    const light = [...(editor()?.querySelectorAll('[data-anchor^="setting-"]') ?? [])].map((el) =>
      el.getAttribute('data-anchor'),
    );
    expect(light[0]).toBe('setting-exposure');

    /* A change is kept at once in the version being edited: V1. The rows
       stay as they are drawn; nothing is rebuilt for a change. */
    const row = editor()?.querySelector('[data-anchor="setting-dr"]');
    changeEdit(host);
    expect(row?.isConnected).toBe(true);
    expect(frame()).toContain('V1');
    expect(save()).toBe('SAVE AS V1');

    /* SAVE AS keeps V1 and the editor stays. */
    createJpeg(host);
    expect(frame()).toContain('V1');
    expect(save()).toBe('SAVED AS V1');
    expect(host.querySelector('[data-testid="editor"]')).toBeTruthy();

    /* A new change starts V2; UNDO, from the frame's row, undoes it. */
    changeEdit(host);
    expect(frame()).toContain('V2');
    host.querySelector<HTMLElement>('[data-anchor="raw-frame"]')?.click();
    flush();
    expect(host.querySelector('.k-sheet .k-title-text')?.textContent).toBe('100-0378 · V2');
    press('Enter');
    press('Escape');
    expect(frame()).toContain('V1');

    /* PLAY leaves; coming back finds the edit as it was. */
    changeEdit(host);
    press('p');
    const visible = () =>
      [...host.querySelectorAll<HTMLElement>('.k-page')].filter(
        (page) => page.style.visibility !== 'hidden',
      );
    expect(visible()[0].querySelector('.pb-screen')).toBeTruthy();
    openEditor();
    expect(frame()).toContain('V2');
  } finally {
    dispose();
    host.remove();
  }
});

test('CUSTOM SETTINGS: C1–C7 ask before applying; SAVE TO asks; COPY FROM a frame repeats', () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <PhotosApp />, host);
  flush();
  try {
    press('q');
    const editor = () => host.querySelector('[data-testid="editor"]');
    const tile = (id: string) =>
      editor()?.querySelector<HTMLElement>(`[data-anchor="custom-${id}"]`) ?? null;
    const question = () => host.querySelector('.k-dialog .k-question-title')?.textContent;
    const answer = () => host.querySelector('.k-dialog .k-answer[data-focus]')?.textContent;
    [...(editor()?.querySelectorAll<HTMLElement>('section > button') ?? [])]
      .find((b) => b.textContent?.includes('CUSTOM SETTINGS'))
      ?.click();
    flush();

    /* Every slot has a row; the filled ones are named. */
    expect(tile('C2')?.textContent).toContain('LEICA STREET');
    expect(tile('C7')).toBeTruthy();

    /* A slot asks first, with CANCEL in focus. */
    tile('C2')?.click();
    flush();
    expect(question()).toBe('APPLY C2?');
    expect(answer()).toBe('CANCEL');
    press('Escape');
    expect(host.querySelector('.k-dialog')).toBeNull();

    /* SAVE TO C4: choose the slot, then confirm. */
    tile('saveto')?.click();
    flush();
    for (let i = 0; i < 3; i++) press('ArrowDown');
    press('Enter');
    expect(question()).toBe('SAVE TO C4?');
    press('ArrowUp');
    press('Enter');
    expect(tile('C4')?.textContent).toContain('100-0378');

    /* COPY FROM FRAME… copies another frame's look; COPY FROM repeats it. */
    expect(tile('copylast')).toBeNull();
    tile('copyframe')?.click();
    flush();
    press('Enter');
    expect(tile('copylast')?.textContent).toContain('COPY FROM');
  } finally {
    dispose();
    host.remove();
  }
});

test('CROP: ◀▶ choose a shape; POSITION moves and SIZE resizes on the whole frame', () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <PhotosApp />, host);
  flush();
  try {
    press('q');
    const editor = () => host.querySelector('[data-testid="editor"]');
    const frame = () => editor()?.querySelector('[data-anchor="raw-frame"]')?.textContent ?? '';
    const legend = () => host.querySelector('.k-legend')?.textContent ?? '';
    expect(frame()).toContain('AS SHOT');

    /* A shape is a change of this frame's edit. */
    editor()?.querySelector<HTMLElement>('[data-anchor="crop-aspect"]')?.click();
    flush();
    press('ArrowRight');
    expect(frame()).toContain('V1');

    /* POSITION: the pad moves, OK switches to resizing, BACK returns. */
    editor()?.querySelector<HTMLElement>('[data-anchor="crop-position"]')?.click();
    flush();
    expect(legend()).toContain('MOVE');
    expect(legend()).toContain('RESIZE');
    press('Enter');
    expect(legend()).toContain('HEIGHT');
    expect(legend()).toContain('WIDTH');
    press('Escape');
    expect(host.querySelector('.k-legend')).toBeNull();
    expect(editor()).toBeTruthy();

    /* SIZE opens straight to resizing. */
    editor()?.querySelector<HTMLElement>('[data-anchor="crop-size"]')?.click();
    flush();
    expect(legend()).toContain('HEIGHT');
    press('Escape');

    /* FRAMING GUIDELINE: ◀▶ steps through the mod's guides, which RESET CROP leaves. */
    editor()?.querySelector<HTMLElement>('[data-anchor="crop-guide"]')?.click();
    flush();
    expect(editor()?.textContent).toContain('FRAMING GUIDELINE');
    expect(editor()?.textContent).toContain('GRID 9');
    for (let i = 0; i < 4; i++) press('ArrowRight');
    expect(editor()?.textContent).toContain('GOLDEN SPIRAL - BOTTOM LEFT');
    editor()?.querySelector<HTMLElement>('[data-anchor="crop-reset"]')?.click();
    flush();
    editor()?.querySelector<HTMLElement>('[data-anchor="crop-guide"]')?.click();
    flush();
    expect(editor()?.textContent).toContain('GOLDEN SPIRAL - BOTTOM LEFT');
  } finally {
    dispose();
    host.remove();
  }
});

test('single view shows the cover; VERSIONS shows them; erase asks about them', () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <PhotosApp />, host);
  flush();
  try {
    const playback = () => host.querySelector('.pb-screen')?.textContent ?? '';
    /* Save V1, then leave V2 unsaved. */
    press('q');
    changeEdit(host);
    createJpeg(host);
    changeEdit(host);
    press('p');

    /* Single view shows the cover, the newest saved version. */
    expect(playback()).toContain('100-0378 · V1 OF 3');

    /* The actions below the photo: VERSIONS opens the shot's versions,
       the cover in focus. */
    press('ArrowDown');
    press('ArrowDown');
    host.querySelector<HTMLElement>('.k-drawer-tool[aria-label="VERSIONS"]')?.click();
    flush();
    const view = () => host.querySelector('[data-testid="versions"]');
    const names = () =>
      [...(view()?.querySelectorAll('.versions-name') ?? [])].map((n) => n.textContent);
    expect(names()).toEqual(['AS SHOT', 'V1', 'V2']);
    const cover = () =>
      view()?.querySelector('.versions-cover')?.closest('.versions-cell')?.textContent;
    expect(cover()).toContain('V1');

    /* Fn on AS SHOT makes it the cover; OK shows it in single view. */
    press('ArrowLeft');
    press('f');
    expect(cover()).toContain('AS SHOT');
    press('Enter');
    expect(view()).toBeNull();
    expect(playback()).toContain('100-0378 · AS SHOT OF 3');

    /* Erasing the frame keeps its saved version unless asked. */
    press('x', true);
    const answers = [...host.querySelectorAll('.k-dialog .k-answer')].map((a) => a.textContent);
    expect(answers.join('|')).toContain('ERASE WITH VERSIONS');
  } finally {
    dispose();
    host.remove();
  }
});

test('RECENT EDITS, beside ALL and PICKS, lists saved versions and opens one', () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <PhotosApp />, host);
  flush();
  try {
    const playback = () => host.querySelector('.pb-screen')?.textContent ?? '';
    press('q');
    changeEdit(host);
    createJpeg(host);
    press('p');

    /* The library's third place. */
    press('[');
    press('.');
    press('.');
    expect(host.querySelector('.pb-screen [data-place="2"]')?.getAttribute('aria-label')).toBe(
      'RECENT EDITS',
    );
    expect(playback()).toContain('SAVED VERSIONS, NEWEST FIRST');
    press('Enter');
    expect(playback()).toContain('100-0378 · V1 OF 2');
  } finally {
    dispose();
    host.remove();
  }
});

test('the frame actions scope VERSION, FRAME; Fn turns between them', () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <PhotosApp />, host);
  flush();
  try {
    press('q');
    changeEdit(host);
    createJpeg(host);
    press('p');

    const titles = () =>
      [...host.querySelectorAll('.k-drawer .k-title-text, .k-sheet .k-title-text')].map(
        (t) => t.textContent,
      );
    const scope = () =>
      [...host.querySelectorAll('.k-drawer .k-scope, .k-sheet .k-scope')].at(-1)?.textContent ?? '';
    press('ArrowDown');
    press('ArrowDown');
    expect(titles()).toEqual(['THIS FRAME']);
    expect(scope()).toContain('VERSION');
    press('f');
    expect(titles().at(-1)).toBe('THIS VERSION');
    expect(host.textContent).toContain('MAKE COVER');
    press('f');
    expect(titles()).toEqual(['THIS FRAME']);

    /* An action on the version closes both sheets. */
    press('f');
    [...host.querySelectorAll<HTMLElement>('.k-sheet .k-row')]
      .find((el) => el.querySelector('.k-row-label')?.textContent === 'EDIT FROM THIS VERSION')
      ?.click();
    flush();
    expect(host.querySelector('[data-testid="editor"]')).toBeTruthy();
    press('p');
    expect(titles()).toEqual([]);
  } finally {
    dispose();
    host.remove();
  }
});

test('LARGE: the Collection beside the screen chooses, moves and erases frames', () => {
  window.localStorage.setItem('fujimod-photos-display', 'large');
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <PhotosApp />, host);
  flush();
  const click = (el: Element | null | undefined, init: MouseEventInit = {}) => {
    el?.dispatchEvent(new MouseEvent('click', { bubbles: true, ...init }));
    flush();
  };
  const tile = (name: string) => host.querySelector(`.cz-tile[aria-label="${name}"]`);
  const button = (name: string) =>
    [...host.querySelectorAll('.cz button')].find((b) => b.textContent?.trim() === name);
  try {
    const title = () => host.querySelector('.k-screen .k-picture')?.textContent ?? '';
    click(tile('100-0406'));
    expect(title()).toContain('100-0406');
    click(tile('100-0409'), { shiftKey: true });
    expect(host.querySelector('.cz-title')?.textContent).toBe('4 SELECTED');

    click(button('MOVE TO FOLDER'));
    click([...host.querySelectorAll('.cz-menu button')].at(-1));
    expect(tile('101-0407')).toBeTruthy();
    click(host.querySelector('.cz-place[aria-label="101_FUJI"]'));
    expect(host.querySelectorAll('.cz-tile')).toHaveLength(4);

    click(tile('101-0406'));
    click(tile('101-0407'), { metaKey: true });
    click(button('ERASE'));
    expect(host.querySelector('.cz-scrim .k-question-title')?.textContent).toBe('ERASE 2 FRAMES');
    click([...host.querySelectorAll('.cz-scrim .k-answer')].at(-1));
    expect(host.querySelectorAll('.cz-tile')).toHaveLength(2);
    expect(host.querySelector('.cz-place[aria-label="ALL"] .cz-place-count')?.textContent).toBe(
      '54',
    );
  } finally {
    dispose();
    host.remove();
    window.localStorage.removeItem('fujimod-photos-display');
  }
});

test('OK on a photo opens the playback menu; BACK returns to the photo', () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <PhotosApp />, host);
  flush();
  try {
    press('Enter');
    const on = host.querySelector('.k-screen [data-place][aria-selected="true"]');
    expect(on?.getAttribute('aria-label')).toBe('MENU');
    press('Escape');
    expect(host.querySelector('.k-screen [data-place]')).toBeNull();
  } finally {
    dispose();
    host.remove();
  }
});
