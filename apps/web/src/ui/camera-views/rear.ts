// Rear elevations in millimeters, looking toward the lens. Small legends are
// separate from the contact face so an active fill leaves them legible.
import {
  group,
  each,
  path,
  circ,
  box,
  text,
  dial,
  shutter,
  roller,
  lugs,
  part,
} from './geometry.ts';

const play = 'playback_button',
  del = 'delete_button',
  drive = 'drive_delete_button',
  q = 'quick_menu_button',
  back = 'disp_back_button',
  menu = 'menu_ok_button',
  ae = 'ae_lock_button',
  af = 'af_lock_button',
  view = 'view_mode_button',
  rearDial = 'rear_command_dial.press';

function engraving(mark: string, r: number) {
  switch (mark) {
    case 'play':
      return (
        box(-1.85, -1.25, 3.7, 2.5, 0.24, 'light ink') + path('M-.76-.87L.94 0-.76.87Z', 'solid')
      );
    case 'delete':
      return path(
        'M-1.3-.8h2.6L1 1.67h-2ZM-1.5-1.43h3M-.45-1.94h.9M-.4-.3v1.45M.4-.3v1.45',
        'thin ink',
      );
    case 'flash':
      return path('M.3-1.85l-1.52 2h1L-.68 2 1.4-.44H.2L1.34-1.85Z', 'solid');
    case 'record':
      return circ(0, 0, 1.33, 'solid');
    case 'bt':
      return path('M-1-1L1 1 0 1.9v-3.8L1-1-1 1', 'thin ink');
  }
  const lines = mark.split('/');
  const size = lines.length > 1 ? 1.62 : mark.length < 3 ? 2.66 : 1.96;
  return lines
    .map((line, i) =>
      text(
        0,
        size * (i - (lines.length - 1) / 2 + 0.33),
        line,
        size,
        Math.min(r * 1.49, line.length * size * 0.67),
        'sm',
      ),
    )
    .join('');
}

