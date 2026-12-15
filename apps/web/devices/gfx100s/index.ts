import panelData from '@fujimod/emulator-ui/panels/gfx100s.json' with { type: 'json' };
import type { DevicePanel } from '@fujimod/emulator-ui/ui/layout';

/** GFX100S's hand-arranged control panel for the generic web control renderer. */
export const panel: DevicePanel = panelData as DevicePanel;
