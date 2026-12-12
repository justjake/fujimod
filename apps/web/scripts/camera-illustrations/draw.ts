// Original front elevations. Coordinates are millimeters. At thumbnail sizes the
// fine engraving drops out and the contours become heavier.
const style = `
svg{stroke-linejoin:round;stroke-linecap:round;fill:#010101;stroke:#c7c7cc;stroke-width:.78}
.out{stroke:#ddd;stroke-width:.98}
.mid{stroke:#a7a7ac;stroke-width:.7}
.shade{stroke:#606065;stroke-width:.63}
.thin{stroke:#85858a;stroke-width:.44}
.light{stroke:#e3e3e7;stroke-width:.6}
.solid{fill:#d1d1d6;stroke:none}
.dot{fill:#959599;stroke:none}
.ink{fill:none}
.fine{stroke:#87878d;stroke-width:.36;fill:none}
text{font-family:Arial,Helvetica,sans-serif;fill:#eee;stroke:none;font-weight:600;letter-spacing:.14px;text-anchor:middle}
@media(max-width:255px){
 .micro{display:none}
 .out{stroke-width:1.16}
 .mid{stroke-width:.84}
 .thin{stroke-width:.6}
 .shade{stroke-width:.75}
}
@media(max-width:155px){
 .sm{display:none}
 .out{stroke-width:1.5}
 .mid{stroke-width:1;stroke:#b4b4b9}
 .shade{stroke-width:.9;stroke:#8e8e93}
 .light{stroke-width:1}
 .thin{stroke-width:.78}
 .need{stroke-width:1.25}
}
@media(max-width:90px){
 .out{stroke-width:2}
 .mid{stroke-width:1.55}
 .shade{stroke-width:1.3}
 .need{stroke-width:1.8}
}`;
const group = (x: number, y: number, s: string, more = '') =>
  `<g transform="translate(${x} ${y}) ${more}">${s}</g>`;
const each = (n: number, fn: (i: number) => string) =>
  Array.from({ length: n }, (_, i) => fn(i)).join('');
const path = (d: string, c = 'mid ink') => `<path class="${c}" d="${d}"/>`;
const circ = (x: number, y: number, r: number, c = 'mid') =>
  `<circle class="${c}" cx="${x}" cy="${y}" r="${r}"/>`;
const box = (x: number, y: number, w: number, h: number, r: number, c = 'mid') =>
  `<rect class="${c}" x="${x}" y="${y}" width="${w}" height="${h}" rx="${r}"/>`;
const text = (x: number, y: number, s: string, size: number, w: number, c = '') =>
  `<text class="${c}" x="${x}" y="${y}" font-size="${size}" textLength="${w}" lengthAdjust="spacingAndGlyphs">${s}</text>`;