function key(id: string, x: number, y: number, mark: string, r = 3.18) {
  return part(
    id,
    group(x, y, circ(0, 0, r + 0.29, 'shade') + circ(0, 0, r - 0.33, 'mid') + engraving(mark, r)),
    circ(x, y, r + 1.45, 'ink'),
  );
}
function pill(id: string, x: number, y: number, mark: string, width = 8, height = 5.6) {
  return part(
    id,
    group(
      x,
      y,
      box(-width / 2, -height / 2, width, height, height * 0.4, 'mid') +
        engraving(mark, width * 0.54),
    ),
    box(x - width / 2 - 1.3, y - height / 2 - 1.3, width + 2.6, height + 2.6, height * 0.58, 'ink'),
  );
}
function wheel(x: number, y: number, id = rearDial, width = 12) {
  return part(
    id,
    roller(x, y, width),
    box(x - width / 2 - 2.4, y - 3.5, width + 4.8, 7.1, 2.6, 'ink'),
  );
}
function rocker(x: number, y: number) {
  return group(
    x,
    y,
    box(-6.35, -1.96, 12.7, 3.92, 0.94, 'shade') +
      [-1, 1]
        .map((i) =>
          part(
            'command_control.' + (i < 0 ? 'decrease' : 'increase'),
            group(
              i * 3.91,
              0,
              box(-1.94, -1.39, 3.88, 2.78, 0.5) +
                each(4, (j) => path('M' + (j * 0.78 - 1.18) + '-.95V.95', 'fine')),
            ),
          ),
        )
        .join('') +
      part(
        'command_control.press',
        box(-1.95, -1.46, 3.9, 2.92, 0.55, 'light'),
        circ(0, 0, 3.87, 'ink'),
      ),
  );
}
function stick(x: number, y: number, r = 4.1) {
  return part(
    'focus_stick',
    group(
      x,
      y,
      circ(0, 0, r + 0.38, 'shade') +
        circ(0, 0, r - 0.57, 'mid') +
        circ(0, 0, r - 1.32, 'thin') +
        each(8, (i) => group(0, 0, circ(0, 1.51, 0.32, 'dot micro'), 'rotate(' + i * 45 + ')')) +
        circ(0, 0, 0.45, 'dot micro'),
    ),
    circ(x, y, r + 1.3, 'ink'),
  );
}
function pad(x: number, y: number, id = 'selector', center = menu, k = 1, ring = '') {
  const segments = ['up', 'right', 'down', 'left']
    .map((side, i) => {
      const face = group(
        0,
        0,
        path('M-6.06-6.69A9.03 9.03 0 0 1 6.06-6.69L3.6-4.16A5.5 5.5 0 0 0-3.6-4.16Z', 'mid') +
          path('M-4.9-6.4Q0-10 4.9-6.4', 'fine'),
        'rotate(' + i * 90 + ')',
      );
      if (id === 'selector_button' || !id) return face;
      return part(id === 'separate' ? 'selector_' + side + '_button' : id + '.' + side, face);
    })
    .join('');
  const band = ring
    ? part(
        ring,
        circ(0, 0, 10.5, 'mid') +
          each(60, (i) => group(0, 0, path('M0-10v.74', 'fine'), 'rotate(' + i * 6 + ')')),
      )
    : '';
  const cap = !center
    ? circ(0, 0, 4.34) + engraving('MENU/OK', 4.34)
    : key(center, 0, 0, 'MENU/OK', 4.34);
  return group(
    x,
    y,
    band +
      circ(0, 0, 9.49, 'mid') +
      (id === 'selector_button' ? part(id, segments) : segments) +
      cap,
    'scale(' + k + ')',
  );
}
function display(x: number, y: number, w: number, h: number, id = 'lcd_monitor', hinge = false) {
  const inset = Math.max(3, (w - (h - 6) * 1.5) / 2);
  return group(
    x,
    y,
    box(0, 0, w, h, 2.2, 'mid') +
      box(1.12, 1.15, w - 2.24, h - 2.3, 1.6, 'thin') +
      (hinge
        ? box(-4, 1, 4.1, h - 2, 1.3, 'mid') +
          box(-4.45, h * 0.2, 4.9, h * 0.58, 1.1, 'mid') +
          path('M-3 4v' + (h - 8), 'fine')
        : '') +
      part(id, box(inset, 3, w - 2 * inset, h - 6, 0.5, 'shade')),
  );
}
function thumb(x: number, y: number, w: number, h: number) {
  return group(
    x,
    y,
    box(0, 0, w, h, 2.3, 'shade') +
      each(Math.floor((w - 3) / 2), (i) => path('M' + (2 + 2 * i) + ' 2v' + (h - 4), 'fine micro')),
  );
}
function shoe(x: number) {
  return group(
    x,
    0,
    box(-10, 0.36, 20, 4.26, 0.53) +
      path('M-8 .56v2.15H8V.56M-4.5 1.1h9', 'thin ink') +
      each(5, (i) => box(-4.34 + 1.95 * i, 3, 1.03, 0.78, 0.2, 'dot micro')),
  );
}
function shell(w: number, h: number, top: number, seam: number, step = 0) {
  return (
    path(
      `M.3 ${top + 3}q0-3 3-3H${w - 52}l5 ${step}H${w - 4}q3.7 0 3.7 4V${h - 3}q0 2.65-3.3 2.65H3.4Q.3 ${h - 0.35} .3 ${h - 3}Z`,
      'out',
    ) +
    path(
      `M.5 ${seam}H${w - 0.5}M1 ${h - 3}H${w - 1}M2 ${seam + 1}V${h - 4}M${w - 2} ${seam + 1}V${h - 4}`,
      'thin ink',
    )
  );
}
function diopter(x: number, y: number) {
  return part(
    'diopter_adjustment_control',
    group(
      x,
      y,
      box(-1.4, -5.6, 2.8, 11.2, 0.6) + each(9, (i) => path('M-.8 ' + (i - 4) + 'h1.6', 'fine')),
    ),
  );
}
function eyepiece(x: number, y: number, round = false, adjust = true) {
  return group(
    x,
    y,
    box(-16, -9.7, 35, 19.4, 2.28, 'mid') +
      (adjust ? diopter(-13.45, 0) : '') +
      box(12, -5.5, 4.7, 11, 1.1, 'shade') +
      path('M12 .2h4.7', 'fine') +
      (round
        ? circ(0, 0, 9.3) + circ(0, 0, 7.7, 'thin')
        : box(-10.5, -8.15, 20.8, 16.3, 3.6) + box(-9, -6.9, 17.8, 13.8, 3.2, 'thin')) +
      box(-6.24, -4.4, 12.48, 8.8, 2.33, 'shade') +
      circ(0, 0, 3.65, 'thin') +
      path('M-2.3-1.1q.4-1.3 1.7-1.44', 'light ink') +
      circ(1, 1, 0.53, 'dot'),
  );
}
function x70(w: number, h: number) {
  return (
    lugs(w, 10) +
    shell(w, h, 1, 10, 3.5) +
    shoe(46.5) +
    dial(60.5, 1, 19, 4.7) +
    shutter(89.5, 0.5) +
    dial(96.5, 1, 15, 4.7) +
    thumb(94, 13.3, 17, 12.8) +
    box(3.1, 6.25, 82.9, 57.5, 2.5, 'mid') +
    box(4.05, 6.95, 80.9, 56.1, 2.25, 'thin') +
    part('lcd_tilt_switch', path('M13 7l1.9 3q.8 1 2 1H74q2 0 2.7-1L79 7', 'thin ink')) +
    part(
      'touchscreen',
      box(6.2, 11.7, 76.9, 50.9, 1, 'mid') + box(11.1, 16.6, 67.1, 44.73, 0.2, 'shade'),
    ) +
    part(
      del,
      box(50.7, 7.6, 5.2, 2.65, 0.82) +
        path('M47.4 8.2h2.1l-.25 1.9h-1.65ZM47.2 7.65h2.5m-1.6-.45h.7m-.4 1.1v1.5', 'fine'),
    ) +
    part(
      play,
      box(65.1, 7.6, 6.9, 2.65, 0.85) +
        box(61, 8, 2.75, 1.88, 0.1, 'thin') +
        path('M62 8.3l1.15.64-1.15.6Z', 'solid'),
    ) +
    rocker(95, 10) +
    circ(91, 14.7, 0.7, 'dot') +
    key('af_ae_lock_button', 91.1, 30.9, 'AF-L/AE-L') +
    key(q, 103.9, 31.45, 'Q') +
    key(back, 91.1, 56.9, 'DISP/BACK', 2.94) +
    key('wifi_button', 103.9, 56.9, 'Fn', 2.94) +
    text(103.9, 62, 'Wi-Fi', 1.89, 4.6) +
    pad(97.5, 44.1)
  );
}

