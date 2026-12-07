import type { DevicePanel } from '../ui/layout';

/**
 * Hand-arranged body panels, one `<body>.json` per catalog body id, shared by
 * the web app and the desktop window. A body without one gets the default
 * layout.
 */
const files = import.meta.glob<DevicePanel>('./*.json', { eager: true, import: 'default' });

export const BODY_PANELS: Readonly<Record<string, DevicePanel>> = Object.fromEntries(
  Object.entries(files).map(([path, panel]) => [path.slice('./'.length, -'.json'.length), panel]),
);

/** The hand-arranged panel for a catalog body id such as `xt20`. */
export function bodyPanel(body: string): DevicePanel | undefined {
  return BODY_PANELS[body];
}