function dial(x: number, y: number, w: number, h: number, lock = false) {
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
const shutter = (x: number, y: number) =>
  group(
    x,
    y,
    box(-6, 2.6, 13.5, 2.6, 0.7) +
      box(-4.6, 0.9, 9.2, 2.6, 0.6, 'mid') +
      box(-2.5, 0, 5, 1.1, 0.5, 'thin sm') +
      path('M-4.4 2.1h8.8', 'thin sm'),
  );
const roller = (x: number, y: number, w = 13) =>
  group(
    x,
    y,
    box(-w / 2 - 1, -1.95, w + 2, 4.1, 1, 'shade') +
      box(-w / 2, -1.5, w, 3, 0.75, 'mid sm') +
      each(w - 2, (i) => path(`M${i + 1.5 - w / 2}-.95V1`, 'fine sm')),
  );
function lugs(w: number, y: number, slotted = false) {
  const left = slotted
    ? box(-3.7, -1.1, 6, 2.2, 0.8, 'mid')
    : path('M2-3.1h-3a3.1 3.1 0 1 0 0 6.2h3Z', 'mid') + circ(-1, 0, 1.3, 'thin sm');
  return group(0, y, left) + group(w, y, left, 'scale(-1 1)');
}
const lamp = (x: number, y: number, r = 2.25) =>
  circ(x, y, r, 'mid') +
  circ(x, y, r * 0.6, 'solid') +
  circ(x + 0.4, y + 0.4, r * 0.29, 'dot micro');
const button = (x: number, y: number, r = 3.85) =>
  circ(x, y, r, 'mid') +
  circ(x, y, r - 0.95, 'thin sm') +
  path(`M${x - r + 0.8} ${y}a${r - 0.8} ${r - 0.8} 0 0 1 ${r - 0.8} ${0.8 - r}`, 'light micro ink');
function focus(x: number, y: number, tilt = 0) {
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
function mount(x: number, y: number, hood = false) {
  const radius = 25;
  return group(
    x,
    y,
    path('M-26 9l-5.2 9.6a5.7 5.7 0 0 0 7 8.1l10.4-3.5Z', 'shade') +
      button(-26.1, 21.25, 4.1) +
      path('M-27.7 19.6l3.2 3.3', 'mid ink') +
      (hood ? circ(0, 0, 30.9, 'shade') : '') +
      circ(0, 0, 28.7, 'out') +
      circ(0, 0, 27.65, 'thin sm') +
      circ(0, 0, 22, 'mid need') +
      circ(0, 0, 20.7, 'shade sm') +
      path('M-19.8 1a19.8 19.8 0 0 1 39.6 0M-19.5 2v5l6 6h27l6-6V2', 'fine micro') +
      box(-13.8, -10, 27.6, 20, 0.6, 'thin sm') +
      box(-11.95, -8, 23.9, 16, 0.2, 'need') +
      path('M-13 10.8h26M-17.5-7v14M17.5-7v14', 'fine micro') +
      each(6, (i) =>
        group(
          0,
          0,
          circ(radius, 0, 1.36, 'dot') +
            circ(radius, 0, 1.18, 'thin sm') +
            path('M24.35 0h1.3M25-.65v1.3', 'fine sm'),
          'rotate(' + i * 60 + ')',
        ),
      ) +
      circ(-21.4, -12.8, 1.2, 'solid') +
      circ(-17.5, 17.3, 0.8, 'dot sm') +
      path('M-10 15.8q10 6 20 0', 'shade sm ink') +
      each(10, (i) =>
        group(
          0,
          0,
          box(-0.37, 16.15, 0.74, 1.45, 0.22, 'solid'),
          'rotate(' + (i - 4.5) * 6.55 + ')',
        ),
      ) +
      each(3, (i) =>
        group(
          0,
          0,
          path('M-8.7-21.2A23 23 0 0 1 8.7-21.2', 'fine micro'),
          'rotate(' + (i * 120 + 7) + ')',
        ),
      ),
  );
}
function flash(x: number, y: number, w: number, h: number) {
  return group(
    x,
    y,
    box(0, 0, w, h, 0.95, 'need') +
      box(1, 0.8, w - 2, h - 1.6, 0.4, 'thin sm') +
      each(Math.floor((w - 3) / 0.74), (i) =>
        path(`M${1.7 + i * 0.74} 1.2V${h - 1.1}`, 'fine micro'),
      ),
  );
}
function lens(x: number, y: number, small = false) {
  const para = small ? 'SUPER EBC f=18.5mm 1:2.8' : 'SUPER EBC f=23mm 1:2';
  return group(
    x,
    y,
    path('M-26-7l-4 1.8V5.2l4 1.8m52 0 4-1.8V-5.2L26-7', 'mid') +
      circ(0, 0, 28.3, 'mid') +
      circ(0, 0, 26.85, 'thin sm') +
      each(120, (i) => group(0, 0, path('M0-27v-.87', 'fine micro'), 'rotate(' + i * 3 + ')')) +
      circ(0, 0, 24.4, 'out') +
      circ(0, 0, 23.1, 'thin sm') +
      circ(0, 0, 20.2, 'mid') +
      circ(0, 0, 19.25, 'thin micro') +
      circ(0, 0, 14.6, 'shade') +
      `<g class="sm"><path id="top" d="M-17 0A17 17 0 0 1 17 0" fill="none" stroke="none"/><path id="bottom" d="M-17 0A17 17 0 0 0 17 0" fill="none" stroke="none"/>
 <text font-size="2.25" dy=".82" style="letter-spacing:.45px"><textPath href="#top" startOffset="50%">FUJINON ASPHERICAL LENS</textPath></text>
 <text font-size="2.25" dy=".85" style="letter-spacing:.46px"><textPath href="#bottom" startOffset="50%">${para}</textPath></text></g>` +
      circ(0, 0, 12.35, 'thin sm') +
      circ(0, 0, 9.7, 'need') +
      circ(0, 0, 8.4, 'thin sm') +
      circ(0, 0, small ? 4.4 : 5.8, 'mid') +
      circ(0, 0, small ? 2.75 : 4.5, 'shade sm') +
      path('M-7.1-2.2A7.45 7.45 0 0 1-2-7.15', 'out ink') +
      path('M3.1 6.6A7.3 7.3 0 0 0 6 4', 'light ink sm') +
      circ(-1.85, -1.75, 0.95, 'solid sm') +
      circ(1.1, 1.9, 0.45, 'dot micro'),
  );
}
function compact(_model: string, w: number, h: number) {
  return (
    lugs(w, 10) +
    dial(1, 1, 15, 5) +
    shutter(23, 0.5) +
    dial(33, 1, 19, 5) +
    box(57, 0, 18, 2, 0.4, 'shade') +
    path(
      'M0 6Q0 4.5 2 4.5H50Q52 4.5 53 1H108Q112.5 1 112.5 3V62Q112.5 64.4 110 64.4H2Q0 64.4 0 62Z',
      'out',
    ) +
    path('M0 10H112M0 62H112', 'mid ink') +
    path('M3 5v9M109 2V62M51 5h-47', 'thin sm ink') +
    path(
      'M2 14H17Q20 14 21 19L23 27Q23 30 27 33Q29 35 29 39V51Q29 61 20 61H2Q0 61 0 58V17Q0 14 2 14Z',
      'mid',
    ) +
    path('M1.5 15.7H16q3 0 4 5l2 8q.5 2.8 4 5.8q1.5 1 1.5 5V51q0 8-8 8H1.5', 'thin sm ink') +
    lamp(46.2, 10) +
    flash(91, 3.2, 14.5, 4.85) +
    lens(67.5, h - 29.4, true) +
    focus(104, 37.5, 30)
  );
}
const rangefinderWindow = (m: string) =>
  m === 'X100' || m === 'X100S'
    ? box(84.6, 5, 2.3, 6.15, 1, 'mid')
    : circ(86.2, 8.1, 1.15, 'shade');
function rangefinder(m: string, w: number, h: number) {
  const t = ['X100', 'X100S', 'X100T'].includes(m),
    v = m === 'X100V',
    vi = m === 'X100VI',
    modern = v || vi;
  const line = modern ? 21.2 : t ? 16 : 17,
    start = modern ? 6 : 5.5;
  const cx = modern ? 74.8 : 75.7,
    cy = h - 31.8;
  const grip = t ? (m === 'X100T' ? 27 : 21) : vi ? 25.2 : 23;
  return (
    lugs(w, modern ? 18 : t ? 20 : 16) +
    dial(1, 2, 16, 5) +
    shutter(23.5, 1) +
    dial(32, 0.65, 19.5, 6) +
    box(65, 0, 19, 1.85, 0.25, 'shade') +
    path(
      `M0 ${start + 2}Q0 ${start} 3 ${start}H47Q50 ${start} 52 .75H${w - 4}Q${w} .75 ${w} 2.8V${h - 2}Q${w} ${h} ${w - 2} ${h}H2Q0 ${h} 0 ${h - 2}Z`,
      'out',
    ) +
    path(`M0 ${line}H${w}M0 ${h - 3.2}H${w}`) +
    path(
      `M3 ${start + 0.5}V${line}M${w - 4} 1.7V${h - 4}M${grip - 1.7} ${start + 1}V${line - 1}`,
      'thin sm ink',
    ) +
    path(
      `M${grip} ${start}V${line}Q${grip - 3} 34 ${grip - 2} 51L${grip} ${h - 3.2}`,
      'shade ink',
    ) +
    (t ? '' : roller(22.4, modern ? 14 : 12.5, 12)) +
    group(
      t ? 40.4 : 41.5,
      t ? 20 : modern ? 15.8 : 19,
      box(-1.65, -10.3, 3.3, 9, 1.2, 'mid') +
        path('M0-9v2.7', 'light sm') +
        button(0, 0, modern ? 4.95 : 4.55) +
        path('M-2.6-1.4L0-3V3l-2.6-1.4Z', 'shade sm'),
    ) +
    lamp(t ? 51.5 : 54, t ? 21 : modern ? 7.5 : 8.6, 2.05) +
    flash(modern ? 61 : 61.3, modern ? 5.8 : 5.1, modern ? 15.4 : 14.4, modern ? 3.65 : 5.6) +
    rangefinderWindow(m) +
    group(
      w - 30,
      modern ? 3 : 3.1,
      box(0, 0, 22.5, modern ? 15.6 : 14.7, 1.1, 'mid') +
        box(1.5, 1.35, 19.5, modern ? 12.8 : 12, 0.65, 'thin sm') +
        box(4.05, 2.9, 14.5, 9.2, 1.25, 'shade') +
        box(8.25, 4.7, 6.1, 5.3, 2.2, 'mid') +
        path('M9.6 6.9q0-1 1.5-1', 'light sm ink'),
    ) +
    (t && m !== 'X100' ? text(w - 11, h - 6, m === 'X100T' ? 'T' : 'S', 6, 5) : '') +
    lens(cx, cy)
  );
}
function xE(m: string, w: number, h: number) {
  const early = m === 'X-E1' || m === 'X-E2' || m === 'X-E2S',
    s = m === 'X-E2S',
    third = m === 'X-E3',
    last = m === 'X-E5';
  const y = early ? 15.5 : third ? 14.5 : last ? 18.1 : 15.8,
    cx = early ? 72.5 : third ? 70.4 : last ? 70.2 : 69.2,
    cy = h - (early ? 32.4 : third ? 32.1 : last ? 32.8 : 33.2);
  const step = early ? 48 : third ? 50 : 52,
    top = third ? 6.25 : early ? 5.8 : 5.05;
  return (
    lugs(w, early ? 17 : third ? 17 : last ? 12.6 : 14.5, m === 'X-E4') +
    dial(1.5, early ? 3.9 : 2.9, 16, 4.2) +
    shutter(23, early ? 1.6 : 1) +
    dial(32, early ? 1 : 0.65, 18.5, 6) +
    box(cx - 9, 0, 18, 1.55, 0.3, 'shade') +
    path(
      `M0 ${top + 3}Q0 ${top} 3 ${top}H${step - 6} C${step - 2} ${top} ${step - 2} .75 ${step + 1} .75H${w - 4}Q${w} .75 ${w} 2.25V${h - 2.25}Q${w} ${h} ${w - 2.7} ${h}H3Q0 ${h} 0 ${h - 2.3}Z`,
      'out',
    ) +
    path(`M0 ${y}H${early ? 85 : w}${early ? 'q3 0 6 2h38' : ''}M0 ${h - 3}H${w}`) +
    path(
      `M3 ${top + 1}V${y - 0.8}M${w - 4} 2V${h - 4}M5 ${top + 1.25}H${step - 5}`,
      'thin sm ink',
    ) +
    (early
      ? path(
          s
            ? 'M2 22H21Q25 22 26 27Q33 43 31 60Q30 69 24 69H2Q0 69 0 66V25Q0 22 2 22Z'
            : 'M2 22H20Q25 22 26 27L33 43Q36 51 34 60T24 69H2Q0 69 0 66V25Q0 22 2 22Z',
          'mid',
        ) +
        path(
          s
            ? 'M16 68V54Q16 50 22 50H30M1.5 24H20Q24 24 25 28'
            : 'M1.5 24H20q4 0 6 5l6 15q3 7 1.5 15T23 67H1.5M16 25Q19 34 17 67',
          'thin sm ink',
        )
      : third
        ? path('M0 22H25Q30 22 31 29Q35 50 33 66Q33 70 29 70H0M14 23Q17 51 14 70', 'shade ink')
        : last
          ? path('M18 18.1Q16 32 18 69.9', 'shade ink')
          : '') +
    (early ? '' : roller(last ? 22.7 : third ? 22 : 21, last ? 13 : third ? 13 : 13.6, 11)) +
    (last
      ? box(104.5, 5.4, 8.1, 8.2, 1.35, 'mid') +
        lamp(108.6, 9.5, 2.4) +
        box(38.8, 5.6, 3.1, 6, 0.6) +
        button(40.35, 12.2, 4.65)
      : text(w - 17, early ? 11.85 : third ? 9.1 : 9.8, m, early ? 5.6 : 5.1, s ? 20 : 16.5) +
        (m === 'X-E4' ? box(52.2, 3.5, 5.3, 5.2, 0.5, 'thin sm') : '') +
        lamp(early ? 26 : third ? 53.1 : 54.85, early ? 16.6 : 6.1, early ? 2.55 : 2.05)) +
    mount(cx, cy) +
    (early || third ? focus(w - (early ? 21.3 : 14.5), h - 15) : '')
  );
}
function xT(m: string, w: number, h: number) {
  const k = Number(m.slice(3).split(' ')[0]),
    little = k >= 10,
    fifty = k === 50,
    short = little && !fifty;
  const cx = short ? 67.25 : fifty ? 71.8 : k === 1 ? 76.4 : k === 5 ? 75 : 76.1,
    cy = h - (short ? 32.75 : fifty ? 33.2 : k === 1 ? 35.7 : k === 5 ? 35.9 : 36.5);
  const top = short ? 12.8 : fifty ? 13.4 : k === 1 ? 17.3 : k === 5 ? 16.75 : 18.1;
  const seam = short ? 31.25 : fifty ? 30.7 : top + 10.7,
    bottom = h - (little ? 4.65 : k === 1 ? 6.2 : 5.45);
  const slope = fifty ? 3.5 : short ? 0.55 : k === 1 ? 2.25 : k === 5 ? 0.65 : 1.1;
  const grip = short
    ? k >= 30
      ? 17
      : 19
    : fifty
      ? 20
      : k === 4
        ? 23
        : k === 5
          ? 27
          : k === 3
            ? 22
            : 21;
  const plate = short ? 23.8 : fifty ? 25.6 : k === 5 ? 25.8 : 27.5;
  const peak = short ? 12 : fifty ? 12.5 : k === 1 ? 14 : 14.6;
  const shoulder = short ? 21 : fifty ? 22 : k === 5 ? 23.2 : 24.5;
  const dialY = short ? 6.6 : fifty ? 7.4 : k === 1 ? 10 : k === 5 ? 8.7 : 9.4;
  const left = short ? 27.8 : fifty ? 25.5 : 32;
  const right = cx + shoulder + 1.3;
  const knurl = short ? 19 : fifty ? 22 : 21;
  const prism = group(
    cx,
    0,
    path(
      `M-${shoulder + 1.25} ${plate}L-${shoulder} ${top}L-${peak} 1.7Q-${peak - 0.6} .8 -${peak - 2} .8H${peak - 2}Q${peak - 0.6} .8 ${peak} 1.7L${shoulder} ${top}L${shoulder + 1.25} ${plate}Z`,
      'out',
    ) +
      path(`M-${shoulder} ${top}H${shoulder}M-${shoulder + 1.25} ${plate}h${shoulder * 2 + 2.5}`) +
      (little
        ? path(`M-${shoulder + 1.25} ${plate}l-5 24m${shoulder * 2 + 2.5} -24 5 24`, 'shade ink')
        : '') +
      path(
        `M-${peak - 1} 2.2H${peak - 1}M-${shoulder - 2} ${top - 1}L-${peak - 0.25} 3M${shoulder - 2} ${top - 1}L${peak - 0.25} 3`,
        'fine micro',
      ) +
      text(
        0,
        top + (short ? 7.2 : fifty ? 7.6 : 5.95),
        'FUJIFILM',
        little ? 5.65 : 5.95,
        little ? 25.8 : 27.5,
      ),
  );
  return (
    lugs(w, short ? 26.5 : fifty ? 26.7 : k === 1 ? 33 : top + 5.4) +
    box(cx - 9, 0, 3.3, 2, 0.25, 'mid') +
    box(cx + 5.7, 0, 3.3, 2, 0.25, 'mid') +
    dial(left, dialY, knurl, top - dialY - 0.6, !little) +
    box(left - 0.2, top - 1.9, knurl + 0.4, 3, 0.6, 'mid') +
    dial(right, dialY, knurl, top - dialY - 0.6, !little) +
    box(right, top - 1.85, knurl, 2.25, 0.35, 'mid') +
    (fifty ? dial(8, 10.9, 14, 3.5) : dial(short ? 2 : 4, top - (short ? 2.2 : 4.65), 18, 5.5)) +
    shutter(short ? 21.5 : fifty ? 19.7 : 26.4, top - (short ? 4.5 : 5.6)) +
    path(
      `M0 ${seam}L${slope} ${top + 1.4}Q${slope} ${top} ${slope + 2} ${top}H${w - slope - 2}Q${w - slope} ${top} ${w - slope} ${top + 1.4}L${w} ${seam}V${h - 2}Q${w} ${h} ${w - 2} ${h}H2Q0 ${h} 0 ${h - 2}Z`,
      'out',
    ) +
    path(`M0 ${seam}H${w}M0 ${bottom}H${w}`) +
    path(
      `M${slope + 3} ${top + 1}L3 ${seam - 0.7}M${w - slope - 3} ${top + 1}L${w - 3} ${seam - 0.7}M4 ${h - 1.4}H${w - 4}`,
      'thin sm ink',
    ) +
    (short
      ? path(
          `M6 ${seam}Q${grip + 3} 36 ${grip + 0.8} 55L${grip} ${bottom}M${grip - 4} ${bottom}L${grip - 3} 56Q${grip - 2} 41 1 ${seam}`,
          'shade ink',
        )
      : path(
          `M${grip + 12} ${seam}C${grip + 11} ${seam + 6} ${grip} ${seam + 7} ${grip} ${seam + 23}V${bottom}M${grip + 9} ${seam}C${grip + 7} ${seam + 4} ${grip - 2} ${seam + 5} ${grip - 2} ${seam + 22}V${bottom}`,
          'shade ink',
        )) +
    (fifty ? path('M11 13.5l2 10q1 3 7 3t7-3l2-10', 'thin sm ink') : '') +
    roller(
      short ? 24.2 : fifty ? 20 : 27.4,
      short ? 23 : fifty ? 21.85 : top + 6.9,
      short ? 11 : 14,
    ) +
    lamp(
      short ? 38 : fifty ? 42.6 : k === 5 ? 43.5 : 42.4,
      short ? 23.2 : fifty ? 22.3 : k === 5 ? 23.4 : seam - 0.4,
      2.25,
    ) +
    prism +
    text(
      (w + cx + shoulder) / 2,
      short ? 24.1 : fifty ? 24 : top + 7.3,
      m.startsWith('X-T30 ') ? 'X-T30' : m,
      short ? 4.7 : 5.2,
      short ? 16.5 : 15.6,
    ) +
    (little
      ? ''
      : button(k === 5 ? 42 : 39.6, seam + 10.7, 3.95) + button(w - 11.5, seam + 9.25, 4.4)) +
    mount(cx, cy, k === 3 || k === 4 || k === 5) +
    focus(w - (short ? 16.3 : fifty ? 16.7 : 13.5), h - (short ? 15.9 : fifty ? 15.4 : 18.5))
  );
}

// G mount, 43.8 × 32.9 mm sensor and twelve electrical contacts.
function gMount(x: number, y: number) {
  return group(
    x,
    y,
    path('M-36 11l-6 15q-2 10 10 8l13-3Z', 'shade') +
      button(-35.8, 28.5, 4.85) +
      circ(0, 0, 40.4, 'shade') +
      circ(0, 0, 39, 'out') +
      circ(0, 0, 37.9, 'thin sm') +
      circ(0, 0, 32.9, 'mid need') +
      circ(0, 0, 31.5, 'thin sm') +
      path('M-29-6v13l10 15h38l10-15V-6M-22 17.7L-20 20H20l2-2.3M-20-20q20-12 40 0', 'fine micro') +
      box(-23.4, -17.9, 46.8, 35.8, 0.7, 'thin sm') +
      box(-21.9, -16.45, 43.8, 32.9, 0.27, 'need') +
      each(6, (i) =>
        group(
          0,
          0,
          circ(35.8, 0, 1.55, 'dot') +
            circ(35.8, 0, 1.3, 'thin sm') +
            path('M35 0h1.6M35.8-.8v1.6', 'fine sm'),
          'rotate(' + i * 60 + ')',
        ),
      ) +
      circ(-30.8, -18.2, 1.37, 'solid') +
      path('M-16 23Q0 34 16 23', 'shade sm ink') +
      each(12, (i) =>
        group(0, 0, box(-0.48, 25.6, 0.96, 2, 0.3, 'solid'), 'rotate(' + (i - 5.5) * 5.85 + ')'),
      ),
  );
}
function bigGrip(x: number, y: number, w: number, h: number, angled = false) {
  return group(
    x,
    y,
    group(
      0,
      0,
      path(`M0 17L5 2Q6 .6 8 .6H${w - 4}Q${w} 1 ${w} 5V17Z`, 'mid') +
        box(w * 0.51 - 9, 2, 18, 8, 4, 'mid') +
        box(w * 0.51 - 6.7, 2.35, 13.4, 5, 2.5, 'thin sm') +
        box(w * 0.51 - 5.8, 1.35, 11.6, 4.65, 2.3, 'need') +
        path(`M${w * 0.51 + 5} 6l2 2.4h4`, 'light sm ink') +
        (angled ? box(5.5, 4, 4.5, 2.5, 1.2, 'shade') : '') +
        roller(w * 0.49, 14, 16),
    ) +
      path(
        `M0 17H${w}C${w} 25 ${w - 8} 27 ${w - 8} 43V${h - 6}Q${w - 8} ${h} ${w - 13} ${h}H4Q0 ${h} 0 ${h - 5}Z`,
        'mid',
      ) +
      path(
        `M2 19H${w - 2}C${w - 3} 25 ${w - 10} 26 ${w - 10} 42V${h - 7}M4 20V${h - 4}M2 ${h - 4}H${w - 9}`,
        'thin sm ink',
      ),
  );
}
function finder(cx: number, top: number, width: number, base: number, cap: number, brand = 29) {
  const a = width / 2,
    b = cap / 2;
  return group(
    cx,
    0,
    box(-9, 0, 18, 2, 0.5, 'shade') +
      path(
        `M-${a + 1} ${base}L-${a} ${top}L-${b} 1.5Q-${b - 1} .75 -${b - 3} .75H${b - 3}Q${b - 1} .75 ${b} 1.5L${a} ${top}L${a + 1} ${base}Z`,
        'out',
      ) +
      path(
        `M-${a} ${top}H${a}M-${a - 1.5} ${top - 1}L-${b - 0.7} 2.4H${b - 0.7}L${a - 1.5} ${top - 1}`,
        'shade sm ink',
      ) +
      path(`M-${a} ${top}H${a}`) +
      text(0, top + 6.75, 'FUJIFILM', brand * 0.213, brand),
  );
}
function gfx(m: string, w: number, h: number) {
  if (m === 'GFX 50R') {
    return (
      lugs(w, 18.4) +
      dial(4, 3.95, 13, 4) +
      shutter(24, 0.6) +
      dial(34, 0.7, 24, 7) +
      box(81, 0, 18, 2, 0.5) +
      path(
        'M0 11L2 6H56L60 .7H157Q159 .7 159 3L160.7 17V93Q160.7 96.5 157 96.5H4Q0 96.5 0 93Z',
        'out',
      ) +
      path('M0 23H160.7M0 90H160.7M1 10H156L155 1') +
      path('M5 23V89M155 11V89M38 23V90M3 93H158', 'thin sm ink') +
      path('M0 28H30Q36 28 36 34V90H0Z', 'mid') +
      path('M1 29.5H28Q34 29.5 34 35V88H3', 'thin sm ink') +
      text(24, 18.5, 'FUJIFILM', 5.65, 25.5) +
      lamp(137, 8.5, 2.65) +
      button(39, 31, 5.35) +
      button(148, 31, 4.25) +
      gMount(89.25, 53)
    );
  }
  if (m === 'GFX100RF') {
    return (
      lugs(w, 15) +
      box(0, 0.6, w, h - 1.2, 1.65, 'out') +
      path('M0 20H133.5M0 86.3H133.5M1 4H13V1M16 1V86.3M26 1V86.3M129 1V86.3', 'mid ink') +
      path('M1 21H17Q21 21 21 27V86H1M4 22V85M25 21V86', 'thin sm ink') +
      group(16, 5.8, dial(-4.8, 0, 9.6, 8), 'rotate(-90)') +
      group(18, 23, dial(-4, -2, 8, 6), 'rotate(-90)') +
      box(41, 8, 3.35, 12, 1, 'mid') +
      button(42.7, 19.3, 5.45) +
      lamp(112, 9.5, 2.95) +
      group(81.6, 53.1, lens(0, 0).replace('f=23mm 1:2', 'f=35mm 1:4'), 'scale(1.185)')
    );
  }
  const early = m === 'GFX 50S',
    two = m === 'GFX100 II',
    cx = early ? 97.1 : two ? 96.4 : 95,
    cy = h - (early ? 43.75 : two ? 45.6 : 46.9);
  const top = early ? 9.6 : two ? 24 : 16.5;
  return (
    lugs(w, top + 4) +
    dial(w - 24, top - 6, 21, 7, !early) +
    (early ? dial(51, 4, 24, 7) + box(71, 0.7, 54, 18, 1.1, 'mid') : '') +
    path(
      `M2 ${top + 5}L6 ${top}H${w - 5}Q${w - 1} ${top} ${w - 1} ${top + 4}L${w} ${top + 14}V${h - 5}Q${w} ${h - 1} ${w - 5} ${h - 1}H4V${top + 4}Z`,
      'out',
    ) +
    path(`M4 ${top + 13.5}H${w}M5 ${h - 6}H${w}M${w - 4} ${top + 14}V${h - 7}`, 'shade ink') +
    (early
      ? box(70, 2.7, 54, 12.5, 1.1, 'mid') +
        path('M72 5H122M73 11H121', 'thin sm ink') +
        button(134.3, 17, 4.2)
      : finder(cx, two ? 14.9 : 10, two ? 51 : 49, two ? 32 : 24, two ? 31 : 27, 31) +
        lamp(w - 13, top + 7, 3.2)) +
    bigGrip(0, top - 3, early ? 44 : two ? 41 : 40, h - top + 3, two) +
    button(early ? 51 : two ? 50.8 : 49.4, cy - (early ? 13 : 4), 4.8) +
    gMount(cx, cy)
  );
}

function sports(m: string, w: number, h: number) {
  const h1 = m === 'X-H1',
    small = m.startsWith('X-S'),
    s20 = m === 'X-S20';
  const cx = small ? (s20 ? 80 : 77.6) : h1 ? 86.3 : 83,
    cy = h - (small ? 33.8 : h1 ? 41.5 : 37.2);
  const y = small ? 14 : h1 ? 19 : 18.7,
    grip = small ? (s20 ? 35.7 : 31.4) : h1 ? 38 : 40.1;
  return (
    lugs(w, y + 5) +
    dial(w - (small ? 25 : 29), y - (small ? 4.7 : 7.8), small ? 19 : 23, small ? 6 : 9, h1) +
    (small || h1 ? dial(grip + 1, y - (h1 ? 10 : 6), small ? 19 : 22, h1 ? 11 : 7, h1) : '') +
    path(
      `M4 ${y}H${w - 4}Q${w - 1} ${y} ${w - 1} ${y + 4}L${w} ${y + 14}V${h - 4}Q${w} ${h - 1} ${w - 3} ${h - 1}H3L4 ${y}Z`,
      'out',
    ) +
    path(`M4 ${y + 12}H${w}M3 ${h - 5}H${w - 1}M${w - 4} ${y + 13}V${h - 6}`, 'shade ink') +
    bigGrip(0, y - 4.8, grip, h - y + 4.8, !h1) +
    lamp(small ? cx - 29 : cx - 34, y + 7.1, 2.55) +
    finder(
      cx,
      small ? 11.65 : h1 ? 12.5 : 10.8,
      small ? 42 : h1 ? 48 : 49,
      small ? 24 : 27,
      small ? 25 : 31,
      small ? 28 : 30,
    ) +
    (small
      ? text(w - 13, y + 8.1, m, 4.9, 18.3)
      : button(cx - 41, cy - 4, 4.2) +
        button(w - 12.4, cy - 13.5, 5.2) +
        (h1 ? focus(w - 14, h - 18.3) : button(w - 15, h - 16.8, 4.4))) +
    (m === 'X-H2S'
      ? box(w - 18, y + 3, 9, 6, 0.5, 'thin') + text(w - 13.5, y + 7.6, 'S', 4.4, 5.3)
      : '') +
    (small ? '' : circ(cx, cy, h1 ? 34.6 : 33.4, 'mid')) +
    mount(cx, cy)
  );
}
function entryT(m: string, w: number, h: number) {
  const newer = m === 'X-T200',
    cx = newer ? 68.4 : 66.9,
    top = newer ? 15.4 : 17.55;
  return (
    lugs(w, top + 11, true) +
    dial(2, top - 3.7, 15, 5) +
    shutter(22, top - 4) +
    dial(28, top - 6.35, 18, 8) +
    dial(93, top - 7, 20, 8) +
    path(
      `M0 ${top + 9}L1 ${top + 2}Q1 ${top} 3 ${top}H118Q120 ${top} 120 ${top + 2}L121 ${top + 11}V${h - 2}Q121 ${h} 119 ${h}H2Q0 ${h} 0 ${h - 2}Z`,
      'out',
    ) +
    path(`M0 ${top + 11}H121M0 ${h - 4}H121M4 ${top}V${top + 11}M117 ${top}V${h - 4}`, 'mid ink') +
    (newer ? path('M0 26.4H25Q14 33 14 50V83M17 27Q10 38 11 51V79', 'shade ink') : '') +
    finder(cx, newer ? 9.2 : 11.9, 44, newer ? 21.5 : 23.8, 27, 26) +
    text(104.9, top + 7.25, m, 4.65, 18.3) +
    lamp(38.7, top + 5.6) +
    mount(cx, h - 32.6)
  );
}
function smallBody(m: string, w: number, h: number) {
  const small = m === 'X-M5',
    basic = m === 'X-A10' || m === 'X-A20',
    first = ['X-A1', 'X-A2', 'X-M1'].includes(m),
    a7 = m === 'X-A7',
    a3 = m === 'X-A3';
  const cx = small ? 67.1 : a7 ? 68.5 : first ? 66.9 : 66.25,
    seam = small ? 10.8 : first ? 11.45 : basic ? 16.5 : 15.6;
  const top = small ? 3.65 : 5.35;
  return (
    lugs(w, small ? 10 : seam, true) +
    dial(1.8, top - 2.8, 15, 4.3) +
    shutter(small ? 17.5 : 22.5, 0.75) +
    dial(small ? 24 : 28, 0.7, 18, 5.4) +
    (small ? dial(w - 19, 0.65, 15, 5) : '') +
    box(cx - 9, 0, 18, 1.55, 0.35, 'shade') +
    path(
      `M0 ${top + 2}Q0 ${top} 3 ${top}H40Q44 ${top} 48 .8H${w - 4}Q${w} .8 ${w} 2.9V${h - 2}Q${w} ${h} ${w - 3} ${h}H3Q0 ${h} 0 ${h - 2}Z`,
      'out',
    ) +
    path(`M0 ${seam}H${w}M0 ${h - 3.3}H${w}`) +
    path(`M4 ${top + 0.6}V${h - 4}M${w - 4} 2V${h - 4}`, 'thin sm ink') +
    (small
      ? roller(16.4, 12.7, 12) + path('M15 15V63M19 15Q14 41 18 63', 'shade ink')
      : first
        ? path(
            `M0 8.2H22Q27 8.2 27 11.5C19 21 19 49 21 ${h - 3}M2 9.8H24M19 12Q14 39 17 ${h - 4}`,
            'shade ink',
          )
        : a7
          ? path('M11 15.6V64.3M17 15.6V64.3M17 15.6h5l-2-10H11l-2 10', 'mid ink')
          : basic
            ? path('M15 16.5Q13 23 13 36V64M18 16.5V64', 'shade ink')
            : path(
                `M34 ${seam}V${h - 3.3}M101 ${seam}V${h - 3.3}M14 ${seam}V${h - 3.3}`,
                'shade ink',
              )) +
    text(w - 18, small ? 10.7 : first ? 8.8 : 10.6, m, 4.65, basic ? 17 : 14.55) +
    (!first && !basic
      ? box(30, 8, 5, 5, 0.66, 'mid') + lamp(32.5, 10.5, 1.6)
      : lamp(first ? 29.7 : 32, first ? 11.9 : 10.8, 2.52)) +
    mount(cx, h - 32) +
    (a3 ? focus(w - 13.6, h - 13.2, 28) : '')
  );
}
function pro(m: string, w: number, h: number) {
  const one = m === 'X-Pro1',
    two = m === 'X-Pro2',
    cx = one ? 75.9 : 76.6;
  return (
    lugs(w, 18.5) +
    shutter(20, 5.6) +
    dial(29, 1.3, 22.5, 9, true) +
    box(66, 0, 18, 1.7, 0.4) +
    path(
      `M0 22L1 11Q1 8 4 8L39 6Q44 5.8 48 1.1H${w - 5}Q${w} 1.1 ${w} 4V${h - 3}Q${w} ${h} ${w - 3} ${h}H3Q0 ${h} 0 ${h - 3}Z`,
      'out',
    ) +
    path(`M0 24.7H95Q101 24.7 105 26H${w}M0 ${h - 4.3}H${w}`) +
    path(`M5 9V23M${w - 4} 25V${h - 5}M5 10L40 7.5L49 2.4H121`, 'thin sm ink') +
    (one ? '' : roller(18.8, 19.8, 11)) +
    path(
      one
        ? 'M0 26H23Q29 26 32 34L36 52Q38 76 26 77H0Z'
        : 'M0 27Q14 27 23 31Q27 33 27 40V70Q27 76 18 76H0Z',
      'mid',
    ) +
    path(
      one
        ? 'M2 28H22Q26 28 28 34L31 56Q33 74 25 75M20 29V75'
        : 'M2 29Q22 29 23 36V70Q23 73 19 73M18 32V72',
      'thin sm ink',
    ) +
    box(38.1, 22.75, 4.1, 14, 1.35, 'mid') +
    button(40.15, 23.55, 5.15) +
    (two ? box(57.3, 9, 9, 5.65, 0.4, 'shade') : '') +
    lamp(one ? 57.6 : 61.8, 11.9, one ? 3.1 : 2.2) +
    group(
      w - 32,
      5,
      box(0, 0, 27.75, 18.6, 1.5, 'need') +
        box(1.8, 1.65, 24.2, 15.25, 1.3, 'thin sm') +
        box(5.6, 3.65, 16.65, 11.1, 1.5, 'shade') +
        box(10.6, 6.35, 6.6, 5.8, 1.75, 'mid') +
        path('M12 9q.5-2 2-1.5', 'light ink sm'),
    ) +
    mount(cx, h - 32.9) +
    focus(w - 19.9, h - 14.65)
  );
}

function optic(x: number, y: number, r: number, inscription: string, ratio: number, flat = false) {
  const outer = r * 0.83,
    print = r * 0.72,
    inner = r * 0.62;
  return group(
    x,
    y,
    circ(0, 0, r, 'mid') +
      circ(0, 0, r - 1.2, 'thin sm') +
      each(Math.ceil(r * 4), (i) =>
        group(
          0,
          0,
          path(`M0 -${r - 0.33}v.63`, 'fine micro'),
          'rotate(' + (i * 360) / Math.ceil(r * 4) + ')',
        ),
      ) +
      circ(0, 0, outer, 'out') +
      circ(0, 0, outer - 1, 'thin micro') +
      circ(0, 0, inner, 'mid') +
      `<g class="sm"><path id="rise" d="M-${print} 0A${print} ${print} 0 0 1 ${print} 0" fill="none" stroke="none"/><path id="fall" d="M-${print} 0A${print} ${print} 0 0 0 ${print} 0" fill="none" stroke="none"/>
 <text font-size="${r * 0.087}" dy="${r * 0.03}" style="letter-spacing:${r * 0.016}px"><textPath href="#rise" startOffset="50%">${r > 26 ? 'FUJINON ASPHERICAL LENS' : 'FUJINON LENS'}</textPath></text>
 <text font-size="${r * 0.087}" dy="${r * 0.03}" style="letter-spacing:${r * 0.018}px"><textPath href="#fall" startOffset="50%">${inscription}</textPath></text></g>` +
      (flat
        ? box(-r * 0.42, -r * 0.28, r * 0.84, r * 0.56, 2.3, 'need')
        : circ(0, 0, inner - 2, 'shade sm')) +
      circ(0, 0, r * ratio, 'need') +
      circ(0, 0, r * ratio * 0.74, 'thin sm') +
      circ(0, 0, r * ratio * 0.47, 'mid') +
      group(
        0,
        0,
        path('M-7-2A7.3 7.3 0 0 1-1-7.2', 'out ink') +
          path('M6 3q-1 2-4 3', 'light ink sm') +
          circ(-2, -1.6, 1.13, 'solid sm') +
          circ(1, 1, 0.65, 'dot micro'),
        'scale(' + (r * ratio) / 9 + ')',
      ),
  );
}
function bridge(_model: string, w: number, _h: number) {
  return (
    lugs(w, 40) +
    group(8, 28, dial(0, 0, 17, 7), 'rotate(-10)') +
    group(28, 22, dial(0, 0, 21, 8), 'rotate(-10)') +
    path(
      'M0 48Q0 37 9 34L42 29Q48 0 78 .75Q99 0 113 30L129 35Q135 37 135 53V102Q135 107 129 107H4Q0 107 0 101Z',
      'out',
    ) +
    path(
      'M1 48H134M2 102H133M39 105Q34 70 45 25Q51 2 77 2Q102 2 111 25L123 76L118 105',
      'mid ink',
    ) +
    path('M46 26L54 13Q78 9 101 13L110 26L114 49H40Z', 'mid') +
    text(78, 20.7, 'FUJIFILM', 6.15, 30) +
    path('M.2 47H32Q27 59 27 77V103L23 106H4Q0 106 .2 103ZM4 52H25M3 101H25', 'mid') +
    box(4, 35, 20, 9, 4, 'mid') +
    box(7, 33, 14, 7, 3.4, 'need') +
    lamp(37.5, 44.7) +
    text(124, 44, 'X-S1', 5.15, 14.65) +
    focus(126, 72, 65) +
    button(56, 36, 3.6) +
    path('M43 52L50 38Q70 26 100 34Q112 36 115 55L121 77L116 106H49L42 91Z', 'shade') +
    optic(80.4, 69, 38, 'SUPER EBC f=6.1–158.6mm 1:2.8–5.6', 0.525)
  );
}
function zoomCompact(m: string, w: number, h: number) {
  const last = m === 'X30',
    ten = m === 'X10',
    base = h - 3.7,
    x = last ? 67.7 : 65.5;
  return (
    lugs(w, 14.5) +
    dial(4, 2, 16, 5) +
    shutter(26, 1.8) +
    dial(31, 0.9, 17.3, 6) +
    box(61, 0, 18, 1.5, 0.35, 'shade') +
    path(
      `M0 8Q0 5.5 3 5.5H41Q46 5.5 48 .85H${w - 3}Q${w} .85 ${w} 3V${h - 3}Q${w} ${h} ${w - 3} ${h}H3Q0 ${h} 0 ${h - 3}Z`,
      'out',
    ) +
    path(`M0 ${last ? 16 : 15.3}H${w}M0 ${base}H${w}M4 6.3V${base}M${w - 4} 2V${base}`, 'mid ink') +
    (last
      ? path('M0 12H13L19 46V59Q19 64 11 64H0ZM13 16L16 45V60', 'mid') +
        button(35.8, 21.5, 4.4) +
        lamp(45.5, 9) +
        box(65, 7, 1, 3, 0.5, 'thin sm') +
        box(80, 7, 1, 3, 0.5, 'thin sm') +
        group(104.4, 55.1, focus(0, 0), 'scale(.83)')
      : path('M0 11H19Q24 11 24 16Q19 42 19 65M2 13H19M20 16C16 26 17 51 17 65', 'mid ink') +
        lamp(36.7, 20.7) +
        box(72.2, 1.8, 17.5, 14.4, 1.25, 'need') +
        box(74, 3.25, 14, 11, 1.1, 'thin sm') +
        circ(81, 8.8, 4.4, 'mid') +
        circ(80, 7.5, 1.3, 'solid sm') +
        group(103.4, 41.2, focus(0, 0, 90), 'rotate(-90) scale(.93)') +
        circ(36, 11, 0.65, 'dot') +
        circ(62, 11, 0.65, 'dot')) +
    (ten ? '' : text(w - 15.5, 10.8, m, 4.7, 14.2)) +
    optic(x, h - 28.1, 27.8, 'SUPER EBC f=7.1–28.4mm 1:2.0–2.8', 0.35)
  );
}
function pocket(m: string, w: number, h: number) {
  if (m === 'X half')
    return (
      lugs(w, 16) +
      box(0, 0.7, w, h - 1.4, 1.75, 'out') +
      dial(4, 1, 17, 6) +
      path('M0 20H105.8M0 60.65H105.8M5 8V60M100 1V60M23 1V20M40 20Q37 31 37 60M12 7V20') +
      lamp(37, 10, 1.95) +
      flash(58.3, 5.3, 9.7, 9.7) +
      box(77.8, 3.1, 20.8, 14.45, 0.97, 'need') +
      box(82, 4.9, 11.6, 10.5, 1, 'thin sm') +
      circ(87.8, 10.2, 4.5, 'mid') +
      circ(86.5, 9, 1.35, 'solid sm') +
      box(73, 37.6, 8.4, 5.2, 1.3, 'mid') +
      optic(56.9, 39, 19.9, 'f=10.8mm 1:2.8', 0.275)
    );
  const q = m.startsWith('XQ'),
    f = m === 'XF1',
    cx = q ? 56.8 : f ? 64.8 : 68.1,
    top = f ? 1.55 : 3.75,
    seam = q ? 10.2 : f ? 9.2 : 10.55;
  return (
    (q
      ? lugs(w, 13.2) + dial(2, 0.75, 15, 5) + shutter(24, 1.5)
      : f
        ? lugs(w, 12.4) + shutter(25, 0.5)
        : dial(2, 1.3, 16, 5.9) + shutter(25, 0.55) + dial(34, 0.85, 18, 6)) +
    path(
      `M0 ${top + 2}Q0 ${top} 2 ${top}H${f ? 42 : 38}L${f ? 42 : 46} ${f ? top : 2}H${w - 3}Q${w} ${f ? top : 2} ${w} 4V${h - 2}Q${w} ${h} ${w - 2} ${h}H2Q0 ${h} 0 ${h - 2}Z`,
      'out',
    ) +
    path(
      `M0 ${seam}H${w}M0 ${h - (q ? 1.7 : 3)}H${w}M4 ${top + 0.5}V${h - 3}M${w - 3.5} 3V${h - 3}`,
      'mid ink',
    ) +
    (q || f
      ? text(20, f ? 7.55 : 8.9, 'FUJIFILM', 3.95, 17.2) +
        lamp(q ? 68.2 : 39, f ? 5.55 : 5.25, 1.68)
      : path('M0 9H28Q33 9 33 13V62H0M24 10V62M27 11V62', 'mid') +
        flash(91.7, 5, 12.4, 3.95) +
        lamp(45.7, 11.2)) +
    (q ? text(88.4, 54.1, m, 4.4, 9) : '') +
    (q || f
      ? optic(cx, h - (q ? 27.5 : 28.6), q ? 26.25 : 27.7, 'f=6.4–25.6mm 1:1.8–4.9', 0.255, true)
      : lens(cx, h - 29.65, true))
  );
}

type Draw = (model: string, width: number, height: number) => string;
// Published body dimensions (W × H) from Fujifilm specifications. The GFX 50S
// is drawn without its removable EVF. Strap lugs may project beyond the body.
const bodies: [string, number, number, Draw][] = [
  ['GFX 50R', 160.7, 96.5, gfx],
  ['GFX 50S', 147.5, 94.2, gfx],
  ['GFX100S', 150, 104.2, gfx],
  ['GFX100 II', 152.4, 117.4, gfx],
  ['GFX100RF', 133.5, 90.4, gfx],
  ['X-Pro1', 139.5, 81.8, pro],
  ['X-Pro2', 140.5, 82.8, pro],
  ['X-Pro3', 140.5, 82.8, pro],
  ['X-E1', 129, 74.9, xE],
  ['X-E2', 129, 74.9, xE],
  ['X-E2S', 129, 74.9, xE],
  ['X-E3', 121.3, 73.9, xE],
  ['X-E4', 121.3, 72.9, xE],
  ['X-E5', 124.9, 72.9, xE],
  ['X-H1', 139.8, 97.3, sports],
  ['X-H2', 136.3, 92.9, sports],
  ['X-H2S', 136.3, 92.9, sports],
  ['X-S10', 126, 85.1, sports],
  ['X-S20', 127.7, 85.1, sports],
  ['X-T1', 129, 89.8, xT],
  ['X-T2', 132.5, 91.8, xT],
  ['X-T3', 132.5, 92.8, xT],
  ['X-T4', 134.6, 92.8, xT],
  ['X-T5', 129.5, 91, xT],
  ['X-T10', 118.4, 82.8, xT],
  ['X-T20', 118.4, 82.8, xT],
  ['X-T30', 118.4, 82.8, xT],
  ['X-T30 II', 118.4, 82.8, xT],
  ['X-T30 III', 118.4, 82.8, xT],
  ['X-T50', 123.8, 84, xT],
  ['X-T100', 121, 83, entryT],
  ['X-T200', 121, 83.7, entryT],
  ['X-M1', 116.9, 66.5, smallBody],
  ['X-M5', 111.9, 66.6, smallBody],
  ['X-A1', 116.9, 66.5, smallBody],
  ['X-A2', 116.9, 66.5, smallBody],
  ['X-A3', 116.9, 66.9, smallBody],
  ['X-A5', 116.9, 67.7, smallBody],
  ['X-A7', 119, 67.7, smallBody],
  ['X-A10', 116.9, 67.4, smallBody],
  ['X-A20', 116.9, 67.4, smallBody],
  ['X100', 126.5, 74.4, rangefinder],
  ['X100S', 126.5, 74.4, rangefinder],
  ['X100T', 126.5, 74.4, rangefinder],
  ['X100F', 126.5, 74.8, rangefinder],
  ['X100V', 128, 74.8, rangefinder],
  ['X100VI', 128, 74.8, rangefinder],
  ['X70', 112.5, 64.4, compact],
  ['XF10', 112.5, 64.4, pocket],
  ['X10', 117, 69.6, zoomCompact],
  ['X20', 117, 69.6, zoomCompact],
  ['X30', 118.7, 71.6, zoomCompact],
  ['XQ1', 100, 58.5, pocket],
  ['XQ2', 100, 58.5, pocket],
  ['XF1', 107.9, 61.5, pocket],
  ['X half', 105.8, 64.3, pocket],
  ['X-S1', 135, 107, bridge],
];

/** A common canvas and ground line keep the relative body sizes intact. */
export function* cameraIllustrations() {
  for (const [model, width, height, draw] of bodies) {
    const body = group((174 - width) / 2, 121 - height, draw(model, width, height));
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 174 126" width="1044" height="756" role="img" aria-label="Fujifilm ${model}">
<title>Fujifilm ${model}</title>
<style>${style}</style>
${body.replace(/(\d+\.\d{3})\d+/g, '$1').replaceAll('><', '>\n<')}
</svg>\n`;
    yield { model, filename: model.replaceAll(' ', '-') + '.generated.svg', svg };
  }
}