type Legend = [id: string, mark: string];
function column(x: number, y: number, dy: number, keys: Legend[]) {
  return keys.map(([id, label], i) => pill(id, x, y + i * dy, label, 7, 6.5)).join('');
}
function leftBar(x: number, y: number, dy: number, keys: Legend[]) {
  return (
    column(x, y, dy, keys) +
    [-1, 1]
      .map((op, i) =>
        group(
          x + 5.75,
          y + (i + 1) * dy,
          circ(0, 0, 1.05, 'thin ink') +
            path('M.76.76l1 1M-.55 0H.55' + (op < 0 ? 'M0-.55V.55' : ''), 'fine'),
        ),
      )
      .join('') +
    group(x + 5.75, y + 3 * dy, engraving('delete', 2), 'scale(.64)')
  );
}
function earlyE(m: string, w: number, h: number) {
  const first = m === 'X-E1',
    s = m === 'X-E2S';
  return (
    lugs(w, 17) +
    dial(w - 50.5, 1, 18.5, 6) +
    shutter(w - 23, 1.6) +
    dial(w - 17.5, 3.9, 16, 4.2) +
    shell(w, h, 0.75, 15.5, 5.05) +
    shoe(w - 72.5) +
    eyepiece(18.6, 11.6) +
    pill('flash_pop_up_button', 46.6, 13, 'flash') +
    pill(first ? view : q, 76.5, 13, first ? 'VIEW/MODE' : 'Q') +
    thumb(111.7, 12.2, 13.6, 26.8) +
    key(first ? 'ae_af_lock_button' : af, 118.4, 21.2, first ? 'AE-L/AF-L' : 'AF-L', 3.74) +
    key(first ? q : ae, 118.4, 31.8, first ? 'Q' : 'AE-L', 3.7) +
    wheel(97.2, 17.9, first ? 'command_dial' : 'command_dial.press') +
    display(13.75, 21.9, first ? 72.55 : 77.75, 51.7) +
    leftBar(
      5.9,
      31.5,
      11.15,
      first
        ? [
            [play, 'play'],
            ['drive_playback_zoom_in_button', 'DRIVE'],
            ['ae_playback_zoom_out_button', 'AE'],
            ['af_delete_button', 'AF'],
          ]
        : [
            [play, 'play'],
            ['drive_button', 'DRIVE'],
            ['fn1_button', 'AE'],
            ['fn2_button', s ? 'AUTO' : 'Fn2'],
          ],
    ) +
    circ(94.6, 29.7, 0.7, 'dot') +
    pad(103.9, 49.9, 'selector', menu, 1.06) +
    pill(back, 97.95, 66.6, 'DISP/BACK', 9.4, 7.4) +
    (s ? '' : text(103.9, 43, 'MACRO', 1.4, 6.6, 'sm') + text(103.9, 58.3, 'AF', 1.6, 2.37, 'sm'))
  );
}

