import data from './walkthrough.generated.json?raw';

interface Frame {
  sheet: string;
  count: number;
  rows: number[];
}

export interface Region {
  width: number;
  height: number;
  captures: { image: string; left: number; top: number; height: number }[];
  links: { to: string; label: string; box: number[] }[];
}

interface Screen {
  body: number;
  header?: number;
  footer?: number;
  models?: number;
  halation?: number;
}

interface Study {
  images: Record<string, Frame>;
  regions: Region[];
  screens: Record<string, Screen>;
}

// The export contains only geometry, image references and local transitions.
export const study: Study = JSON.parse(data);

export function destination(hash: string) {
  const [, mode, id] = /^(?:(models|halation|effects)-)?(.*)$/.exec(hash) ?? [];
  const key = Object.hasOwn(study.screens, id) ? id : 'camera';
  const screen = study.screens[key];
  const menu = mode === 'models' || mode === 'halation' ? screen[mode] : undefined;
  return { key, screen, menu, end: mode === 'effects', mode };
}
