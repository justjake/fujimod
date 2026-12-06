import type { PhysicalControls } from 'fujimod';
import { expect, test } from 'vite-plus/test';
import { exportDevicePanel, importDevicePanel } from '../ui/layout';
import { BODY_PANELS, bodyPanel } from './index';

const documents = import.meta.glob<PhysicalControls>('../../../../catalog/bodies/*/controls.json', {
  eager: true,
  import: 'default',
});

test('each body panel is valid, named for its body and binds only that body’s controls', () => {
  expect(Object.keys(BODY_PANELS).length).toBeGreaterThan(0);
  for (const [body, panel] of Object.entries(BODY_PANELS)) {
    const controls = documents[`../../../../catalog/bodies/${body}/controls.json`];
    expect(controls, `catalog/bodies/${body}/controls.json`).toBeDefined();
    // Input ids such as `selector.up` name a part of the catalog control `selector`.
    const { unknownInputIds } = importDevicePanel(exportDevicePanel(panel), body, []);
    const unknown = unknownInputIds.filter((id) => !(id.split('.')[0] in controls!.controls));
    expect(unknown, body).toEqual([]);
  }
});

test('bodyPanel looks a panel up by catalog body id', () => {
  expect(bodyPanel('x70')?.body).toBe('x70');
  expect(bodyPanel('no-such-body')).toBeUndefined();
});