function range(m: string, w: number, h: number) {
  const pro = m.startsWith('X-Pro'),
    compact = m.startsWith('X100'),
    modern = m === 'X100V' || m === 'X100VI',
    e4 = m === 'X-E4';
  const base =
    lugs(w, pro ? 18.5 : 15.5, e4) +
    dial(w - 51, 1, 19, 6) +
    shutter(w - 22, 1.5) +
    dial(w - 17.5, 2.65, 16, 5.5) +
    shell(w, h, 0.86, pro ? 22.6 : modern ? 20 : 17, pro ? 6.7 : 5.25) +
    shoe(w - (pro ? 76.6 : compact ? 75 : 70)) +
    eyepiece(
      pro ? 20.3 : 16.8,
      pro ? 12.7 : 10.85,
      pro || modern || e4 || m === 'X-E5',
      m !== 'X-Pro1',
    );
  if (m === 'X100' || m === 'X100S') {
    const s = m === 'X100S';
    return (
      base +
      rocker(99.7, 12.9) +
      display(15.5, 20.9, 71.9, 51.9) +
      column(9.6, 29.5, 9.7, [
        [s ? play : 'playback_zoom_in_button', 'play'],
        [s ? 'ae_button' : 'ae_zoom_out_button', 'AE'],
        [s ? 'drive_button' : 'af_button', s ? 'DRIVE' : 'AF'],
        [view, 'VIEW/MODE'],
      ]) +
      key(s ? 'af_ae_lock_button' : 'afl_ael_button', 95.2, 28.85, 'AFL/AEL') +
      circ(116, 29, 0.74, 'dot') +
      pad(104.1, 46.1, s ? 'selector' : '', menu, 1.06, 'command_dial') +
      key(back, 95.2, 64.2, 'DISP/BACK') +
      key(s ? q : 'raw_button', 113, 64.2, s ? 'Q' : 'RAW')
    );
  }
  if (m === 'X100T') {
    return (
      base +
      display(12.2, 20.9, 79, 51.7) +
      column(7, 28, 10.5, [
        [view, 'VIEW/MODE'],
        [play, 'play'],
        [del, 'delete'],
        ['wifi_button', 'Wi-Fi'],
      ]) +
      part('fn6_button', text(7, 54.9, 'Fn', 1.55, 2.5), circ(7, 59.5, 4.6, 'ink')) +
      key('drive_button', 80.8, 11.7, 'DRIVE') +
      wheel(100.8, 11.7, 'command_dial.press') +
      key('af_ae_lock_button', 98, 23.3, 'AEL/AFL') +
      key(q, 98, 32.75, 'Q') +
      pad(105.5, 48) +
      key(back, 98, 64, 'DISP/BACK')
    );
  }
  if (m === 'X-Pro1')
    return (
      base +
      key(view, 76.2, 14.8, 'VIEW/MODE', 4) +
      wheel(103, 19.2, 'command_dial') +
      thumb(118, 11.5, 16, 29) +
      key('afl_ael_button', 125.7, 24.7, 'AFL/AEL', 4.25) +
      key(q, 125.7, 36.1, 'Q') +
      display(15, 25.4, 79.9, 54.5) +
      column(10.3, 49.5, 11.25, [
        ['drive_button', 'DRIVE'],
        ['ae_button', 'AE'],
        ['af_button', 'AF'],
      ]) +
      key(play, 102.8, 36.6, 'play') +
      pad(111.3, 55.4, 'selector', menu, 1.2) +
      key(back, 104.7, 73.1, 'DISP/BACK')
    );
  if (m === 'X-Pro2' || m === 'X100F') {
    const second = pro,
      x = second ? 92 : 86,
      y = second ? 31 : 27.8;
    return (
      base +
      key(view, second ? 51.5 : 51, 12.5, 'VIEW/MODE') +
      (second
        ? pill('metering_button', 66, 12.5, '[ ]') +
          pill(ae, 80, 12.5, 'AE-L') +
          thumb(120, 15.7, 14, 47) +
          key(af, 127, 26, 'AF-L')
        : key('ael_afl_button', 79, 12.5, 'AEL/AFL')) +
      wheel(second ? 111 : 102, second ? 18.6 : 12.6) +
      key(second ? q : 'q_button', second ? 127 : 116, second ? 39 : 22, 'Q') +
      display(3.9, second ? 24 : 20, x - 12, h - (second ? 26 : 22)) +
      stick(x, y) +
      key(play, x, y + 14.3, 'play') +
      key(del, x, y + 26.9, 'delete') +
      key(back, x, y + 38.4, 'DISP/BACK') +
      pad(x + 17.6, y + 24.2, 'selector', menu, 1.06)
    );
  }
  if (m === 'X-Pro3')
    return (
      base +
      pill(drive, 67, 13.1, 'DRIVE') +
      pill('ae_af_lock_button', 80, 13.1, 'AE-L/AF-L') +
      wheel(104, 18.2) +
      thumb(123, 16.2, 11.7, 46.9) +
      key('fn3_button', 128.7, 26.5, 'Fn') +
      key('q_button', 128.7, 39, 'Q') +
      part(
        'lcd_touch_screen',
        box(4.2, 23.7, 85.8, 57.3, 1.1) +
          box(26, 34.5, 40.8, 35, 2) +
          box(32.9, 38.4, 27, 27, 0.4, 'shade'),
      ) +
      stick(99, 32) +
      key(menu, 99, 46.5, 'MENU/OK') +
      pill('play_button', 99, 59.2, 'PLAY') +
      key(back, 99, 71, 'DISP/BACK')
    );
  const e3 = m === 'X-E3',
    e5 = m === 'X-E5',
    vi = m === 'X100VI';
  const sx = e3 ? 84.4 : modern ? 89.4 : 85.6,
    col = sx + 8;
  return (
    base +
    display(
      4,
      modern ? 21 : 18,
      sx - 4,
      h - (modern ? 23 : 20),
      e3 ? 'lcd_monitor_touchscreen' : vi || e4 ? 'touchscreen' : 'lcd_touchscreen',
    ) +
    (e3
      ? key(view, 48, 11.8, 'VIEW/MODE') +
        key(drive, 63, 11.8, 'DRIVE') +
        key('ae_l_button', 78, 11.8, 'AE-L') +
        thumb(w - 15, 18, 14, 24) +
        key('af_l_button', w - 7.5, 23, 'AF-L')
      : key(drive, modern ? 54 : 48, 12.8, 'DRIVE') +
        key(vi ? 'af_ae_lock_button' : 'ael_afl_button', modern ? 80 : 75.5, 12.8, 'AEL/AFL') +
        (modern ? '' : key('play_button', 62, 12.8, 'play'))) +
    (e4 ? '' : wheel(w - 24, modern ? 12.8 : 13.6)) +
    (e5
      ? part(
          'film_simulation_dial',
          box(32, 0.4, 14, 5.2, 1.25) +
            each(9, (i) => path('M' + (34 + i * 1.28) + ' 1.45v3', 'fine')),
        )
      : '') +
    (e4 ? '' : key(e3 || vi ? q : 'q_button', w - (e3 ? 7.5 : 4.2), e3 ? 33 : 24, 'Q', 2.6)) +
    stick(col, modern ? 29.6 : e3 ? 28.2 : 40) +
    key(menu, col, modern || e3 ? 41.5 : 52.5, 'MENU/OK') +
    (modern
      ? pill(vi ? play : 'play_button', col, 53.7, 'PLAY') + key(back, col, 65.5, 'DISP/BACK')
      : e3
        ? key(back, col, 53.7, 'DISP/BACK') + key(play, col, 66, 'play')
        : key(back, col, 64.3, 'DISP/BACK')) +
    (vi ? key('bluetooth_button', col + 8, 65.5, 'bt', 2) : '')
  );
}
function compactBody(m: string, w: number, h: number) {
  const a7 = m === 'X-A7',
    m5 = m === 'X-M5',
    first = ['X-A1', 'X-A2', 'X-M1'].includes(m),
    a3 = m === 'X-A3',
    a10 = m === 'X-A10' || m === 'X-A20';
  const top = m5 ? 3.65 : 5.35;
  const base =
    lugs(w, m5 ? 10 : first ? 11.45 : 15.6, true) +
    dial(w - 46, 0.45, 17.6, 5.4) +
    shutter(w - 22, 1) +
    shell(w, h, 0.6, first ? 12 : 15, top - 0.6) +
    shoe(w - (m5 ? 67.1 : a7 ? 68.5 : 66.9)) +
    (m5
      ? part('rear_command_dial', dial(w - 17, top - 2.8, 15, 4.3))
      : dial(w - 17, top - 2.8, 15, 4.3)) +
    (m5 ? dial(2.8, 0.6, 19, 4.8) : box(6, 0.72, 24, 7, 1.9, 'thin'));
  if (a7 || m5) {
    const x = w - (m5 ? 15 : 9);
    return (
      base +
      display(8, 13, w - (m5 ? 30 : 24), h - 14, 'touchscreen', true) +
      pill(drive, m5 ? 18 : 73, 9, 'DRIVE', 8, 4) +
      pill(play, m5 ? 57 : 86, 9, 'play', 8, 4) +
      (m5
        ? part(
            'remote',
            circ(28.5, 6.9, 4.52) +
              circ(28.5, 6.9, 3.4, 'thin') +
              text(28.5, 7.5, 'MIC', 1.7, 3.65),
          ) + pill('ael_afl_button', 75, 9, 'AEL/AFL', 9, 4)
        : '') +
      stick(x, h - 27.2) +
      key(menu, x, h - 17, 'MENU/OK') +
      key(m5 ? 'disp_back_bluetooth_button' : back, x, h - 7.6, 'DISP/BACK') +
      (m5 ? group(x + 7, h - 7.6, engraving('bt', 2)) : '')
    );
  }
  return (
    base +
    display(
      3.1,
      first ? 12.8 : 10,
      83.6,
      h - (first ? 13.8 : 11),
      m === 'X-A5' ? 'touch_screen' : 'lcd_monitor',
    ) +
    (first ? pill('flash_pop_up_button', 35.4, 8.1, 'flash', 7.7, 5.6) : '') +
    thumb(88.8, 14.5, 24, 13.9) +
    part(
      first ? 'sub_command_dial.press' : 'sub_command_dial',
      path('M93 15Q100 8 107 15Z', 'mid') + path('M95 14.3Q100 10.4 105 14.3', 'fine'),
      box(92, 10, 16, 6, 2.8, 'ink'),
    ) +
    circ(92, 29.3, 0.64, 'dot') +
    key(play, 92.9, 33.6, 'play') +
    key(first ? 'movie_record_button' : 'movie_recording_button', 107.4, 33.6, 'record') +
    pad(100.4, 46.3, 'selector', menu, 0.96) +
    text(100.4, 40.1, 'AF', 1.67, 2.75) +
    text(107.4, 46.8, 'WB', 1.44, 2.72) +
    key(a3 ? 'display_back_button' : back, 92.9, 59.85, 'DISP/BACK') +
    key(a10 ? 'q_button' : q, 107.4, 59.85, 'Q')
  );
}
function pocket(m: string, w: number, h: number) {
  const xf = m === 'XF1';
  if (m === 'X half')
    return (
      lugs(w, 16) +
      dial(80, 0.4, 17.4, 4) +
      shell(w, h, 1, 19, 5) +
      shoe(48) +
      group(
        17.8,
        10,
        circ(0, 0, 8.6) +
          circ(0, 0, 7, 'thin') +
          circ(0, 0, 4.5, 'shade') +
          circ(1.2, -2.3, 0.8, 'dot'),
      ) +
      part(
        'still_movie_mode_switch',
        box(69, 10, 7.5, 5, 2.4) +
          circ(71.5, 12.5, 2.1, 'light') +
          text(64, 13.3, 'STILL', 1.85, 6.7) +
          text(81.6, 13.3, 'MOVIE', 1.85, 7.6),
      ) +
      key(play, 91, 12.6, 'play') +
      text(98, 13.3, 'PLAY', 1.66, 5.6) +
      part('secondary_lcd_monitor_touch_screen', box(13.8, 28, 8.8, 25.5, 4.4)) +
      display(32.4, 19.8, 32.4, 42.1, 'lcd_monitor_touch_screen')
    );
  if (m === 'XF10')
    return (
      lugs(w, 10) +
      dial(w - 33, 1, 14, 5) +
      dial(w - 17, 1, 15, 5) +
      shell(w, h, 1, 10, 3.4) +
      display(4, 10, 78, 53, 'touchscreen') +
      pill(drive, 43, 6, 'DRIVE') +
      pill(play, 57, 6, 'play') +
      thumb(87, 11, 24, 21) +
      key('fn_button', 107, 16, 'Fn') +
      key(q, 107, 26, 'Q') +
      stick(90, 39) +
      key(menu, 90, 50, 'MENU/OK') +
      key(back, 90, 59, 'DISP/BACK')
    );
  const x = w - 14;
  return (
    lugs(w, 11) +
    dial(w - 17, 0.7, 15, 4) +
    shell(w, h, xf ? 0.45 : 2.6, 7.5, 0) +
    display(3, 7.7, w - 31, h - 9) +
    part('flash_pop_up_switch', box(9.5, 3.1, 7.8, 2.7, 1.2) + box(11, 3.4, 4, 2, 1, 'thin')) +
    (xf ? wheel(w - 22, 9.4, 'main_command_dial') : thumb(x - 8, 6, 18, 13)) +
    key(play, x - 5.55, 26, 'play', 2.67) +
    key(xf ? 'movie_recording_button' : 'movie_record_button', x + 5.5, 26, 'record', 2.67) +
    pad(
      x,
      38.7,
      xf ? 'selector_button' : 'selector',
      menu,
      0.87,
      xf ? 'sub_command_dial' : 'command_dial',
    ) +
    key(back, x - 5.6, 50.9, 'DISP/BACK', 2.74) +
    key('e_fn_button', x + 5.6, 50.9, 'E-Fn', 2.74)
  );
}

