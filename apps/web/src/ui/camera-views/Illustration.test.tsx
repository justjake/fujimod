import { flush } from 'solid-js';
import { render } from '@solidjs/web';
import { expect, test } from 'vite-plus/test';
import type { PhysicalControls } from 'fujimod';
import x70 from '../../../../../catalog/bodies/x70/controls.json';
import CameraBootChord from './BootChord';
import { Explorer } from './Explorer';

test('the installation diagram identifies both buttons and the specific rocker action', () => {
  const host = document.createElement('div');
  const dispose = render(() => <CameraBootChord controls={x70 as PhysicalControls} />, host);
  try {
    flush();
    expect([...host.querySelectorAll('svg')].map((e) => e.getAttribute('aria-label'))).toEqual([
      'Top plate, Movie-record button',
      'Rear, Command control · Center press',
    ]);
    expect(
      [...host.querySelectorAll('[data-active]')].map((e) => e.getAttribute('data-part')),
    ).toEqual(['movie_record_button', 'command_control.press']);
  } finally {
    dispose();
  }
});

test('both the drawing and the keyboard control picker update the selected part', () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <Explorer initial="X70" initialPart="hdmi" />, host);
  try {
    flush();
    const active = () => host.querySelector('[data-active]')?.getAttribute('data-part');
    expect(active()).toBe('hdmi');
    const pick = host.querySelector<HTMLSelectElement>('select[aria-label="Right side"]')!;
    pick.value = 'usb';
    pick.dispatchEvent(new Event('change', { bubbles: true }));
    flush();
    expect(active()).toBe('usb');
    host
      .querySelector('[data-part="hdmi"]')!
      .dispatchEvent(new MouseEvent('click', { bubbles: true }));
    flush();
    expect(active()).toBe('hdmi');
    expect(pick.value).toBe('hdmi');
  } finally {
    dispose();
    host.remove();
  }
});
