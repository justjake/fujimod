export const group = (x: number, y: number, s: string, more = '') =>
  `<g transform="translate(${x} ${y}) ${more}">${s}</g>`;
export const each = (n: number, fn: (i: number) => string) =>
  Array.from({ length: n }, (_, i) => fn(i)).join('');
export const path = (d: string, c = 'mid ink') => `<path class="${c}" d="${d}"/>`;
export const circ = (x: number, y: number, r: number, c = 'mid') =>
  `<circle class="${c}" cx="${x}" cy="${y}" r="${r}"/>`;
export const box = (x: number, y: number, w: number, h: number, r: number, c = 'mid') =>
  `<rect class="${c}" x="${x}" y="${y}" width="${w}" height="${h}" rx="${r}"/>`;
export const text = (x: number, y: number, s: string, size: number, w: number, c = '') =>
  `<text class="${c}" x="${x}" y="${y}" font-size="${size}" textLength="${w}" lengthAdjust="spacingAndGlyphs">${s}</text>`;
export function dial(x: number, y: number, w: number, h: number, lock = false) {
  const n = Math.round(w / 1.18);
  return group(
    x,
    y,
    (lock ? box(w * 0.38, -1, w * 0.24, 1.6, 0.4, 'mid') : '') +
      box(0, 0, w, h, 1, 'need') +
      path(`M.7 ${h - 1.2}H${w - 0.7}M1 .9H${w - 1}`, 'thin sm') +
      each(n - 1, (i) =>
        path(`M${(((i + 1) * w) / n).toFixed(2)} 1.35v${Math.max(0.6, h - 3)}`, 'fine sm'),
      ) +
      path(`M${w * 0.5} .3v1.6`, 'light micro'),
  );
}
export const shutter = (x: number, y: number) =>
  group(
    x,
    y,
    box(-6, 2.6, 13.5, 2.6, 0.7) +
      box(-4.6, 0.9, 9.2, 2.6, 0.6, 'mid') +
      box(-2.5, 0, 5, 1.1, 0.5, 'thin sm') +
      path('M-4.4 2.1h8.8', 'thin sm'),
  );
export const roller = (x: number, y: number, w = 13) =>
  group(
    x,
    y,
    box(-w / 2 - 1, -1.95, w + 2, 4.1, 1, 'shade') +
      box(-w / 2, -1.5, w, 3, 0.75, 'mid sm') +
      each(w - 2, (i) => path(`M${i + 1.5 - w / 2}-.95V1`, 'fine sm')),
  );
export function lugs(w: number, y: number, slotted = false) {
  const left = slotted
    ? box(-3.7, -1.1, 6, 2.2, 0.8, 'mid')
    : path('M2-3.1h-3a3.1 3.1 0 1 0 0 6.2h3Z', 'mid') + circ(-1, 0, 1.3, 'thin sm');
  return group(0, y, left) + group(w, y, left, 'scale(-1 1)');
}
export const lamp = (x: number, y: number, r = 2.25) =>
  circ(x, y, r, 'mid') +
  circ(x, y, r * 0.6, 'solid') +
  circ(x + 0.4, y + 0.4, r * 0.29, 'dot micro');
export const button = (x: number, y: number, r = 3.85) =>
  circ(x, y, r, 'mid') +
  circ(x, y, r - 0.95, 'thin sm') +
  path(`M${x - r + 0.8} ${y}a${r - 0.8} ${r - 0.8} 0 0 1 ${r - 0.8} ${0.8 - r}`, 'light micro ink');
export function focus(x: number, y: number, tilt = 0) {
  return group(
    x,
    y,
    circ(0, 0, 6.3, 'mid') +
      circ(0, 0, 4.7, 'thin sm') +
      group(
        0,
        0,
        box(-1.25, -0.3, 2.5, 5.7, 1, 'shade sm') + path('M0-4.6V-.9', 'out ink'),
        'rotate(' + tilt + ')',
      ) +
      text(-5.5, -5.1, 'M', 2.5, 2.25, 'sm') +
      text(-2.25, -6.85, 'C', 2.5, 1.9, 'sm') +
      text(1.1, -7.15, 'S', 2.5, 1.8, 'sm'),
  );
}

/** A physical part or specific action. Optional emphasis sits in drawing coordinates. */
export function part(id: string, art: string, halo = ''): string {
  return (
    '<g data-part="' + id + '">' + art + (halo ? '<g class="halo">' + halo + '</g>' : '') + '</g>'
  );
}