function prism(
  x: number,
  bottom: number,
  wide: boolean,
  hasView: boolean,
  adjust = true,
  eye = false,
) {
  const k = wide ? 1.06 : 0.92,
    span = wide ? 21 : 23;
  return group(
    x,
    0,
    box(-10, 0.4, 20, 4, 0.8, 'mid') +
      box(-7, 0.7, 14, 2, 0.4, 'thin') +
      path(`M-${span} ${bottom}l1-13L-12 2.6H12L${span - 1} ${bottom - 13}l1 13Z`, 'out') +
      path(`M-${span - 2} ${bottom - 1.7}H${span - 2}M-10 4.1H10`, 'thin ink') +
      (adjust ? diopter(-16, bottom * 0.61) : '') +
      (hasView ? pill(view, 16, bottom * 0.6, 'VIEW/MODE', 5.8, 6.4) : '') +
      group(
        0,
        bottom * 0.566,
        circ(0, 0, 12.65) +
          circ(0, 0, 11.25, 'thin') +
          circ(0, 0, 9.92, 'shade') +
          box(-6.68, -5.2, 13.36, 10.4, 2.2) +
          circ(0, 0, 4.42, 'thin') +
          path('M-2.9-1.8q.5-1.2 2.44-1.47', 'light ink') +
          circ(1.5, 1, 0.69, 'dot') +
          (eye
            ? part('eye_sensor', box(-3.7, 6, 7.4, 2, 1, 'thin'))
            : box(-3.7, 6, 7.4, 2, 1, 'thin')),
        'scale(' + k + ')',
      ),
  );
}
function zoom(m: string, w: number, h: number) {
  if (m === 'X-S1')
    return (
      lugs(w, 39.2) +
      dial(82, 20, 18, 8) +
      dial(104, 24, 21, 10) +
      path(
        'M1 41Q1 31 14 30L45 14L80 18Q95 29 125 29Q134 29 134 42V102Q134 106 128 106H9Q1 106 1 97Z',
        'out',
      ) +
      prism(56, 41, true, false) +
      key('evf_lcd_button', 25, 35.5, 'EVF/LCD', 4) +
      key('movie_record_button', 86, 35.5, 'record', 4) +
      display(15, 45, 80, 60) +
      column(8.8, 51, 10.5, [
        [play, 'play'],
        ['ae_button', 'AE'],
        ['af_button', 'AF'],
        ['iso_button', 'ISO'],
        ['white_balance_button', 'WB'],
      ]) +
      key('ae_af_lock_button', 103, 56, 'AE/AF', 4) +
      pad(113, 77, 'selector_button', '', 1.34) +
      key(back, 103, 96, 'DISP/BACK') +
      key('raw_button', 123, 96, 'RAW')
    );
  const last = m === 'X30',
    ten = m === 'X10';
  const base =
    lugs(w, 17.5) +
    dial(w - 45, 1, 18, 6) +
    shutter(w - 23, 1.6) +
    dial(w - 17, 2.4, 15, 4) +
    shell(w, h, 1, 16, 4) +
    shoe(w - 58.3) +
    part('flash_pop_up_switch', box(3.3, 4.6, 3, 8.8, 1.3) + box(3.4, 7, 2.8, 3.6, 1, 'thin'));
  if (last)
    return (
      base +
      eyepiece(34, 10) +
      key(play, 12.5, 11, 'play') +
      key(view, 64.5, 11, 'VIEW/MODE') +
      pill('drive_button', 77, 11, 'DRIVE') +
      part(del, group(70, 11, engraving('delete', 2)), circ(70, 11, 3.8, 'ink')) +
      wheel(94, 15, 'command_dial.press') +
      display(3.4, 17.2, 82.5, 53.5) +
      key('af_ae_lock_button', 93.4, 25.6, 'AF-L/AE-L') +
      key(q, 93.4, 34.3, 'Q') +
      pad(99.6, 48.2, 'selector', 'selector.press') +
      key(back, 93.4, 62.3, 'DISP/BACK') +
      key('wifi_button', 106, 62.3, 'Fn')
    );
  return (
    base +
    eyepiece(24.8, 10.1, true) +
    wheel(94.2, 19.2, 'main_command_dial') +
    thumb(103, 15.4, 12, 19) +
    display(13.5, 17.3, 69, 51.1) +
    column(7.8, 26, 9.5, [
      [play, 'play'],
      ['ae_button', 'AE'],
      [ten ? 'af_button' : 'continuous_shooting_button', ten ? 'AF' : 'DRIVE'],
      [ten ? 'wb_button' : 'white_balance_button', 'WB'],
    ]) +
    key(ten ? 'afl_ael_button' : 'af_ae_lock_button', 91, 28.5, 'AFL/AEL') +
    pad(
      98.4,
      44.4,
      ten ? 'selector_button' : 'selector',
      ten ? '' : 'selector.press',
      0.98,
      'sub_command_dial',
    ) +
    key(back, 91, 59.4, 'DISP/BACK') +
    key(ten ? 'raw_button' : q, 105, 59.4, ten ? 'RAW' : 'Q')
  );
}
function topStrip(
  w: number,
  h: number,
  cx: number,
  top: number,
  seam: number,
  mode: boolean,
  ev: boolean,
  hasView: boolean,
  eye = false,
) {
  return (
    lugs(w, top + 6) +
    dial(4, top - 6.1, 20, 7.4) +
    (mode ? '' : dial(cx + 23.6, top - 6.2, 18, 7.2)) +
    (ev ? dial(w - 17, top - 3.8, 15, 5) : shutter(w - 24, top - 3.65)) +
    shell(w, h, top, seam) +
    prism(cx, seam + 1, !ev, hasView, true, eye)
  );
}
function xt(m: string, w: number, h: number, cx: number) {
  const n = parseInt(m.slice(3), 10),
    small = n >= 10,
    last = n === 50,
    entry = n >= 100,
    modern = n === 4 || n === 5 || last;
  const top = n === 1 ? 17.3 : n === 5 ? 16.75 : last ? 13.4 : entry ? 16 : small ? 12.8 : 18.1;
  const seam = small ? 29.3 : top + 12;
  const separate = ['X-T2', 'X-T4', 'X-T5', 'X-T20'].includes(m);
  const base =
    topStrip(w, h, cx, top, seam, false, true, !last) +
    key(
      n === 200 || last || m === 'X-T30 III' ? drive : del,
      small ? 11.25 : 10.6,
      seam - 7,
      'delete',
    ) +
    key(play, small ? 21.6 : 21.2, seam - 7, 'play');
  if (n === 200)
    return (
      base +
      key('fn1_button', 80, 23, 'Fn1') +
      key('fn2_button', 90, 23, 'Fn2') +
      wheel(108, 23, 'rear_command_dial') +
      display(8.5, 30.3, 92.8, h - 32, 'lcd_touchscreen', true) +
      stick(110.7, 57.1) +
      key(menu, 110.7, 67.2, 'MENU/OK') +
      key('display_back_button', 110.7, 75.9, 'DISP/BACK')
    );
  if (n === 100)
    return (
      base +
      wheel(103, 23, 'sub_command_dial') +
      display(3.5, 30.5, 83, h - 31.5, 'lcd_touchscreen') +
      key(q, 94.5, 45, 'Q') +
      pad(102, 59) +
      key(back, 94.5, 74, 'DISP/BACK')
    );
  const aeId = n === 2 || m === 'X-T30 II' ? 'ae_l_button' : n === 5 ? 'ael_button' : ae,
    afId = n === 2 || m === 'X-T30 II' ? 'af_l_button' : af;
  const qId = ['X-T2', 'X-T4', 'X-T30 II', 'X-T30 III'].includes(m) ? 'q_button' : q;
  const displayId = ['X-T3'].includes(m)
    ? 'touchscreen'
    : m === 'X-T30' || m === 'X-T30 III'
      ? 'touch_screen'
      : n === 1 || n === 2 || n === 10
        ? 'lcd_monitor'
        : 'lcd_touchscreen';
  const dials =
    key(modern ? 'af_on_button' : aeId, w - 38, seam - 7, modern ? 'AF/ON' : 'AE-L') +
    wheel(w - 24.2, seam - 7, n === 1 || m === 'X-T30 III' ? 'rear_command_dial' : rearDial) +
    (last ? '' : key(modern ? qId : afId, w - 10, seam - 7, modern ? 'Q' : 'AF-L'));
  const sx = small ? w - 29.5 : w - 41.65,
    columnX = sx + 7;
  const lcd =
    display(
      n === 4 ? 8.6 : 3.5,
      seam + 1.8,
      sx - (n === 4 ? 8.6 : 3.5),
      h - seam - 3,
      displayId,
      n === 4,
    ) + (n === 5 ? part('lcd_tilt_lock_release', box(0.3, 50, 2.9, 12, 0.7)) : '');
  if (small) {
    const thirty = n === 30;
    return (
      base +
      dials +
      lcd +
      thumb(w - 16, seam + 1, 15, 19) +
      (m === 'X-T30 III' ? text(47, h - 2.3, 'X-T30 III', 1.7, 8, 'sm') : '') +
      (thirty || last
        ? key(qId, w - 5.25, seam + 8, 'Q') +
          (last
            ? key(aeId, columnX, seam + 9, 'AEL') +
              key('fn2_button', w - 12.4, seam + 9, 'Fn2', 2.42)
            : '') +
          stick(columnX, h - 32.5) +
          key(menu, columnX, h - 20.8, 'MENU/OK') +
          key(last ? 'disp_back_bluetooth_button' : back, columnX, h - 9.35, 'DISP/BACK')
        : key(qId, columnX, h - 36.3, 'Q') +
          pad(w - 16, h - 22.5, separate ? 'separate' : 'selector') +
          key(back, columnX, h - 8.1, 'DISP/BACK') +
          (n === 10 ? key('fn7_button', w - 9, h - 8.1, 'Fn') : ''))
    );
  }
  return (
    base +
    dials +
    lcd +
    thumb(w - 20, seam + 1, 18.1, 21.8) +
    (modern ? text(w - 39, top + 2.5, 'STILL  •  MOVIE', 1.52, 14.5, 'sm') : '') +
    (n === 2 || n === 3
      ? path('M.5 43h2v24h-2M1.4 45v20', 'fine') + circ(w - 4.5, seam + 25, 0.72, 'dot')
      : '') +
    (n === 1
      ? key('focus_assist_button', columnX, seam + 6.5, '', 3.1) +
        text(columnX, seam + 12, 'FOCUS', 1.54, 6.5) +
        text(columnX, seam + 14, 'ASSIST', 1.54, 6.5) +
        key(q, columnX, seam + 21, 'Q')
      : key(modern ? aeId : qId, columnX, seam + 7.6, modern ? 'AEL' : 'Q') +
        stick(columnX + 1.5, seam + 19.7)) +
    pad(
      columnX + 6.1,
      h - 25.6,
      separate ? 'separate' : 'selector',
      n === 1 ? 'selector.press' : menu,
      1.08,
    ) +
    key(n === 5 ? 'disp_back_bluetooth_button' : back, columnX, h - 9.6, 'DISP/BACK')
  );
}
function sports(m: string, w: number, h: number, cx: number) {
  const s = m.startsWith('X-S'),
    first = m === 'X-H1',
    s20 = m === 'X-S20',
    h2s = m === 'X-H2S';
  const top = s ? 14 : 18.7,
    seam = top + 15;
  const base =
    topStrip(w, h, cx, top, seam, !s && !first, false, !s, h2s) +
    key(first ? del : drive, 10, seam - 8, 'delete') +
    key(play, 20.5, seam - 8, 'play') +
    (first ? '' : text(10, seam - 2.6, 'DRIVE', 1.52, 6)) +
    (s ? '' : text(13, seam + 4.4, m, 3.6, 14));
  if (s)
    return (
      base +
      thumb(w - 18, seam + 1, 16, 19.7) +
      key(s20 ? 'ael_button' : ae, 81, seam - 7, 'AEL') +
      key(s20 ? 'afon_button' : 'af_on_button', 92.6, seam - 7, 'AF/ON') +
      wheel(w - 15, seam - 10, 'rear_command_dial') +
      display(8, 31.2, 84, h - 32.5, 'touch_screen', true) +
      key(s20 ? 'fn_button' : 'function_button', 99, 36.7, 'Fn', 2.53) +
      stick(100.5, 46) +
      key(menu, 104.2, 65.8, 'MENU/OK') +
      key(s20 ? back : 'display_back_button', 104.2, 75.1, 'DISP/BACK') +
      (s20 ? key('bluetooth_button', 113, 75.1, 'bt', 2.44) : '')
    );
  const col = first ? 99.6 : 97.4;
  return (
    base +
    thumb(w - 23, seam + 1, 21, 26) +
    wheel(w - (first ? 24 : 12.3), seam - 7.5, first ? rearDial : 'rear_command_dial', 14) +
    key(
      first || h2s ? 'af_on_button' : 'afon_button',
      w - (first ? 40.8 : 29.8),
      seam - 7.5,
      'AF/ON',
      3.53,
    ) +
    (first
      ? key(ae, w - 51.7, seam - 7.5, 'AEL', 3.44)
      : stick(92.4, seam - 6, 5.5) + key('ael_button', col, seam + 8, 'AEL')) +
    (first
      ? stick(col, seam + 12) + key(q, w - 6.5, seam + 8, 'Q')
      : key(h2s ? q : 'q_button', col, seam + 18, 'Q')) +
    display(
      first ? 4 : 8.7,
      seam + 6.2,
      first ? 87 : 81.9,
      h - seam - 7.5,
      first ? 'lcd_touch_screen' : 'lcd_touchscreen',
      !first,
    ) +
    pad(col + 6, h - 26, first ? 'selector_buttons' : 'separate', menu, 1.12) +
    key(back, col, h - 9, 'DISP/BACK') +
    (first
      ? ''
      : key('bluetooth_button', col + 9, h - 9, 'bt', 2.4) +
        (h2s ? '' : key('secondary_monitor_backlight_button', w - 7, seam + 8, '+', 2.3)))
  );
}

