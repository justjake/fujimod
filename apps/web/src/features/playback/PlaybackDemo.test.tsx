// @vitest-environment jsdom
import { flush } from 'solid-js';
import { render } from '@solidjs/web';
import { expect, test } from 'vite-plus/test';
import { PlaybackDemo } from './PlaybackDemo';
import { PlaybackEngine } from './engine';

test('PlaybackEngine keeps fullscreen and library order aligned in BOTTOM and TOP modes', () => {
  const engine = new PlaybackEngine(96);
  expect(engine.M.length).toBe(4);
  expect(engine.M.map((s) => s.items.length)).toEqual([4, 3, 4, 8]);
  expect(engine.S.order).toBe('BOTTOM');

  const bottomGrid = engine.libFlat().map((it) => engine.itemPhoto(it).no);
  const bottomNav = engine.navList().map((it) => engine.itemPhoto(it).no);
  expect(bottomNav).toEqual(bottomGrid);

  engine.setGridSetting('order', 'TOP');
  const topGrid = engine.libFlat().map((it) => engine.itemPhoto(it).no);
  const topNav = engine.navList().map((it) => engine.itemPhoto(it).no);
  expect(topNav).toEqual(topGrid);
  expect(topGrid).toEqual([...bottomGrid].reverse());
});

test('PlaybackDemo mounts, drives controls, updates fixed hint slots, and disposes cleanly', () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <PlaybackDemo />, host);
  flush();

  try {
    expect(host.querySelector('h1')?.textContent).toBe('Fujimod Playback Demo');
    expect(host.querySelectorAll('.pb-hint .hs').length).toBe(12);
    expect(host.querySelector('.pb-screen')?.textContent).toContain('100-0378');

    // Open library with rear dial left button
    const rlButton = host.querySelector<HTMLButtonElement>('button[data-k="rl"]');
    expect(rlButton).toBeTruthy();
    rlButton?.click();
    flush();
    expect(host.querySelector('.pb-screen .tbar')).toBeTruthy();
    expect(host.querySelector('.pb-hint [data-h="rd"] span')?.textContent).toBe('Grid size');

    // Switch layout to Filmstrip -> auto-hide switch disables
    const filmBtn = [...host.querySelectorAll<HTMLButtonElement>('.pb-opts button')].find(
      (b) => b.textContent === 'Filmstrip',
    );
    expect(filmBtn).toBeTruthy();
    filmBtn?.click();
    flush();
    const railHide = host.querySelector<HTMLInputElement>('#pb-rail-hide');
    expect(railHide?.disabled).toBe(true);
  } finally {
    dispose();
    host.remove();
  }
  expect(host.childNodes.length).toBe(0);
});

test('Clickable hint bar and guided tour drive controls, pulse buttons, and track progress', () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <PlaybackDemo />, host);
  flush();

  try {
    expect(host.querySelector('.pb-tour-toggle')?.textContent).toContain('0/7');
    expect(host.querySelector('.pb-tour-bar')).toBeTruthy();
    // Opening on single photo 100-0378: step 1 highlights ▶ to reach the otter burst
    expect(host.querySelectorAll('.pb-controls button.tour-target').length).toBe(1);
    expect(host.querySelector('.pb-controls button[data-k="right"]')?.className).toContain(
      'tour-target',
    );

    // Step right via hint bar onto the otter burst -> highlight shifts to ▲
    const lrHint = host.querySelector<HTMLButtonElement>('.pb-hint button[data-h="lr"]');
    lrHint?.click();
    flush();
    expect(host.querySelector('.pb-controls button[data-k="up"]')?.className).toContain(
      'tour-target',
    );

    // Clicking ▲ ▼ hint opens the burst strip, pulses the up button, updates prompt, and checks off step 1
    const udHint = host.querySelector<HTMLButtonElement>('.pb-hint button[data-h="ud"]');
    expect(udHint?.disabled).toBe(false);
    udHint?.click();
    flush();
    expect(host.querySelector('.pb-screen .strip')?.textContent).toContain('AF-L COMPARE');
    expect(host.querySelector('.pb-controls button[data-k="up"]')?.className).toContain(
      'is-pulsed',
    );
    expect(host.querySelector('.pb-tour-prompt')?.textContent).toContain('Strip open');
    expect(host.querySelector('.pb-controls button[data-k="right"]')?.className).toContain(
      'tour-target',
    );
    expect(host.querySelector('.pb-tour-toggle')?.textContent).toContain('1/7');

    // Clicking AF-L hint opens Compare and advances tour progress to 2/7
    const aflHint = host.querySelector<HTMLButtonElement>('.pb-hint button[data-h="afl"]');
    aflHint?.click();
    flush();
    expect(host.querySelector('.pb-screen')?.textContent).toContain('COMPARE');
    expect(host.querySelector('.pb-tour-toggle')?.textContent).toContain('2/7');
    // The bar follows the viewer into the compare step
    expect(host.querySelector('.pb-tour-title')?.textContent).toBe('Side-by-side compare');

    // First soft-reject shows one-time contextual toast
    const eraseBtn = host.querySelector<HTMLButtonElement>('.pb-controls button[data-k="erase"]');
    eraseBtn?.click();
    flush();
    expect(host.querySelector('.pb-screen .toast')?.textContent).toContain('SOFT-REJECTED');
    expect(host.querySelector('.pb-tour-toggle')?.textContent).toContain('3/7');
    expect(host.querySelector('.pb-tour-title')?.textContent).toBe('Safe soft-rejects');

    // Dismissing the tour collapses the bar while keeping header toggle
    const closeBtn = host.querySelector<HTMLButtonElement>(
      'button[aria-label="Close guided tour"]',
    );
    closeBtn?.click();
    flush();
    expect(host.querySelector('.pb-tour-bar')).toBeNull();
    expect(host.querySelector('.pb-tour-toggle')?.getAttribute('aria-expanded')).toBe('false');
  } finally {
    dispose();
    host.remove();
  }
});

test('Guided tour moves on to the next unfinished step after leaving a finished one', () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <PlaybackDemo />, host);
  flush();
  const press = (k: string) => {
    host.querySelector<HTMLButtonElement>(`.pb-controls button[data-k="${k}"]`)?.click();
    flush();
  };
  const title = () => host.querySelector('.pb-tour-title')?.textContent;

  try {
    expect(title()).toBe('Grouped bursts');
    press('right');
    press('up');
    // Step 1 is done; the bar stays while the strip is open
    expect(title()).toBe('Grouped bursts');
    expect(host.querySelector('.pb-tour-prompt')?.textContent).toContain('Strip open');
    press('down');
    // Closing the strip leaves step 1, so the bar shows step 2 and its target
    expect(title()).toBe('Side-by-side compare');
    expect(host.querySelector('.pb-controls button[data-k="afl"]')?.className).toContain(
      'tour-target',
    );
    // Entering the Library out of order shows that step, not the stale step 2 prompt
    press('rl');
    expect(title()).toBe('Library & Calendar');
    expect(host.querySelector('.pb-controls button[data-k="up"]')?.className).not.toContain(
      'tour-target',
    );
  } finally {
    dispose();
    host.remove();
  }
});
