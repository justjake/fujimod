import type { PhysicalControls } from 'fujimod';
import controls from '../../../../catalog/bodies/xpro2/controls.json' with { type: 'json' };

// The catalog schema checks the JSON, whose inferred string types are wider than the SDK enums.
export const physicalControls = controls as unknown as PhysicalControls;

const wiredControls = ['selector', 'menu_ok_button', 'disp_back_button', 'shutter_button'];

export const unwiredControls = Object.entries(physicalControls.controls).filter(
  ([id]) => !wiredControls.includes(id),
);

export const unavailableControls = unwiredControls.map(([id, control]) => ({
  id,
  label: control.name,
  kind: control.behavior?.kind ?? 'button',
  supported: false,
  unavailable: 'Emulation is unavailable for this X-Pro2 control.',
}));