function focusMode(x: number, y: number) {
  return part(
    'focus_mode_selector',
    group(
      x,
      y,
      circ(0, 0, 4) +
        circ(0, 0, 2.9, 'shade') +
        box(-0.8, -1, 6, 2, 0.6) +
        text(-6, -2.5, 'S', 1.9, 1.5) +
        text(-6, 0.8, 'C', 1.9, 1.5) +
        text(-6, 4, 'M', 1.9, 1.5),
    ),
  );
}
function gfx(m: string, w: number, h: number) {
  if (m === 'GFX100RF')
    return (
      lugs(w, 15) +
      shell(w, h, 0.6, 20) +
      eyepiece(17, 13, true) +
      focusMode(53, 12) +
      part(
        'aspect_ratio_dial',
        circ(74, 11.6, 10.5) +
          circ(74, 11.6, 4.35, 'thin') +
          circ(74, 11.6, 1, 'dot') +
          each(40, (i) => group(74, 11.6, path('M0-9.66V-8.74', 'fine'), 'rotate(' + i * 9 + ')')),
      ) +
      key('ael_afl_button', 93, 12.8, 'AEL/AFL') +
      wheel(114, 16) +
      key('q_button', w - 5, 26, 'Q', 2.64) +
      display(4, 28, 87, 60, 'lcd_touchscreen') +
      stick(101.3, 37.8, 5.2) +
      key(menu, 101.3, 50.7, 'MENU/OK') +
      key(back, 101.3, 61, 'DISP/BACK') +
      pill('play_button', 101.3, 71.5, 'PLAY') +
      pill(drive, 101.3, 82, 'DRIVE/DEL')
    );
  if (m === 'GFX 50R')
    return (
      lugs(w, 18.4) +
      shoe(w - 90) +
      dial(w - 58, 0.7, 24, 7) +
      shutter(w - 24, 0.6) +
      dial(w - 17, 3.95, 13, 4) +
      shell(w, h, 0.7, 23, 5.3) +
      eyepiece(24.7, 14, true) +
      key(view, 58, 15, 'VIEW/MODE') +
      key(del, 78, 15, 'delete') +
      focusMode(92, 15) +
      key('ae_lock_button', 110, 15, 'AEL') +
      wheel(128, 15) +
      key('af_lock_button', 145, 15, 'AFL') +
      key('q_button', 151, 41, 'Q') +
      display(18, 25, 88, 69, 'lcd_touchscreen') +
      stick(116, 33) +
      key(menu, 116, 47, 'MENU/OK') +
      key(play, 116, 59, 'play') +
      key(back, 116, 71, 'DISP/BACK')
    );
  const early = m === 'GFX 50S',
    two = m === 'GFX100 II';
  const top = early ? 10 : two ? 24 : 16.5,
    seam = top + 14;
  const base =
    lugs(w, top + 4) +
    dial(5, top - 6, 21, 7) +
    shell(w, h, top, seam) +
    (early
      ? box(27, 0.5, 54, 17.8, 1.5) + box(31, 3, 46, 12, 1, 'thin')
      : prism(two ? 56 : 55, seam, true, !two, false)) +
    wheel(w - 27, seam - 6, early || two ? rearDial : 'rear_command_dial', 16) +
    (early ? key('q_button', w - 6, seam + 10, 'Q') : '') +
    display(
      7,
      seam + 5,
      86.5,
      h - seam - 7,
      early ? 'lcd_monitor' : two ? 'touch_screen' : 'touchscreen',
    );
  if (early)
    return (
      base +
      key('af_on_button', 101.5, 17, 'AF/ON') +
      key(play, 89, 23, 'play', 2.7) +
      key(del, 79, 23, 'delete', 2.7) +
      stick(104, 36) +
      key('ae_lock_button', 104, 49, 'AEL') +
      pad(110, 64.5, 'selector', menu, 1.17) +
      key(back, 104, 84, 'DISP/BACK')
    );
  return (
    base +
    (two ? '' : key('secondary_backlight_button', 81, seam - 6, '☼', 2.9)) +
    thumb(w - 34, seam + 2, 32, 29) +
    key('q_button', w - 6, seam + 10, 'Q') +
    key('drive_button', 12, seam - 6, 'DRIVE') +
    key(del, 24, seam - 6, 'delete') +
    focusMode(91, seam - 6) +
    key(two ? 'afon_button' : 'af_on_button', 106, seam - 6, 'AF/ON', 3.8) +
    stick(104, seam + 10, 5.7) +
    key('ael_button', 104, seam + 23, 'AEL') +
    key(menu, 104, seam + 35, 'MENU/OK') +
    key(back, 104, seam + 47, 'DISP/BACK') +
    key(play, 104, seam + 59, 'play') +
    (two ? part('tilt_lock_release', box(3, 54, 3, 17, 1)) : '')
  );
}

export function rear(model: string, w: number, h: number, cx: number): string {
  if (model === 'X70') return x70(w, h);
  if (['X-E1', 'X-E2', 'X-E2S'].includes(model)) return earlyE(model, w, h);
  if (model.startsWith('X-E') || model.startsWith('X-Pro') || model.startsWith('X100'))
    return range(model, w, h);
  if (model.startsWith('X-T')) return xt(model, w, h, cx);
  if (model.startsWith('X-A') || model.startsWith('X-M')) return compactBody(model, w, h);
  if (['X10', 'X20', 'X30', 'X-S1'].includes(model)) return zoom(model, w, h);
  if (model.startsWith('X-S') || model.startsWith('X-H')) return sports(model, w, h, cx);
  if (model.startsWith('GFX')) return gfx(model, w, h);
  if (['XQ1', 'XQ2', 'XF1', 'XF10', 'X half'].includes(model)) return pocket(model, w, h);
  throw Error('No rear drawing for ' + model);
}
