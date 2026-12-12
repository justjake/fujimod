import { bodyId } from '../src/ui/camera-views/specs';
// @vitest-environment jsdom
import { expect, test } from 'vite-plus/test';
import { chordViews, drawings, markup, models } from '../src/ui/camera-views/library';
import type { PhysicalControls } from 'fujimod';
import { label } from '../src/ui/camera-views/labels';

const bodies = Object.values(
  import.meta.glob<PhysicalControls>('../../../catalog/bodies/*/controls.json', {
    eager: true,
    import: 'default',
  }),
);

test('all camera views have coherent dimensions and addressable parts', () => {
  expect(new Set(models).size).toEqual(models.length);
  for (const model of models) {
    const views = drawings(model);
    const [front, top, rear] = views;
    expect([front.view, top.view, rear.view], model).toEqual(['front', 'top', 'rear']);
    expect(front.width, model).toBe(top.width);
    expect(front.width, model).toBe(rear.width);
    expect(front.height, model).toBe(rear.height);
    for (const drawing of views) {
      const key = model + ' ' + drawing.view;
      if (drawing.view === 'left' || drawing.view === 'right') {
        expect(drawing.width, key).toBe(top.height);
        expect(drawing.height, key).toBe(front.height);
      }
      expect(drawing.art, key).not.toMatch(/NaN|undefined|Infinity|data-part=""/);
      expect(drawing.parts.length, key).toBeGreaterThan(0);
      const parsed = new DOMParser().parseFromString(
        '<svg xmlns="http://www.w3.org/2000/svg">' + drawing.art + '</svg>',
        'image/svg+xml',
      );
      expect(parsed.querySelector('parsererror')?.textContent, key).toBeUndefined();
    }
  }
});

test('every documented SD card boot chord points at all its physical actions exactly once', () => {
  for (const controls of bodies) {
    const hold = controls.boot?.sd?.hold;
    if (!hold) continue;
    const model = models.find((m) => bodyId(m) === controls.body_id);
    expect(model, controls.body_id).toBeDefined();
    const chord = chordViews(drawings(model!), hold);
    expect(chord.flatMap((item) => item.ids).sort(), model).toEqual(hold.map((h) => h.id).sort());
    for (const { drawing, ids } of chord) {
      const svg = markup(drawing, ids, 'test');
      for (const id of ids) {
        expect(svg.includes('data-part="' + id + '" data-active'), model + ' ' + id).toBe(true);
      }
    }
  }
});
test('the first three bodies show top and rear together and mark the correct connector', () => {
  for (const model of ['X70', 'X-E2', 'X-E2S']) {
    const views = drawings(model);
    const hold = bodies.find((c) => c.body_id === bodyId(model))!.boot!.sd!.hold;
    const chord = chordViews(views, hold);
    expect(chord.map((c) => c.drawing.view)).toEqual(['top', 'rear']);
    expect(chordViews(views, [...hold, { id: 'unknown' }])).toEqual([]);
    expect(views.find((v) => v.parts.includes('hdmi'))?.view).toEqual(
      model === 'X70' ? 'right' : 'left',
    );
    expect(label(model, 'hdmi')).toContain(model === 'X70' ? 'Micro' : 'Mini');
  }
});
test('rocker directions remain separate and repeated SVG engravings are scoped', () => {
  const [front, , rear] = drawings('X70');
  const selected = markup(rear, ['command_control.press'], 'one');
  expect(selected).toContain('data-part="command_control.press" data-active');
  expect(selected).not.toContain('data-part="command_control.increase" data-active');
  for (const id of ['one', 'two']) {
    const art = markup(front, [], id);
    expect(art).toContain('id="' + id + '-top"');
    expect(art).toContain('href="#' + id + '-top"');
  }
});

test('each body control has a drawing on every model that shares its catalog', () => {
  for (const model of models) {
    const controls = bodies.find((b) => b.body_id === bodyId(model));
    if (!controls) continue;
    const ids = new Set(
      drawings(model).flatMap((view) => view.parts.map((part) => part.split('.')[0])),
    );
    for (const [key, control] of Object.entries(controls.controls)) {
      // These elevations show the bare mount on interchangeable-lens cameras.
      if (control.location === 'lens' && key === 'aperture_ring') continue;
      expect(ids.has(key), model + ' ' + key).toBe(true);
    }
  }
});

test('port highlights follow the camera, including connectors under the camera', () => {
  for (const model of ['XQ1', 'XQ2']) {
    expect(drawings(model).find((d) => d.view === 'bottom')?.parts).toContain('hdmi');
  }
  for (const model of ['X-Pro3', 'X half']) {
    expect(drawings(model).flatMap((d) => d.parts)).not.toContain('hdmi');
  }
});

test('shutter speeds read inward from the rim and retain model-specific markings', () => {
  const legends = new Map<string, string[]>();
  for (const model of models) {
    const top = drawings(model).find((d) => d.view === 'top')!;
    const svg = new DOMParser().parseFromString(
      '<svg xmlns="http://www.w3.org/2000/svg">' + top.art + '</svg>',
      'image/svg+xml',
    );
    const dial = svg.querySelector('[data-part^="shutter_speed"][data-part$="_dial"]');
    if (!dial) continue;
    const labels = [...dial.querySelectorAll('text')];
    legends.set(
      model,
      labels.map((el) => el.textContent!),
    );
    for (const item of labels) {
      const start = Number(item.getAttribute('x')) - Number(item.getAttribute('textLength')) / 2;
      expect(start, model).toBeCloseTo(
        -Number(dial.querySelector('circle')!.getAttribute('r')) + 1.62,
      );
      expect(Math.abs(Number(item.getAttribute('y'))), model).toBeLessThan(1);
    }
  }
  expect(legends.get('X70')).toContain('4000');
  expect(legends.get('X70')).not.toContain('8000');
  expect(legends.get('X-T5')).toContain('8000');
  expect(legends.get('X-E4')).toContain('P');
});
