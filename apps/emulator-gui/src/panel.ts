import type { PhysicalControls } from 'fujimod';
import type { ControlInput } from 'fujimod/emulator';
import {
  DEVICE_PANEL_SCHEMA,
  unknownDevicePanelInputIds,
  type DevicePanel,
} from '@fujimod/emulator-ui/ui/layout';
import { defaultLayout } from '@fujimod/emulator-ui/ui/default-layout';
import { bodyPanel } from '@fujimod/emulator-ui/panels';

/** A secondary screen shown as a tile under the rear LCD. */
export interface OtherScreen {
  name: string;
  status: string;
  /** CSS aspect ratio of the real screen. */
  aspect: string;
  /** Drawn by the camera through the main output at its own size. */
  streamed?: boolean;
}

/** Size of the main LCD image; frames at any other size are the viewfinder. */
export interface MainScreen {
  width: number;
  height: number;
}

const MAIN_SCREENS: Record<string, MainScreen> = { xh2: { width: 900, height: 600 } };

/** The body's main LCD size, used to route frames by size. */
export function mainScreen(body: string): MainScreen | undefined {
  const key = body.toLowerCase().replace(/[^a-z0-9]/g, '');
  return MAIN_SCREENS[key] ?? Object.entries(MAIN_SCREENS).find(([id]) => key.startsWith(id))?.[1];
}

const OTHER_SCREENS: Record<string, OtherScreen[]> = {
  xh2: [
    { name: 'Viewfinder', status: 'Off: press VIEW MODE', aspect: '4 / 3', streamed: true },
    { name: 'Top LCD', status: 'Not emulated', aspect: '3 / 2' },
  ],
};

/** The body's other screens (for `xh2`, also `x-h2`, `xh2-520`). */
export function otherScreens(body: string): OtherScreen[] {
  const key = body.toLowerCase().replace(/[^a-z0-9]/g, '');
  return (
    OTHER_SCREENS[key] ??
    Object.entries(OTHER_SCREENS).find(([id]) => key.startsWith(id))?.[1] ??
    []
  );
}

/**
 * Build the panel from the native session's own input catalog: the body's
 * hand-arranged panel (packages/emulator-ui/src/panels/<body>.json, shared
 * with the web app) when its inputs are in the session. The X-H2 layout also shows
 * controls that are still unwired, using the renderer’s disabled state.
 */
export function nativePanel(
  body: string,
  inputs: ControlInput[],
  controls: PhysicalControls,
): DevicePanel {
  const device = bodyPanel(body);
  if (
    device?.schema === DEVICE_PANEL_SCHEMA &&
    (device.body === 'xh2' ||
      device.body === 'xt3' ||
      unknownDevicePanelInputIds(device, inputs).length === 0)
  )
    return { ...device, body };
  const layout = defaultLayout(inputs, controls);
  return { ...layout, body };
}
