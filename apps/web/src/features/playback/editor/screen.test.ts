import { describe, expect, it } from 'vite-plus/test';

import { CAMERA_SCREEN } from '../../../design/kit/screen';
import { editorLayout, sheetArea } from './screen';

describe('editorLayout', () => {
  it('floats the column over the whole photo on the camera', () => {
    const l = editorLayout(CAMERA_SCREEN, false);
    expect(l.stacked).toBe(false);
    expect(l.view).toEqual({ x: 360, y: 0, w: 360, h: 480 });
    expect(l.fit).toEqual({ x: 0, y: 0, w: 720, h: 480 });
    expect(l.tools).toEqual({ y: 0, h: 480 });
  });

  it('fits the photo beside the column on a wide screen', () => {
    const l = editorLayout({ w: 1138, h: 640 }, false);
    expect(l.fit).toEqual(l.view);
    expect(l.view).toEqual({ x: 360, y: 0, w: 778, h: 640 });
  });

  it('puts the picture above the tools on a tall screen', () => {
    const l = editorLayout({ w: 360, h: 780 }, false);
    expect(l.stacked).toBe(true);
    expect(l.view).toEqual({ x: 0, y: 0, w: 360, h: 240 });
    expect(l.tools).toEqual({ y: 240, h: 540 });
    expect(editorLayout({ w: 360, h: 780 }, false, 40).view.h).toBe(280);
  });

  it('gives the picture the screen while the column is hidden', () => {
    expect(editorLayout({ w: 360, h: 780 }, true).view).toEqual({ x: 0, y: 0, w: 360, h: 780 });
    expect(editorLayout(CAMERA_SCREEN, true).view).toEqual({ x: 0, y: 0, w: 720, h: 480 });
  });

  it('slides sheets over the tools column on a larger screen', () => {
    expect(sheetArea(CAMERA_SCREEN)).toEqual({ x: 100, y: 0, w: 620, h: 480 });
    const wide = sheetArea({ w: 1138, h: 640 });
    expect(wide.y).toBe(0);
    expect(wide.h).toBe(640);
    expect(wide.x + wide.w).toBe(360);
    expect(sheetArea({ w: 360, h: 780 }).y).toBe(240);
  });
});
