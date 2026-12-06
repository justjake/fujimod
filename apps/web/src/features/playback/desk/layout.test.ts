import { describe, expect, it } from 'vite-plus/test';

import { editorLayout } from '../editor/screen';
import { DEVICE_WINDOW, deskLayout, deviceWindow, paneScreen, windowDevice } from './layout';

const none = { x: 0, y: 0, w: 0, h: 0 };

describe('deskLayout', () => {
  it('stacks the photo over the Collection on a phone', () => {
    const l = deskLayout('phone', DEVICE_WINDOW.phone, false);
    expect(l.stacked).toBe(true);
    expect(l.center).toEqual({ x: 0, y: 0, w: 393, h: 262 });
    expect(l.collection?.y).toBe(262 + 52);
    expect(deskLayout('phone', DEVICE_WINDOW.phone, true).editor?.w).toBe(393);
  });

  it('frames a desktop as the concepts do', () => {
    const l = deskLayout('desktop', DEVICE_WINDOW.desktop, false);
    expect(l.title?.h).toBeGreaterThan(0);
    expect(l.sidebar?.x).toBe(0);
    expect(l.inspector).not.toBeNull();
    const c = l.center ?? none;
    expect(c.x).toBe(l.sidebar?.w);
    expect(c.x + c.w).toBe(l.inspector?.x);
  });

  it('keeps the places beside the editor on a desktop', () => {
    const l = deskLayout('desktop', DEVICE_WINDOW.desktop, true);
    expect(l.sidebar).not.toBeNull();
    const editor = paneScreen(l.editor ?? none, l.scale);
    /* Room for the picture beside the tools column. */
    expect(editorLayout(editor, false).fit.x).toBeGreaterThan(0);
  });

  it('gives a tablet editor the frame', () => {
    const l = deskLayout('tablet', DEVICE_WINDOW.tablet, true);
    expect(l.sidebar).toBeNull();
    expect(l.editor?.w).toBe(DEVICE_WINDOW.tablet.w);
  });

  it('shows another kind of device at its own size, shrunk to fit', () => {
    expect(windowDevice({ w: 393, h: 800 })).toBe('phone');
    expect(windowDevice({ w: 1180, h: 820 })).toBe('tablet');
    expect(windowDevice({ w: 1920, h: 1080 })).toBe('desktop');
    const desk = deviceWindow('desktop', { w: 393, h: 800 });
    expect(desk.size).toEqual(DEVICE_WINDOW.desktop);
    expect(desk.fit).toBeCloseTo(393 / 1440);
    expect(deviceWindow('phone', { w: 393, h: 800 })).toEqual({ size: { w: 393, h: 800 }, fit: 1 });
  });
});
