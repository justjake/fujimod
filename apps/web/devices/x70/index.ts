export { credit as previewCredit } from './parts.json';
import panelData from '@fujimod/emulator-ui/panels/x70.json';
import controls from '../../../../catalog/bodies/x70/controls.json';
import { panelBootCombos } from '../../src/cameras/boot-options';
import type { PhysicalControls } from 'fujimod';
import type { DevicePanel } from '@fujimod/emulator-ui/ui/layout';
export const panel: DevicePanel = {
  ...(panelData as DevicePanel),
  combos: panelBootCombos(controls as PhysicalControls, ['sd', 'firmware_update', 'service']),
};
export const preview = new URL('./preview.png', import.meta.url).href;

export const sdCardBoot = true;
