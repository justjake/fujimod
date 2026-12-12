import { box, button, circ, each, group, part, path, text } from './geometry.ts';
import { terminal } from './side.ts';
import { plateBounds } from './top.ts';

// The bottom is seen with the lens at the top, grip on the left. All offsets
// are in mm. The tripod socket on these bodies sits toward the battery door
// rather than directly on the optical axis. Positions are illustrative.
const socketX: Record<string, number> = {
  X70: 54,
  'X-E1': 52,
  'X-E2': 52,
  'X-E2S': 52,
  'X-E3': 54.7,
  'X-T10': 51,
  'X-T20': 51,
  'X-T30': 51,
  'X-T30 II': 51,
  'X-T30 III': 51,
  'X-T50': 53,
  'X-T100': 52,
  'X-T200': 52,
  'X-Pro1': 55,
  'X-A1': 50,
  'X-A2': 50,
  'X-A3': 50,
  'X-A5': 50,
  'X-A7': 51,
  'X-A10': 50,
  'X-A20': 50,
  'X-M1': 50,
  'X-M5': 50,
  X100: 55,
  X100S: 55,
  X100T: 55,
  X100F: 55,
  X100V: 64,
  X100VI: 64,
  X10: 50,
  X20: 50,
  X30: 52,
  XF10: 51,
  XF1: 46,
  XQ1: 45,
  XQ2: 45,
  'X half': 50,
};
const sideStorage = new Set([
  'X-T1',
  'X-T2',
  'X-T3',
  'X-T4',
  'X-T5',
  'X-Pro2',
  'X-Pro3',
  'X-H1',
  'X-H2',
  'X-H2S',
  'X-S1',
  'GFX 50R',
  'GFX 50S',
  'GFX100S',
  'GFX100 II',
  'GFX100RF',
]);
const gripContacts = new Set([
  'X-T1',
  'X-T2',
  'X-T3',
  'X-H1',
  'X-H2',
  'X-H2S',
  'GFX 50S',
  'GFX100 II',
]);
const deepGrip = new Set([
  'X-S1',
  'X-S10',
  'X-S20',
  'X-H1',
  'X-H2',
  'X-H2S',
  'GFX100S',
  'GFX100 II',
]);
const fixedLens = new Set([
  'X70',
  'X10',
  'X20',
  'X30',
  'X100',
  'X100S',
  'X100T',
  'X100F',
  'X100V',
  'X100VI',
  'XF10',
  'XF1',
  'XQ1',
  'XQ2',
  'X half',
  'GFX100RF',
  'X-S1',
]);

function screw(x: number, y: number) {
  return group(
    x,
    y,
    circ(0, 0, 1.16, 'thin') + path('M-.64 0H.64M0-.64V.64', 'fine'),
    'rotate(22)',
  );
}
function tripod(x: number, y: number) {
  return group(
    x,
    y,
    part(
      'tripod_socket',
      circ(0, 0, 4.26, 'thin') +
        circ(0, 0, 3.68, 'light') +
        circ(0, 0, 2.97, 'mid') +
        path('M-2.15-1.15a2.45 2.45 0 0 1 3.3-1.04M1.7 1.7a2.35 2.35 0 0 1-3.48 0', 'fine'),
      circ(0, 0, 5.97, 'ink'),
    ),
  );
}
function lockSwitch(x: number, y: number, vertical: boolean) {
  return group(
    x,
    y,
    part(
      'battery_chamber_cover_latch',
      box(-5.4, -3.55, 10.8, 7.1, 1.35, 'shade') +
        box(-4.84, -2.88, 9.68, 5.76, 1.04, 'thin') +
        box(-3.28, -2.46, 6.45, 4.92, 0.7) +
        each(5, (i) => path('M' + (i - 2) + ' -1.73v3.46', 'fine')),
      box(-6.9, -4.94, 13.8, 9.88, 2, 'ink'),
    ),
    vertical ? 'rotate(90)' : '',
  );
}

