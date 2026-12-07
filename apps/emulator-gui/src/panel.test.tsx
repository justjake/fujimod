import type { PhysicalControls } from 'fujimod';
import type { ControlInput } from 'fujimod/emulator';
import { expect, test } from 'vite-plus/test';
import catalog from '../../../packages/emulator-ui/src/ui/fixtures/catalog-inputs.json';
import controls from '../../../catalog/bodies/x70/controls.json';
import xh2Controls from '../../../catalog/bodies/xh2/controls.json';
import xh2Panel from '@fujimod/emulator-ui/panels/xh2.json';
import x70Panel from '@fujimod/emulator-ui/panels/x70.json';
import { nativePanel } from './panel';

const inputs = (catalog as Record<string, ControlInput[]>)['x70-110'];
const physical = controls as unknown as PhysicalControls;

test("a body's hand-arranged panel is used when the session has every input it names", () => {
  expect(nativePanel('x70', inputs, physical).layout).toEqual(x70Panel.layout);
});

test('a session missing an input the panel names falls back to the default layout', () => {
  const panel = nativePanel('x70', inputs.slice(1), physical);
  expect(panel.body).toBe('x70');
  expect(panel.layout).not.toEqual(x70Panel.layout);
});

test('a body without a hand-arranged panel gets the default layout', () => {
  expect(nativePanel('xa1', [], physical)).toEqual({
    schema: 1,
    body: 'xa1',
    combos: [],
    layout: [],
  });
});

test('the X-H2 panel keeps controls the session has yet to wire', () => {
  const panel = nativePanel('xh2', [], xh2Controls as PhysicalControls);
  expect(panel.layout).toEqual(xh2Panel.layout);
});
