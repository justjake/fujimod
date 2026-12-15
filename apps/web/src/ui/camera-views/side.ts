import { plateBounds } from './top.ts';
import { box, button, circ, dial, each, group, part, path, text } from './geometry.ts';

// Viewed from behind the camera. Socket order and terminal shapes follow the
// "Parts of the Camera" and specifications pages of the Fujifilm manuals.
// A row is one open panel, with its sockets ordered from top to bottom.
const terminals = {
  mini: ['hdmi', 'Mini HDMI', 11.7],
  micro: ['hdmi', 'Micro HDMI', 7.5],
  full: ['hdmi', 'HDMI (Type A)', 16.8],
  multi: ['usb', 'USB multi-connector', 8.4],
  miniB: ['usb', 'Mini USB', 8.8],
  microB: ['usb', 'Micro USB', 8.6],
  wide: ['usb', 'Micro USB 3.0', 14.1],
  typeC: ['usb', 'USB-C', 10.1],
  combo: ['remote', 'Microphone / Remote release', 7.4],
  largeCombo: ['remote', 'Microphone / Remote release', 8.3],
  release: ['remote', 'Remote release', 7.4],
  mic: ['microphone', 'Microphone', 8.3],
  phones: ['headphones', 'Headphones', 8.3],
  dc: ['dc-in', 'DC input', 8.4],
  lan: ['lan', 'LAN', 14.6],
  sync: ['sync', 'Sync terminal', 8.8],
  av: ['av', 'A/V output', 7.4],
} as const;
type Socket = keyof typeof terminals;
type Panel = Socket[][];
type Layout = { left?: Panel; right?: Panel; bottom?: Panel };
const earlyE: Layout = { left: [['combo', 'mini', 'microB']] };
const micMicro: Panel = [['combo', 'micro', 'microB']];
const micC: Panel = [['largeCombo', 'typeC', 'micro']];
const classic: Panel = [['multi', 'mini']];
const earlyA: Layout = { right: [['microB', 'mini']] };
const smallA: Layout = { right: [['microB', 'micro']] };
const entry: Layout = { left: [['combo']], right: [['micro', 'microB']] };
const entryC: Layout = { left: [['combo']], right: [['micro', 'typeC']] };
const sports: Layout = { left: [['full'], ['mic', 'phones'], ['typeC']], right: [['release']] };
const pocket: Layout = { right: [['multi']], bottom: [['micro']] };
const layouts: Record<string, Layout> = {
  X70: { right: micMicro },
  'X-E1': { left: [['combo', 'mini', 'miniB']] },
  'X-E2': earlyE,
  'X-E2S': earlyE,
  'X-E3': { left: micMicro },
  'X-E4': { left: micC },
  'X-E5': { left: micC },
  'X-Pro1': { right: [['mini', 'multi']] },
  'X-Pro2': { left: [['micro', 'microB', 'combo']] },
  'X-Pro3': { left: [['typeC', 'combo']] },
  'X-T1': earlyE,
  'X-T2': { left: [['mic', 'wide', 'micro', 'release']] },
  'X-T3': { left: [['mic', 'phones', 'typeC', 'micro']], right: [['release']] },
  'X-T4': {
    left: [
      ['mic', 'release'],
      ['micro', 'typeC'],
    ],
  },
  'X-T5': {
    left: [
      ['mic', 'release'],
      ['typeC', 'micro'],
    ],
  },
  'X-T10': { left: micMicro },
  'X-T20': { left: micMicro },
  'X-T30': { left: [['combo', 'typeC', 'micro']] },
  'X-T30 II': { left: [['combo', 'typeC', 'micro']] },
  'X-T30 III': { left: micC },
  'X-T50': { left: micC },
  'X-T100': entry,
  'X-T200': entryC,
  'X-H1': { left: [['mic', 'wide', 'micro', 'release']] },
  'X-H2': sports,
  'X-H2S': sports,
  'X-S10': { left: [['largeCombo'], ['typeC', 'micro']] },
  'X-S20': { left: [['largeCombo'], ['typeC', 'micro']], right: [['phones']] },
  'X-M1': earlyA,
  'X-M5': { right: [['phones'], ['typeC', 'micro']] },
  'X-A1': earlyA,
  'X-A2': earlyA,
  'X-A3': smallA,
  'X-A5': entry,
  'X-A7': entryC,
  'X-A10': smallA,
  'X-A20': smallA,
  X100: { right: classic },
  X100S: { right: classic },
  X100T: { right: [['combo', 'microB', 'micro']] },
  X100F: { right: [['micro', 'combo', 'microB']] },
  X100V: { right: [['combo', 'typeC', 'micro']] },
  X100VI: { right: micC },
  XF10: { right: micMicro },
  X10: { right: classic },
  X20: { right: classic },
  X30: { right: micMicro },
  XF1: { right: classic },
  XQ1: pocket,
  XQ2: pocket,
  'X half': { left: [['typeC']] },
  'X-S1': { left: [['av', 'mini', 'multi', 'mic']] },
  'GFX 50R': { left: [['combo']], right: [['micro']], bottom: [['typeC', 'dc']] },
  'GFX 50S': {
    left: [
      ['dc', 'release'],
      ['wide', 'micro'],
      ['mic', 'phones'],
    ],
  },
  GFX100S: {
    left: [
      ['mic', 'phones'],
      ['typeC', 'micro', 'sync'],
    ],
    right: [['release']],
  },
  'GFX100 II': { left: [['lan'], ['largeCombo', 'full', 'typeC']], right: [['phones']] },
  GFX100RF: { left: [['largeCombo', 'phones', 'typeC', 'micro']] },
};
export function connectorLabel(model: string, id: string): string | undefined {
  for (const panel of Object.values(layouts[model] ?? {}) as Panel[]) {
    for (const row of panel)
      for (const socket of row) if (terminals[socket][0] === id) return terminals[socket][1];
  }
  return undefined;
}

