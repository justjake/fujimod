import { bodies } from './front.ts';
import { top } from './top.ts';
import { rear } from './rear.ts';
import { side } from './side.ts';
import { bottom } from './bottom.ts';

export const viewNames = {
  front: 'Front',
  top: 'Top plate',
  rear: 'Rear',
  left: 'Left side',
  right: 'Right side',
  bottom: 'Bottom',
  chamber: 'Battery chamber',
};
export type View = keyof typeof viewNames;
export interface Drawing {
  view: View;
  /** Bounding dimensions in mm without margins. */
  width: number;
  height: number;
  art: string;
  parts: string[];
}

export function bodyId(model: string) {
  return /^XQ[12]$/.test(model) ? 'xq' : model.replace(/[- ]/g, '').toLowerCase();
}

export const models = bodies.map(([name]) => name);

/** Drawings are authored in millimeters, with the origin at each view's top left.
 * Left and right are as seen by the photographer behind the camera. */
export function drawings(model: string): Drawing[] {
  const spec = bodies.find(([name]) => name === model);
  if (!spec) return [];
  const [name, w, h, d, axis, front] = spec;
  const views: Drawing[] = [];
  function add(view: View, width: number, height: number, art: string) {
    if (!art) return;
    const parts = [
      ...new Set(Array.from(art.matchAll(/data-part="([^"]+)"/g), (match) => match[1])),
    ];
    views.push({ view, width, height, art, parts });
  }
  add('front', w, h, front(name, w, h, axis));
  add('top', w, d, top(name, w, d, w - axis));
  add('rear', w, h, rear(name, w, h, w - axis));
  add('left', d, h, side(name, 'left', d, h));
  add('right', d, h, side(name, 'right', d, h));
  add('bottom', w, d, bottom(name, w, d, axis, false));
  add('chamber', w, d, bottom(name, w, d, axis, true));
  return views;
}

/** Each held action gets one unobstructed view. Never illustrate an incomplete chord. */
export function chordViews(views: Drawing[], hold: readonly { id: string }[]) {
  const byView = new Map<Drawing, string[]>();
  for (const { id } of hold) {
    const preferred = id.startsWith('front_command_dial')
      ? 'front'
      : id.startsWith('rear_command_dial') ||
          id.startsWith('command_') ||
          id.startsWith('sub_command_dial')
        ? 'rear'
        : 'top';
    const options = views.filter((d) => d.parts.includes(id));
    const drawing = options.find((d) => d.view === preferred) ?? options[0];
    if (!drawing) return [];
    const ids = byView.get(drawing) ?? [];
    ids.push(id);
    byView.set(drawing, ids);
  }
  return views.flatMap((drawing) => {
    const ids = byView.get(drawing);
    return ids ? [{ drawing, ids }] : [];
  });
}

/** The same SVG can appear many times on one page. Scope the lens engraving paths
 * to one instance and highlight only groups already present in our artwork. */
export function markup(drawing: Drawing, highlights: readonly string[], prefix: string) {
  return drawing.art
    .replace(
      /(id="|href="#)([\w-]+)"/g,
      (_, attr: string, id: string) => attr + prefix + '-' + id + '"',
    )
    .replace(/data-part="([^"]+)"/g, (attribute: string, id: string) =>
      highlights.some((target) => id === target || id.startsWith(target + '.'))
        ? attribute + ' data-active=""'
        : attribute,
    );
}
