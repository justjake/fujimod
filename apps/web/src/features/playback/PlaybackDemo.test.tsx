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
    expect(host.querySelector('.pb-screen')?.textContent).toContain('100-0409');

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