function socketShape(kind: Socket) {
  const height = terminals[kind][2] - 1.15;
  const y = height / 2;
  const id = terminals[kind][0];
  if (kind === 'lan')
    return (
      box(-6, -y, 12, height, 0.72) +
      path('M-5-5H2V-3H4V-2H5V2H4V3H2V5H-5Z', 'thin') +
      each(8, (i) => path('M-4.7 ' + (i - 3.5) * 1.12 + 'h2.4', 'thin'))
    );
  if (id !== 'usb' && id !== 'hdmi') {
    const r = kind === 'sync' ? 3.8 : kind === 'release' || kind === 'combo' ? 2.8 : 3.45;
    return (
      circ(0, 0, r) +
      circ(0, 0, r - 0.65, 'thin') +
      circ(0, 0, r - 1.58, 'light') +
      (kind === 'dc' || kind === 'sync' ? circ(0, 0, 0.64, 'solid') : '')
    );
  }
  if (kind === 'typeC')
    return (
      box(-1.76, -y, 3.52, height, 1.72) +
      box(-1.27, -y + 0.51, 2.54, height - 1.02, 1.2, 'thin') +
      path('M0-2.9V2.9', 'light')
    );
  if (kind === 'wide')
    return (
      path('M-1.75-6.5H.6l1 1v3.8l-.8 1 .8 1v5.3l-1 1h-2.35Z', 'mid') +
      path('M-.3-5.45v3.7M-.3.65V5.5', 'light')
    );
  const width = kind === 'full' ? 5.8 : kind === 'mini' || kind === 'miniB' ? 4.3 : 3.42;
  const x = width / 2;
  const bevel = kind === 'full' ? 1.78 : kind === 'micro' ? 1.05 : 0.78;
  const shell = path(
    `M${-x} ${-y}H${x - bevel}l${bevel} ${bevel}V${y - bevel}l-${bevel} ${bevel}H${-x}Z`,
    'mid',
  );
  return (
    shell +
    path(
      `M${0.58 - x} ${0.69 - y}v${height - 1.38}M${x - 0.5} ${bevel + 0.24 - y}v${height - 2 * bevel - 0.48}`,
      'fine',
    ) +
    path(`M-.23 ${1.42 - y}v${height - 2.84}`, 'light') +
    (height > 9
      ? each(10, (i) => path('M.1 ' + ((i - 4.5) * (height - 3)) / 10 + 'h.45', 'fine'))
      : '')
  );
}

