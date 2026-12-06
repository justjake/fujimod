import type { PhysicalControls } from 'fujimod';
import type { ControlInput } from 'fujimod/emulator';
import {
  DEVICE_PANEL_SCHEMA,
  unknownDevicePanelInputIds,
  type DevicePanel,
} from '@fujimod/emulator-ui/ui/layout';
import { defaultLayout } from '@fujimod/emulator-ui/ui/default-layout';
import { bodyPanel } from '@fujimod/emulator-ui/panels';

/**
 * Build the panel from the native session's own input catalog: the body's
 * hand-arranged panel (packages/emulator-ui/src/panels/<body>.json, shared
 * with the web app) when every input it names is in the session, otherwise
 * the default layout of the supported controls.
 */
export function nativePanel(
  body: string,
  inputs: ControlInput[],
  controls: PhysicalControls,
): DevicePanel {
  const device = bodyPanel(body);
  if (
    device?.schema === DEVICE_PANEL_SCHEMA &&
    unknownDevicePanelInputIds(device, inputs).length === 0
  )
    return { ...device, body };
  const layout = defaultLayout(inputs, controls);
  return { ...layout, body };
}