// Cover swung out to the edge. The slim slot beside the battery is present
// only when the SD card goes in the same compartment.
function batteryBay(w: number, h: number, slot: boolean, sideways: boolean) {
  const artWidth = sideways ? h : w,
    artHeight = sideways ? w : h;
  const center = artHeight / 2 + (slot ? 2.32 : 0);
  const batteryHeight = Math.min(19, artHeight - (slot ? 9.1 : 4.3));
  const notch = artWidth - 7.8;
  const sdWidth = Math.min(25.9, artWidth - 9);
  const latchX = 5;
  const recess =
    box(0.3, 0.3, artWidth - 0.6, artHeight - 0.6, 1.48, 'mid') +
    box(1.08, 1.08, artWidth - 2.16, artHeight - 2.16, 1.04, 'thin');
  const sd = slot
    ? group(
        artWidth / 2,
        4.22,
        part(
          'sd_card_slot',
          box(-sdWidth / 2, -1.48, sdWidth, 2.96, 0.41) +
            path(`M${1 - sdWidth / 2} .43h${sdWidth - 4}l1.12-.8`, 'light ink') +
            each(7, (i) => path('M' + (i * 1.74 - 6.1) + ' -.96v.66', 'fine')),
          box(-sdWidth / 2 - 1.35, -2.5, sdWidth + 2.7, 5, 0.78, 'ink'),
        ),
      )
    : '';
  const cell = group(
    0,
    center,
    part(
      'battery_chamber',
      box(5.93, -batteryHeight / 2, notch, batteryHeight, 1.52, 'mid') +
        box(7.1, 1.06 - batteryHeight / 2, notch - 2.26, batteryHeight - 2.12, 0.75, 'thin') +
        path('M9.1-1.9l2.72 1.9-2.72 1.9Z', 'dot') +
        each(3, (i) => box(artWidth - 6.4, i * 2.45 - 2.9, 2.15, 1.11, 0.26, 'shade')),
    ),
  );
  const latch = group(
    latchX,
    center,
    part(
      'battery_latch',
      box(-2.68, -4.7, 3.25, 9.4, 1.35, 'shade') +
        path('M-1.84-2.69h2.58l2.06 1.34v2.7L.74 2.69h-2.58Z', 'light') +
        path('M-.63-1.84v3.68M.52-1.44v2.88', 'fine'),
      box(-3.47, -5.38, 7.6, 10.76, 2.21, 'ink'),
    ),
  );
  const art = recess + sd + cell + latch;
  return (
    (sideways ? group(w, 0, art, 'rotate(90)') : art) +
    box(w - 1.16, 1, 2.38, h - 2, 0.68, 'mid') +
    path('M' + w + ' 2v' + (h - 4), 'fine')
  );
}

function compartment(m: string, w: number, h: number, open: boolean) {
  const deep = deepGrip.has(m);
  const hinge =
    box(w - 2.37, 0.5, 2.37, h - 1, 0.44, 'shade') +
    each(3, (i) => path('M' + (w - 2.28) + ' ' + (1.3 + (i * (h - 2.6)) / 2) + 'h2.14', 'fine'));
  if (open) return batteryBay(w, h, !sideStorage.has(m), deep);
  const late = ['X100V', 'X100VI', 'X-E4', 'X-E5', 'X-M5'].includes(m);
  const early = ['X-E1', 'X-E2', 'X-E2S', 'X70', 'X-T10', 'X-T20', 'X-A1', 'X-A2', 'X-M1'].includes(
    m,
  );
  const lockX = deep ? 6.5 : m === 'X70' ? 14 : w * 0.44;
  const lockY = h * 0.45;
  const lid = part(
    'battery_chamber_cover',
    box(0, 0, w, h, 1.92, 'mid') +
      hinge +
      path('M.38 3.65h3.66v6.8H.38', 'thin ink') +
      (early
        ? box(w - 11, 1.9, 6.7, h - 3.8, 0.36, 'thin') +
          each(6, (i) =>
            path('M' + (w - 9.87) + ' ' + (3.54 + (i * (h - 7.3)) / 5) + 'h4.48', 'fine'),
          ) +
          text(w * 0.42, h - 2.65, 'FUJIFILM', 1.61, 10.2, 'sm')
        : ''),
  );
  return lid + (m === 'X half' ? '' : lockSwitch(lockX, lockY, late || deep));
}

function projection(m: string, x: number, front: number) {
  if (!fixedLens.has(m)) {
    const r = m.startsWith('GFX') ? 37 : 28.25;
    return group(
      x,
      front,
      box(-r, -3.52, 2 * r, 4.65, 1.24, 'mid') +
        path('M' + (1 - r) + ' -1.31h' + (2 * r - 2), 'thin ink') +
        box(-1.09, -3.68, 2.18, 1.36, 0.32, 'dot'),
    );
  }
  const r =
    m === 'X-S1'
      ? 39
      : m === 'X half'
        ? 18.8
        : m === 'GFX100RF'
          ? 31
          : m.startsWith('XQ')
            ? 24.4
            : 26.5;
  const knurl = Math.min(6, front * 0.38);
  return group(
    x,
    0,
    box(1.3 - r, 0.36, 2 * r - 2.6, front + 1, 1.82, 'out') +
      box(-r, 2.17, 2 * r, knurl, 0.73) +
      each(Math.floor(2 * r - 2), (i) =>
        path('M' + (1.37 - r + i) + ' 2.81v' + (knurl - 1.25), 'fine sm'),
      ) +
      (front > 10 ? box(0.75 - r, front - 5.1, 2 * r - 1.5, 5.58, 0.86, 'mid') : '') +
      (m === 'X-S1' ? each(5, (i) => path('M-37 ' + (12 + i * 14) + 'h74', 'thin ink')) : ''),
  );
}