export function terminal(kind: Socket, x: number, y: number, angle = 0) {
  const height = terminals[kind][2],
    width = kind === 'lan' ? 15.8 : kind === 'full' ? 10.2 : 9.15;
  return group(
    x,
    y,
    part(
      terminals[kind][0],
      socketShape(kind),
      box(-width / 2, -height / 2 - 1, width, height + 2, 2.1, 'ink'),
    ),
    'rotate(' + angle + ')',
  );
}

const wellHeight = (row: Socket[]) =>
  row.reduce((total, key) => total + terminals[key][2] + 2.55, 3.4);
function well(row: Socket[], x: number, y: number, hinge = 1) {
  const height = wellHeight(row),
    width = row.includes('lan') ? 19 : 14.2;
  const half = width / 2;
  let offset = 1.7;
  const art = row
    .map((key) => {
      const length = terminals[key][2] + 2.55;
      offset += length;
      return terminal(key, -0.85 * hinge, offset - length / 2);
    })
    .join('');
  return group(
    x,
    y,
    box(-half, 0, width, height, 1.85) +
      box(1.02 - half, 1.1, width - 2.04, height - 2.2, 1.2, 'thin') +
      box(hinge * (half - 1.53) - 0.84, 2, 1.68, height - 4, 0.63, 'shade') +
      path(`M${hinge * (half - 1.53)} 3v${height - 6}`, 'fine') +
      art,
  );
}

