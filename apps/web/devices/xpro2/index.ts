import {
  DEVICE_PANEL_SCHEMA,
  type ControlNode,
  type DevicePanel,
} from '@fujimod/emulator-ui/ui/layout';

import { unwiredControls } from './physical-controls';
export { physicalControls } from './physical-controls';

const unavailableKeys: ControlNode[] = unwiredControls.map(([id, control]) => ({
  kind: 'control',
  id,
  variant: 'key',
  face: [control.face ?? control.short_name ?? control.name],
}));

export const panel: DevicePanel = {
  schema: DEVICE_PANEL_SCHEMA,
  body: 'xpro2',
  combos: [],
  layout: [
    {
      kind: 'grid',
      className: 'key-grid',
      children: [
        { kind: 'control', id: 'shutter_half', variant: 'key', face: ['SHUTTER HALF'] },
        { kind: 'control', id: 'shutter_full', variant: 'key', face: ['SHUTTER FULL'] },
        { kind: 'control', id: 'disp_back_button', variant: 'key', face: ['DISP/BACK'] },
      ],
    },
    {
      kind: 'dpad',
      face: ['MENU/OK'],
      bindings: {
        up: 'selector.up',
        down: 'selector.down',
        left: 'selector.left',
        right: 'selector.right',
        center: 'menu_ok_button',
      },
    },
    { kind: 'divider' },
    { kind: 'grid', className: 'key-grid', children: unavailableKeys },
  ],
};