function basePorts(m: string, w: number, cy: number) {
  if (m === 'GFX 50R')
    return (
      box(w - 35, cy - 10, 28, 20, 1.9) +
      terminal('typeC', w - 21, cy - 4.8, 90) +
      terminal('dc', w - 21, cy + 4.9)
    );
  if (m === 'XQ1' || m === 'XQ2')
    return box(w - 29, cy - 5.5, 17, 11, 1.5) + terminal('micro', w - 20.5, cy, 90);
  if (m === 'X-E5')
    return group(
      w - 8,
      cy - 6,
      part(
        'bluetooth_button',
        button(0, 0, 3.65) +
          path('M-1.25-1.05L1.14 1.12 0 2.13V-2.13L1.14-1.12-1.25 1.05', 'light ink'),
        circ(0, 0, 5, 'ink'),
      ) + each(4, (i) => box(-2.14, 8 + i * 1.61, 4.28, 0.63, 0.3, 'thin')),
    );
  if (gripContacts.has(m))
    return part(
      'vertical_battery_grip_connector_cover',
      box(w - 39, cy - 9, 32, 18, 2.18, 'mid') +
        box(w - 37.71, cy - 7.71, 29.42, 15.42, 1.48, 'thin'),
    );
  if (m === 'X100VI' || m === 'X100V')
    return group(
      w - 11,
      cy,
      box(-3, -0.6, 6, 1.2, 0.45, 'thin') +
        box(-1.58, -3, 3.16, 1.04, 0.4, 'thin') +
        box(-1.58, 1.96, 3.16, 1.04, 0.4, 'thin'),
    );
  return each(3, (i) => box(w - 12, cy - 3.85 + i * 2.1, 4.53, 0.95, 0.43, 'thin'));
}

export function bottom(model: string, w: number, d: number, axis: number, open: boolean): string {
  // The GFX 50S battery is loaded from the side.
  if (open && model === 'GFX 50S') return '';
  const { front, back } = plateBounds(model, d);
  const span = d - front - back;
  const socket = socketX[model] ?? axis,
    cy = front + span * 0.5;
  const deep = deepGrip.has(model);
  const gripWidth = deep ? 42 : model === 'X70' ? 26 : 32;
  const nose = deep ? (model === 'X-S1' ? 61 : front * 0.08) : front * 0.52;
  const screenLeft = w - Math.min(w * 0.78, 91);
  const rear = d - back,
    screenDepth = Math.min(5.5, back);
  const finder =
    back > 6 && model !== 'GFX 50S' && model !== 'GFX 50R' && model !== 'GFX100RF'
      ? group(
          axis,
          rear,
          box(-16, 0, 32, back - 0.33, 2.46, 'mid') +
            box(-13, 1, 26, back - 2.3, 1.84, 'thin') +
            path('M-9 ' + (back - 2.82) + 'h18', 'fine'),
        )
      : '';
  const grip =
    front >= 5 && model !== 'X half' && model !== 'X-E4'
      ? path(
          `M1 ${front + 4}Q1 ${nose} 11 ${nose}H${gripWidth - 14}Q${gripWidth - 4} ${nose} ${gripWidth} ${front + 4}Z`,
          'mid',
        )
      : '';
  const width = deep ? 33 : Math.min(47, socket - 9);
  const height = deep ? Math.min(43, span + front - nose - 12) : Math.min(25, span - 3.96);
  const lidY = deep ? front + span - 3.4 - height : front + 1.56;
  const shell =
    finder +
    box(screenLeft, rear - 1, w - screenLeft - 5, screenDepth + 0.68, 1.23) +
    path('M' + (screenLeft + 2) + ' ' + (rear + screenDepth - 1.68) + 'H' + (w - 8), 'thin ink') +
    projection(model, axis, front) +
    grip +
    box(0.36, front, w - 0.72, span, 3.49, 'out') +
    path(`M${deep ? 39 : width + 3} ${cy}H${socket - 5}M${socket + 5} ${cy}H${w - 16}`, 'fine') +
    screw(w - 3.8, front + 4.45) +
    screw(w - 3.8, d - back - 4.45) +
    screw(socket - 1.1, cy - 6.93) +
    screw(socket - 1.1, cy + 6.93);
  const bay = model === 'GFX 50S' ? '' : group(2.26, lidY, compartment(model, width, height, open));
  return shell + bay + tripod(socket, cy) + basePorts(model, w, cy);
}