// Side elevations use the top plate's fore/aft limits. The rear screen and
// the projecting grip, lens or eyepiece consume the remaining overall depth.
function outline(m: string, d: number, h: number, left: boolean) {
  const { front, back } = plateBounds(m, d);
  const face = d - front,
    span = face - back;
  const bridge = m === 'X-S1',
    x100 = m.startsWith('X100'),
    forty = m === 'X70';
  const big = m.startsWith('GFX'),
    sports = m.startsWith('X-H') || m.startsWith('X-S');
  const hump = m.startsWith('X-T') || sports || m === 'GFX100S' || m === 'GFX100 II';
  const fixed =
    bridge ||
    x100 ||
    forty ||
    m === 'GFX100RF' ||
    ['X10', 'X20', 'X30', 'X half', 'XQ1', 'XQ2', 'XF1', 'XF10'].includes(m);
  const shoulder = hump
    ? h - (big ? 87 : h > 86 ? 74 : 69)
    : left && ['X-E1', 'X-E2', 'X-E2S', 'X100', 'X100S', 'X100T'].includes(m)
      ? 1.5
      : forty
        ? 4.55
        : 5.6;
  const seam = hump ? shoulder + 11 : forty ? 10 : x100 ? 18 : m === 'X-E5' ? 13.8 : 15.5;
  const lug = hump ? seam + 1.5 : forty ? 10 : m === 'X-E5' ? 12.6 : seam + 1.5;
  const radius = bridge
    ? 39
    : big
      ? 37
      : m === 'X half'
        ? 18.7
        : m.startsWith('XQ')
          ? 24
          : h < 70
            ? 26.5
            : x100
              ? 28.4
              : 30;
  const lensY =
    h - (bridge ? 45 : big ? 41 : forty ? 29.4 : h < 70 ? 29 : x100 ? 31.8 : h > 86 ? 36 : 33);
  const crown = hump
    ? path(
        `M.5 ${shoulder + 4}V5Q.5 3 2 3H${back + 4}V1H${face - 3}L${face + 2} ${shoulder - 4}v9Z`,
        'mid',
      ) +
      box(0.5, 3, Math.max(3, back - 1), shoulder + 7, 1.5) +
      path(`M2 4v${shoulder + 4}M${back + 5} 2h17`, 'thin ink') +
      dial(back + 3, shoulder - 7, 19, 7)
    : (left && shoulder < 2 ? '' : dial(back + 1, 0.85, 16.2, shoulder)) +
      (!left && span > 24 ? box(back + span - 10, 1.6, 9, 4.3, 1.3) : '');
  const screen =
    box(0.4, shoulder + 2, back + 1, h - shoulder - 3.5, 1.36) +
    path(`M1.55 ${shoulder + 4}V${h - 3.6}M${back - 0.7} ${shoulder + 4}V${h - 3.6}`, 'thin ink');
  const barrel = group(
    face - 1,
    lensY,
    box(0, 1 - radius, front + 0.65, 2 * radius - 2, 1.1, 'out') +
      (fixed
        ? box(front * 0.56, -radius, front * 0.34, radius * 2, 0.85) +
          each(Math.floor(2 * radius - 2), (i) =>
            path(
              'M' + (front * 0.56 + 0.56) + ' ' + (i + 1.5 - radius) + 'h' + (front * 0.34 - 1.12),
              'fine sm',
            ),
          ) +
          box(front * 0.17, 2 - radius, front * 0.31, radius * 2 - 4, 0.55, 'mid') +
          (bridge ? text(40, 1.2, 'FUJINON', 3.5, 17) : '')
        : path('M2 ' + (2 - radius) + 'v' + (2 * radius - 4), 'thin') +
          (front > 6
            ? box(front - 3.2, 1 - radius, 3.5, 2 * radius - 2, 0.7, 'shade') +
              each(Math.floor((2 * radius - 6) / 2), (i) =>
                path('M' + (front - 2.5) + ' ' + (i * 2 + 3 - radius) + 'h2.1', 'fine'),
              )
            : '')),
  );
  const grip =
    fixed || front < 6
      ? ''
      : group(
          face - 6,
          seam - 4,
          path(
            `M0 0Q${front + 5} -4 ${front + 5} 7V${h - seam - 2}Q${front + 5} ${h - seam + 3} ${front} ${h - seam + 3}H0Z`,
            'mid',
          ) +
            (front > 14
              ? each(4, (i) => path('M' + (front - i * 2) + ' 8v' + (h - seam - 12), 'fine'))
              : '') +
            path(`M1 3Q${front + 3} 0 ${front + 3} 8V${h - seam - 2}`, 'thin ink'),
        );
  const shell =
    box(back, shoulder, span, h - shoulder - 0.38, 2.15, 'out') +
    path(
      `M${back} ${seam}H${face}M${back} ${h - 3.4}H${face}M${back + 1.66} ${seam}V${h - 3.4}M${face - 1.82} ${seam}V${h - 3.4}`,
      'thin ink',
    ) +
    group(
      face - 10,
      lug,
      circ(0, 0, 3.06) + circ(0, 0, 2.38, 'shade') + box(-0.83, -2.8, 1.66, 5.6, 0.73),
    ) +
    group(face - 4, h - 6, circ(0, 0, 1.07, 'shade') + path('M-.55 0H.55M0-.55V.55', 'fine'));
  const art = screen + crown + (left ? grip + barrel : barrel + grip) + shell;
  return {
    art: left ? group(d, 0, art, 'scale(-1 1)') : art,
    x: left ? front + span * 0.55 : back + span * 0.45,
    lug,
  };
}

function focusSwitch(m: string) {
  return part(
    'focus_mode_selector',
    box(-2.42, -10, 4.84, 20, 1.85, 'shade') +
      box(-1.4, -8.8, 2.8, 17.6, 1.25) +
      box(-1.58, 3.8, 3.16, 4.55, 0.9, 'light') +
      each(3, (i) => path('M-1 ' + (5 + i) + 'h2', 'fine')) +
      (m === 'X100' ? ['M', 'S', 'C'] : ['M', 'C', 'S'])
        .map((s, i) => text(5.5, i * 6.5 - 5.5, s, 2.6, 2.31))
        .join(''),
  );
}
const wheelLock = (id: string) =>
  part(
    id,
    box(-2.63, -4.4, 5.26, 8.8, 1.14) +
      box(-1.9, -2.16, 3.8, 5.55, 0.7, 'thin') +
      each(4, (i) => path('M-1.25 ' + (i + 1 - 2.1) + 'h2.5', 'light ink')),
  );

function door(m: string, x: number, y: number, h: number) {
  const height = h - y - 5;
  const lock = [
    'X-T2',
    'X-T3',
    'X-T4',
    'X-T5',
    'X-H1',
    'X-H2',
    'X-H2S',
    'X-Pro3',
    'GFX100 II',
  ].includes(m);
  return group(
    x,
    y,
    part(
      'memory_card_slot_cover',
      box(-8, 0, 16, height, 1.46) + path(`M-6.67 1.43h13.4V${height - 1.43}h-13.4Z`, 'thin ink'),
    ) +
      (lock ? group(-2, height * 0.42, wheelLock('memory_card_slot_cover_latch')) : '') +
      path('M4 4v' + (height - 8), 'fine'),
  );
}

function portBanks(m: string, rows: Panel, x: number, y: number, left: boolean) {
  if (m === 'GFX 50S') {
    return (
      well(rows[0]!, x - 16, y) +
      well(rows[1]!, x - 1.1, y) +
      well(rows[2]!, x + 13.8, y) +
      box(x - 18, y + 35, 32, 32, 1.92) +
      path('M' + (x - 16) + ' ' + (y + 37) + 'h28v28h-28Z', 'thin ink')
    );
  }
  if ((m === 'X-H2' || m === 'X-H2S') && left) {
    return (
      well(rows[0]!, x - 8, y + 3) +
      well(rows[1]!, x + 7, y) +
      well(rows[2]!, x + 7, y + 28) +
      each(4, (i) => box(x - 13 + i * 2.25, y + 31, 0.65, 6, 0.3, 'thin'))
    );
  }
  let next = y;
  return rows
    .map((row) => {
      const art = well(row, x, next, left ? -1 : 1);
      next += wellHeight(row) + 1.55;
      return art;
    })
    .join('');
}
export function side(model: string, view: 'left' | 'right', depth: number, h: number): string {
  const left = view === 'left';
  const rows = layouts[model]?.[view];
  const focus = left && (model.startsWith('X100') || model === 'X-E5');
  const ring = left && model === 'X70';
  const flash = left && ['X-A3', 'X-A5', 'X-A7', 'X-A10', 'X-A20', 'X half'].includes(model);
  const slot =
    !left &&
    [
      'X-T1',
      'X-T2',
      'X-T3',
      'X-T4',
      'X-T5',
      'X-H1',
      'X-H2',
      'X-H2S',
      'X-Pro2',
      'X-Pro3',
      'GFX 50R',
      'GFX 50S',
      'GFX100 II',
      'GFX100RF',
      'GFX100S',
    ].includes(model);
  if (!rows && !focus && !ring && !slot && !flash) return '';
  const { art, x, lug } = outline(model, depth, h, left);
  let detail = '';
  if (focus) detail += group(model === 'X-E5' ? x - 9 : x, h * 0.61, focusSwitch(model));
  if (ring)
    detail += part(
      'control_ring_options_button',
      button(x, 27.4, 3.26),
      circ(x, 27.4, 4.76, 'ink'),
    );
  if (flash)
    detail += group(
      x,
      lug + 10,
      wheelLock(model === 'X half' ? 'flash_switch' : 'flash_pop_up_switch'),
    );
  if (rows) {
    const size =
      model === 'GFX 50S'
        ? 68
        : left && (model === 'X-H2' || model === 'X-H2S')
          ? 46
          : rows.reduce((n, row) => n + wellHeight(row) + 1.55, -1.55);
    const bottom = h - 5 - size;
    const y = flash
      ? lug + 17
      : slot
        ? lug + 4.4
        : Math.min(bottom, lug + Math.max(4.3, (bottom - lug) / 2));
    detail += portBanks(model, rows, x, y, left);
  }
  if (slot) detail += door(model, x, lug + (rows ? wellHeight(rows[0]!) + 6.45 : 6.2), h);
  if (left && model === 'X-H1')
    detail += group(depth - 6, h * 0.56, wheelLock('tilt_lock_release'));
  if (left && model === 'X-T3')
    detail += group(x + 10, h * 0.58, wheelLock('connector_cover_latch'));
  if (left && model === 'X-S1') detail += group(x - 39, h * 0.56, focusSwitch(model));
  return art + detail;
}
