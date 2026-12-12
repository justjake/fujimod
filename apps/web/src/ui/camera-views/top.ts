import { group, each, path, circ, box, text, button, lugs, part } from './geometry.ts';

const spin = (angle: number, art: string) => group(0, 0, art, 'rotate(' + angle + ')');
type Plate = 'bridge' | 'small' | 'xt' | 'sports' | 'rangefinder' | 'compact';
function family(model: string): Plate {
  if (model === 'X-S1') return 'bridge';
  if (
    model === 'X-T100' ||
    model === 'X-T200' ||
    model.startsWith('X-A') ||
    model.startsWith('X-M')
  )
    return 'small';
  if (model.startsWith('X-T')) return 'xt';
  if (
    model.startsWith('X-S') ||
    model.startsWith('X-H') ||
    ['GFX 50S', 'GFX100S', 'GFX100 II'].includes(model)
  )
    return 'sports';
  if (
    model === 'X70' ||
    model.startsWith('X100') ||
    model.startsWith('X-E') ||
    model.startsWith('X-Pro') ||
    model.startsWith('GFX')
  )
    return 'rangefinder';
  return 'compact';
}

/** Approximate setbacks from the frontmost and rearmost projections, in mm. */
export function plateBounds(m: string, d: number): { front: number; back: number } {
  switch (family(m)) {
    case 'bridge':
      return { front: 90, back: 14 };
    case 'small': {
      const front = (d - 27) * 0.52;
      return { front, back: d - front - 27 };
    }
    case 'xt': {
      const front = Math.max(4, (d - 32) * 0.52);
      return { front, back: d - front - 30 };
    }
    case 'sports':
      return m.startsWith('X-S')
        ? { front: 21.3, back: 12.3 }
        : m === 'GFX 50S'
          ? { front: 27, back: 24 }
          : { front: 31.2, back: 16 };
    case 'rangefinder': {
      const early = ['X-E1', 'X-E2', 'X-E2S'].includes(m),
        gfx = m.startsWith('GFX');
      const front =
        m === 'X70'
          ? d - 30.4
          : m === 'GFX100RF'
            ? d - 42
            : m.startsWith('X100')
              ? d - 36.3
              : m === 'X-E4'
                ? 3.65
                : early
                  ? 5.3
                  : gfx
                    ? 17.4
                    : 8.3;
      const back = m.startsWith('X-E')
        ? m === 'X-E4'
          ? 3
          : early
            ? 3.8
            : 5.7
        : m === 'X70'
          ? 4.45
          : gfx
            ? 8
            : 5;
      return { front, back };
    }
    case 'compact':
      return {
        front:
          m === 'X half'
            ? 15.2
            : m === 'XF10'
              ? 12.8
              : m.startsWith('XQ')
                ? 7
                : m === 'XF1'
                  ? 6.5
                  : d - 33,
        back: 3.1,
      };
  }
}
// Each position is a spoke. Leave room for the ISO window or the gap
// between A and B on the smaller dials. A dash reserves an unmarked stop.
function speeds(model: string) {
  const fast = ['X-T2', 'X-T3', 'X-T4', 'X-T5', 'X-H1', 'X-Pro2', 'X-Pro3'].includes(model);
  const pro = model.startsWith('X-Pro');
  const sync180 = model.startsWith('X-E') || model.startsWith('X-T') || pro;
  const gap =
    (fast && !pro) || model.startsWith('GFX 50') || model === 'X-Pro1'
      ? ''
      : model === 'X-E4' || model === 'X-E5'
        ? 'P - '
        : model === 'X100F' || model === 'X100V' || model === 'X100VI' || model === 'GFX100RF'
          ? 'C - - '
          : '- - ';
  const sync = fast ? '250x' : sync180 ? '180x 250' : '250';
  return (
    'A ' + gap + 'B T 1 2 4 8 15 30 60 125 ' + sync + ' 500 1000 2000 4000' + (fast ? ' 8000' : '')
  );
}
const modes = 'P S A M C AUTO SP Adv. ◯';
function sensitivity(model: string) {
  const start =
    model === 'X-T5'
      ? '125 '
      : ['X-T3', 'X-T4'].includes(model)
        ? '160 '
        : model === 'GFX 50S'
          ? '100 '
          : '';
  return 'A ' + start + '200 400 800 1600 3200 6400 ' + (model === 'X-T1' ? 'H1 H2 L' : '12800 L');
}
const film = 'C1 C2 C3 STD V A NC NN CC A E';
const drive = 'S CL CH BKT Adv. P ◉';
function wheel(id: string, x: number, y: number, r: number, scale = '', lock = '', windowId = '') {
  const markings = scale ? scale.split(' ') : [];
  const ev = id === 'exposure_compensation_dial';
  const speed = id.startsWith('shutter_speed');
  const sensitivity = id === 'sensitivity_dial';
  const step = ev ? 44 : (sensitivity ? -360 : 360) / Math.max(1, markings.length);
  const zero = ev ? -((markings.length - 1) * step) / 2 : sensitivity ? 180 : 0;
  const radius = r - 1.62;
  const size = speed ? Math.min(1.94, r * 0.192) : 1.94;
  // Start each inscription at the rim. As labels get longer they extend
  // inward toward the lock, keeping the first digit on a common circle.
  function inscription(name: string, i: number) {
    if (name === '-') return '';
    const width = Math.min(radius - (lock ? 3.54 : 2.7), name.length * size * 0.56);
    return spin(zero + step * i, text(-radius + width / 2, size * 0.355, name, size, width, 'sm'));
  }
  const knurl = each(48, (i) => spin(7.5 * i, path('M0 -' + (r - 0.55) + 'v-.4', 'fine micro')));
  const crown =
    circ(0, 0, r, 'out') +
    circ(0, 0, r - 0.86, 'thin') +
    knurl +
    markings.map(inscription).join('') +
    (ev
      ? each((markings.length - 1) * 3, (i) =>
          i % 3
            ? spin(zero - 90 + (i * step) / 3, path('M0 -' + (r - 1.42) + 'v.49', 'light micro'))
            : '',
        )
      : '');
  const locking = lock ? part(lock, button(0, 0, 3.18)) : '';
  const window = windowId
    ? part(
        windowId,
        spin(
          markings.includes('C') ? 48 : 31,
          box(-r + 1.3, -1.48, 4.45, 2.96, 0.62, 'thin') +
            text(-r + 3.52, 0.59, '200', 1.5, 3.32, 'sm'),
        ),
      )
    : '';
  return group(
    x,
    y,
    part(id, crown) +
      (scale ? spin(sensitivity ? 180 : 0, path('M-' + (r + 1.8) + ' 0h.92', 'light ink')) : '') +
      locking +
      window,
  );
}
const ev = (x: number, y: number, r = 8.55, span = 3) =>
  wheel(
    'exposure_compensation_dial',
    x,
    y,
    r,
    span === 2 ? '−2 −1 0 +1 +2' : '−3 −2 −1 0 +1 +2 +3',
  );
const key = (id: string, x: number, y: number, name = '', r = 2.68) =>
  part(
    id,
    group(
      x,
      y,
      circ(0, 0, r) +
        circ(0, 0, r - 0.64, 'thin') +
        (name === 'REC'
          ? circ(0, 0, 1.18, 'solid')
          : text(0, 0.68, name, 1.9, Math.min(name.length * 1.25, r * 1.4), 'sm')),
    ),
    circ(x, y, r + 1.4, 'ink'),
  );
function release(x: number, y: number, id = 'power_switch', thread = true) {
  return group(
    x,
    y,
    (id
      ? part(
          id,
          circ(0, 0, 5.88, 'mid') +
            path('M-3.2-4.8l-1-1.35Q-2.8-7.7.55-6.94L.2-4.85Z', 'mid') +
            path('M-1.7-6.7v1', 'thin'),
        )
      : '') +
      part(
        'shutter_button',
        button(0, 0, 4.54) + (thread ? circ(0, 0, 1.26, 'shade') + circ(0, 0, 0.53, 'thin') : ''),
        circ(0, 0, 6.72, 'ink'),
      ),
  );
}
function shoe(x: number, y: number) {
  return part(
    'hot-shoe',
    group(
      x,
      y,
      box(-10.15, -9.25, 20.3, 18.5, 0.65) +
        box(-8, -8.2, 16, 16.4, 0.4, 'thin') +
        [-1, 1]
          .map((i) =>
            group(
              0,
              0,
              path('M9.6-8.5H6V7.4H9.6M7-8.5V7.4', 'mid') + path('M9-8.5V7.4', 'fine'),
              'scale(' + i + ' 1)',
            ),
          )
          .join('') +
        path('M-4 9V0a4 4 0 1 1 8 0v9M-1 9V3h2v6', 'thin ink') +
        circ(0, -5.9, 1.1, 'shade') +
        circ(0, 0, 1.75) +
        circ(0, 0, 0.8, 'solid') +
        circ(-2.4, 3.65, 0.7, 'solid') +
        circ(2.4, 3.65, 0.7, 'solid') +
        circ(2.4, 6.8, 0.7, 'solid'),
    ),
  );
}
function logo(m: string, x: number, y: number) {
  return group(
    x,
    y,
    text(0, 0, 'FUJIFILM', 3.93, 19) + text(-3.6, 4.05, m, 2.95, Math.min(m.length * 2.25, 14)),
  );
}
function fixedLens(cx: number, r: number, d: number, ring: string, aperture = '') {
  const band = Math.min(6, d * 0.37);
  return group(
    cx,
    0,
    box(2 - r, 0.35, 2 * r - 4, d, 2, 'out') +
      path('M' + (3 - r) + ' 1.65h' + (2 * r - 6), 'thin ink') +
      part(
        ring,
        box(-r, 2.58, 2 * r, band, 0.8) +
          each(Math.floor(2 * r - 1), (i) =>
            path('M' + (i - r + 1) + ' 3.26v' + (band - 1.4), 'fine sm'),
          ),
      ) +
      (d > 20
        ? path(
            'M' +
              (3 - r) +
              ' 10h' +
              (2 * r - 6) +
              'M' +
              (3 - r) +
              ' ' +
              (d - 7.6) +
              'h' +
              (2 * r - 6),
            'thin ink',
          )
        : '') +
      (aperture
        ? part(
            'aperture_ring',
            box(-r + 1, d - 5.56, 2 * r - 2, 6.25, 0.85) +
              aperture
                .split(' ')
                .map((name, i, names) =>
                  text((i - (names.length - 1) / 2) * 5.5, d - 2.2, name, 2.32, name.length * 1.3),
                )
                .join('') +
              path('M0 ' + (d - 5.4) + 'v1', 'light ink'),
          )
        : ''),
  );
}
// The plate sits between the lens or mount and the rear LCD hinge.
function body(
  w: number,
  d: number,
  front: number,
  back: number,
  axis: number,
  mountWidth: number,
  grip = 0,
  slotted = false,
) {
  const rear = d - back;
  const mount = mountWidth
    ? group(
        axis,
        front,
        box(-mountWidth / 2, -3.32, mountWidth, 5, 1.1) +
          path('M' + (1 - mountWidth / 2) + ' -1.98h' + (mountWidth - 2), 'thin ink') +
          box(-1.26, -3.2, 2.52, 1.55, 0.25, 'solid'),
      )
    : '';
  const hand = grip
    ? group(
        w - grip,
        0,
        path(
          'M-2 ' +
            (front + 9) +
            'Q-1 1 11 .6H' +
            (grip - 10) +
            'Q' +
            grip +
            ' 1 ' +
            grip +
            ' 14V' +
            (rear - 4) +
            'H0Z',
          'out',
        ) + path('M1 ' + front + 'Q2 2.45 11 2.45H' + (grip - 10) + 'q7 0 8 10', 'thin ink'),
      )
    : '';
  const hinge =
    back > 8
      ? box(5, rear, 84, 4.62, 1, 'shade') +
        box(6, rear + 2, 82, 2.34, 0.8, 'thin') +
        box(5.5, rear + 4, 82, back - 4.9, 1.45, 'thin') +
        path('M8 ' + (rear + 5.15) + 'h77M8 ' + (d - 2.8) + 'h77', 'fine sm')
      : '';
  return (
    hand +
    mount +
    lugs(w, front + 10, slotted) +
    box(4, rear - 3, Math.min(w - 24, 86), back + 2.6, 1.48) +
    hinge +
    path('M6 ' + (d - 1.58) + 'h' + Math.min(w - 28, 82), 'thin ink') +
    box(0.3, front, w - 0.6, rear - front, 4.55, 'out') +
    path(
      'M1.95 ' +
        (front + 4.7) +
        'q.5-3 4-3h' +
        (w - 12) +
        'q4 0 4.2 3M5 ' +
        (rear - 1.67) +
        'h' +
        (w - 10),
      'fine sm',
    )
  );
}
function lowerLever(id: string, x: number, y: number, name: string) {
  return group(
    x,
    y,
    part(id, path('M-3-2L3-1.5V1.4L-3 2Z', 'mid') + path('M.5-1v2M1.65-1v2', 'thin')) +
      text(1, 4.32, name, 1.76, Math.min(9, name.length * 1.22), 'sm'),
  );
}
function rangefinder(m: string, w: number, d: number, axis: number) {
  const xe = m.startsWith('X-E'),
    early = ['X-E1', 'X-E2', 'X-E2S'].includes(m),
    pro = m.startsWith('X-Pro'),
    gfx = m.startsWith('GFX');
  const x70 = m === 'X70',
    fixed = m.startsWith('X100') || x70 || m === 'GFX100RF';
  const { front, back } = plateBounds(m, d);
  const rear = d - back;
  const sx = w - (pro ? 40.3 : gfx ? 46 : xe ? 41.25 : x70 ? 42.5 : 41.75),
    sy = (front + rear) / 2;
  const fn = early
    ? m === 'X-E1'
      ? 'fn_button'
      : 'fn7_button'
    : m === 'X100T'
      ? 'fn1_button'
      : m === 'X100F'
        ? 'metering_button'
        : x70
          ? 'movie_record_button'
          : m === 'X-Pro2'
            ? 'movie_record_button'
            : ['X-Pro1', 'X-E4', 'X100', 'X100S'].includes(m)
              ? 'fn_button'
              : 'fn1_button';
  const ss =
    m === 'X100F'
      ? 'shutter_speed_iso_dial'
      : m === 'X100VI'
        ? 'shutter_speed_sensitivity_dial'
        : 'shutter_speed_dial';
  const lock = pro ? (m === 'X-Pro1' ? 'shutter_speed_dial_release' : 'dial_lock_release') : '';
  const windowId = ['X-Pro2', 'X-Pro3', 'X100V', 'GFX100RF'].includes(m) ? 'sensitivity_dial' : '';
  const shutterX = w - (pro ? 20 : xe || x70 ? 23 : gfx ? 24 : 23.5);
  const label = fn === 'movie_record_button' ? 'REC' : m === 'X100F' ? '◉' : 'Fn';
  const power = ['X100', 'X-E4', 'X-Pro3'].includes(m) ? 'on_off_switch' : 'power_switch';
  const dialY = rear - (gfx ? 10.4 : 9.35);
  const aperture = gfx
    ? 'A 22 16 11 8 5.6 4'
    : x70
      ? 'A 16 11 8 5.6 4 2.8'
      : 'A 16 11 8 5.6 4 2.8 2';
  const lensRing = ['X100', 'X100S', 'X100T'].includes(m) ? 'focus_ring' : 'control_ring';
  const eyepiece = x70
    ? ''
    : box(5, rear - 1, 24, back + 0.7, 1.5) + box(7, rear + 0.4, 20, back - 1.05, 1, 'thin');
  const flash = early
    ? box(24, front + 1.6, 19.8, rear - front - 3.3, 1.25) +
      path('M26 ' + (rear - 4) + 'h15.8', 'thin')
    : m === 'X-E5'
      ? wheel('film_simulation_dial', 20, sy, 8.7, '') +
        box(15, sy - 1.75, 10, 3.5, 0.72) +
        text(20, sy + 0.68, 'ACROS', 1.89, 7.4)
      : '';
  return (
    (fixed ? fixedLens(axis, gfx ? 31 : 26.5, front, lensRing, aperture) : '') +
    body(
      w,
      d,
      front,
      back,
      axis,
      fixed ? 0 : gfx ? 76 : 60,
      early || m === 'X-E4' || fixed ? 0 : 24,
      m === 'X-E4',
    ) +
    eyepiece +
    path(
      'M' + (sx - 13) + ' ' + front + 'v' + (sy - front - 3) + 'l-2.5 5v' + (rear - sy - 2),
      'mid ink',
    ) +
    flash +
    (early ? logo(m, 12.7, sy - 1) : m !== 'X-E5' ? logo(m, 18, sy - 1) : '') +
    (x70
      ? text(shutterX - 8.9, front + 5.12, 'ON', 1.72, 3.2) +
        text(shutterX - 9.2, front + 7.55, 'OFF', 1.72, 4.15)
      : '') +
    (early
      ? path('M8 ' + (front + 3.4) + 'h8m-8 ' + (rear - front - 6.4) + 'h8', 'thin ink')
      : '') +
    shoe(axis, rear - 10.7) +
    circ(axis - 8, front + 3.56, 0.65, 'dot') +
    circ(axis + 8, front + 3.56, 0.65, 'dot') +
    (m === 'X-E3' || x70
      ? lowerLever('auto_mode_selector_lever', sx + 11.4, sy + 4.25, 'AUTO')
      : '') +
    wheel(
      ss,
      sx,
      sy,
      gfx ? 11.96 : pro ? 11.16 : 9.83,
      speeds(m),
      lock,
      windowId || (ss !== 'shutter_speed_dial' ? ss : ''),
    ) +
    ev(
      w - (pro ? 11 : x70 ? 9.38 : 9.8),
      dialY,
      pro ? 9.05 : 8.25,
      ['X100', 'X100S', 'X-E1', 'X-Pro1'].includes(m) ? 2 : 3,
    ) +
    release(shutterX, front + 7.96, power, !x70) +
    key(fn, w - (pro ? 7.4 : 10.9), front + 5.16, label, 2.53) +
    (m === 'X-E4' ? key('q_button', shutterX, rear - 6.55, 'Q') : '') +
    (x70
      ? part(
          'drive_button',
          box(shutterX - 3.8, rear - 8.45, 7.6, 4.1, 1.65) +
            text(shutterX, rear - 5.64, 'DRIVE', 1.9, 6.05),
        )
      : '')
  );
}

function finder(
  cx: number,
  front: number,
  rear: number,
  d: number,
  width: number,
  removable = false,
) {
  const r = width / 2;
  if (removable)
    return (
      box(cx - r, front - 3, width, rear - front + 3, 2) +
      box(cx - 17, front - 0.6, 34, 8, 1) +
      each(14, (i) => path('M' + (cx - 12.5 + 1.9 * i) + ' ' + (front + 0.9) + 'v4.95', 'thin')) +
      shoe(cx, rear - 12)
    );
  return group(
    cx,
    0,
    box(-15, rear - 3, 30, d - rear + 2.6, 2.5, 'mid') +
      box(-13.8, rear - 1, 27.6, d - rear - 1, 1.8, 'shade') +
      box(-13.8, d - 4.4, 27.6, 3.3, 0.95, 'shade') +
      path(
        'M-' +
          r +
          ' ' +
          (rear - 1) +
          'V' +
          (front + 4) +
          'l6-7h' +
          (width - 12) +
          'l6 7V' +
          (rear - 1) +
          'Z',
        'out',
      ) +
      path(
        'M-' +
          (r - 0.7) +
          ' ' +
          (front + 4) +
          'l6 4V' +
          (rear - 1) +
          'M' +
          (r - 0.7) +
          ' ' +
          (front + 4) +
          'l-6 4V' +
          (rear - 1) +
          'M-' +
          (r - 6) +
          ' ' +
          (front + 8) +
          'h' +
          (width - 12),
        'thin ink',
      ) +
      box(-r + 7, front - 0.85, width - 14, 7.3, 1, 'shade') +
      text(0, front + 4.2, 'FUJIFILM', 3.85, 18.5, 'sm') +
      shoe(0, rear - 10.35),
  );
}
function xt(m: string, w: number, d: number, axis: number) {
  const n = Number(m.slice(3).split(' ')[0]),
    little = n >= 10,
    fifty = n === 50,
    short = little && !fifty;
  const { front, back } = plateBounds(m, d),
    rear = d - back;
  const a = w - (short ? 37.3 : fifty ? 36.5 : 42.5),
    b = short ? 17.8 : fifty ? 14.45 : axis - 36.35;
  const cy = front + 14.55,
    r = short ? 9.15 : 10.15;
  const power = [2, 4, 30].includes(n) && m !== 'X-T30 III' ? 'on_off_switch' : 'power_switch';
  const still = n >= 4 && !little,
    sim = fifty || m === 'X-T30 III';
  const fn =
    n === 1
      ? 'fn2_button'
      : n === 10
        ? 'movie_record_button'
        : m === 'X-T30 III'
          ? 'fn_button'
          : 'fn1_button';
  return (
    body(w, d, front, back, axis, 60, n >= 3 ? 31 : 0) +
    finder(axis, front, rear, d, short ? 36 : 41) +
    lowerLever(
      little ? 'flash_pop_up_lever' : 'drive_dial',
      b - 4,
      cy + 9.6,
      little ? '⚡' : 'S CL CH',
    ) +
    wheel(
      little ? (sim ? 'film_simulation_dial' : 'drive_dial') : 'sensitivity_dial',
      b,
      cy,
      r,
      little ? (sim ? film : drive) : sensitivity(m),
      little ? '' : n === 5 ? 'dial_lock_release' : 'sensitivity_dial_lock_release',
    ) +
    lowerLever(
      little ? 'auto_mode_selector_lever' : still ? 'still_movie_mode_dial' : 'metering_dial',
      a + 6.6,
      cy + 8.7,
      little ? 'AUTO' : still ? 'STILL' : '◉',
    ) +
    wheel(
      'shutter_speed_dial',
      a,
      cy,
      r,
      speeds(m),
      little ? '' : n === 5 ? 'dial_lock_release' : 'shutter_speed_dial_lock_release',
    ) +
    ev(w - (fifty ? 12.7 : 11.5), rear - 8.3, fifty ? 7.25 : 8.56) +
    release(w - (little ? 20.95 : 24.3), front + 7.58, power, n !== 1) +
    key(fn, w - 8.4, front + 5.52, n === 10 ? 'REC' : 'Fn') +
    (n === 1 ? key('movie_record_button', w - 16.9, front + 5.45, 'REC') : '') +
    (fifty ? key('drive_delete_button', 4.9, front + 4.34, '◫') : '')
  );
}
function small(m: string, w: number, d: number, axis: number) {
  const xm = m === 'X-M5',
    a7 = m === 'X-A7',
    entry = m.startsWith('X-T'),
    t200 = m === 'X-T200';
  const { front, back } = plateBounds(m, d),
    rear = d - back;
  const noShoe = ['X-A10', 'X-A20'].includes(m),
    press = a7 || t200;
  const left = entry
    ? finder(axis, front, rear, d, 36) +
      wheel('function_dial', 17.5, front + 13, 9.7) +
      lowerLever('flash_pop_up_lever', 22.2, front + 21.5, '')
    : (noShoe ? '' : shoe(axis, rear - 10.1)) +
      (xm
        ? wheel('film_simulation_dial', 13, front + 12.3, 9.34, film)
        : box(5, front + 3.6, 22, 18.5, 2, 'mid')) +
      text(xm ? 33 : axis + 16.4, front + 7, m, 2.62, xm ? 9 : 10);
  const power = press
    ? 'front_command_dial'
    : ['X-A10', 'X-A20', 'X-A3'].includes(m)
      ? 'on_off_switch'
      : 'power_switch';
  const shutterX = w - (xm ? 18.4 : 22.5);
  const keyId =
    xm || t200
      ? 'movie_recording_button'
      : entry
        ? 'movie_record_button'
        : a7
          ? 'fn1_button'
          : 'fn_button';
  return (
    body(w, d, front, back, axis, 57, t200 ? 29 : 0, true) +
    left +
    wheel('mode_dial', w - (xm ? 34 : 38), front + 13.5, 9, modes) +
    wheel(press || xm ? 'rear_command_dial' : 'main_command_dial', w - 9.54, rear - 6.5, 7.7) +
    release(shutterX, front + 7.67, power, false) +
    key(keyId, w - 6.5, front + 5.3, entry || xm ? 'REC' : 'Fn') +
    (xm
      ? key('quick_menu_button', w - 21.8, rear - 5.65, 'Q')
      : press
        ? key('on_off_button', w - 23.52, rear - 5.1, '⏻')
        : entry
          ? key('function_button', w - 22.5, rear - 5.4, 'Fn')
          : '')
  );
}
function monitor(x: number, y: number, w: number, h: number) {
  return group(
    x,
    y,
    box(0, 0, w, h, 2) +
      box(1.27, 1.27, w - 2.54, h - 2.54, 1.2, 'thin') +
      text(w / 2, h * 0.44, '125   F5.6', 4.1, w * 0.68) +
      text(w / 2, h * 0.69, 'ISO 200   RAW', 2.25, w * 0.67) +
      each(17, (i) =>
        path(
          'M' + (4 + ((w - 8) * i) / 16) + ' ' + (h - 5) + 'v' + (i % 4 ? 0.74 : 1.73),
          'fine sm',
        ),
      ),
  );
}
function sports(m: string, w: number, d: number, cx: number) {
  const h1 = m === 'X-H1',
    s = m.startsWith('X-S'),
    s20 = m === 'X-S20',
    gfx = m.startsWith('GFX'),
    early = m === 'GFX 50S',
    late = m === 'GFX100 II';
  const { front, back } = plateBounds(m, d),
    rear = d - back,
    gx = w - (s ? 17 : 21);
  const leftX = s ? 14.6 : 17.55,
    y = (front + rear) / 2;
  const hundred = m === 'GFX100S';
  const power = m === 'X-H2' || s20 || late || hundred ? 'on_off_switch' : 'power_switch';
  const leftDial = s
    ? s20
      ? 'fn_dial'
      : 'function_dial'
    : early || h1
      ? 'sensitivity_dial'
      : 'mode_dial';
  const panel =
    body(w, d, front, back, cx, gfx ? 76 : 62, s ? 33 : 43) +
    finder(cx, front, rear, d, gfx ? 48 : s ? 35 : 41, early) +
    (s
      ? lowerLever('flash_pop_up_lever', leftX - 4, y + 8.7, '')
      : h1
        ? lowerLever('drive_dial', leftX - 5, y + 10.4, '')
        : gfx && !early
          ? lowerLever(
              hundred ? 'still_movie_switch' : 'still_movie_mode_switch',
              leftX - 6,
              y + 11.4,
              'STILL',
            )
          : '') +
    wheel(
      leftDial,
      leftX,
      y,
      s ? 9.36 : 11.4,
      s ? '' : h1 || early ? sensitivity(m) : 'P S A M C1 C2 C3 C4 C5 C6',
      s
        ? ''
        : h1
          ? 'sensitivity_dial_lock_release'
          : hundred
            ? 'mode_dial_lock'
            : 'dial_lock_release',
    ) +
    release(gx, s ? 8.3 : 10, power, false);
  if (s)
    return (
      panel +
      wheel('mode_dial', w - 42.45, y, 9.3, modes) +
      wheel('rear_command_dial', w - 13, rear - 6.35, 8.2) +
      key('iso_button', gx - 8, 17.75, 'ISO') +
      key('movie_recording_button', gx + 1, 17.75, 'REC') +
      key(s20 ? 'q_button' : 'quick_menu_button', gx + 9.2, 18, 'Q')
    );
  const left =
    early || h1
      ? lowerLever('metering_dial', w - 54, y + 10.55, '') +
        wheel(
          'shutter_speed_dial',
          w - 51.65,
          y,
          h1 ? 10.72 : 11.66,
          speeds(m),
          'shutter_speed_dial_lock_release',
        )
      : '';
  const buttons = h1
    ? key('fn1_exposure_compensation_button', gx + 11.65, 17, '±')
    : gfx
      ? key('fn1_button', gx + 11, 12.4, 'Fn') +
        (late
          ? key('fn2_button', gx - 11, 23, 'Ⅱ') +
            key('fn3_button', gx, 23, 'Ⅲ') +
            key('fn4_button', gx + 11, 23, 'Ⅳ')
          : hundred
            ? key('fn2_button', gx - 9, 21, 'Fn2') + key('fn3_button', gx + 2, 21, 'Fn3')
            : '')
      : key('wb_button', gx - 10.65, 23, 'WB') +
        key('iso_button', gx, 23, 'ISO') +
        key('movie_recording_button', gx + 10.65, 23, 'REC') +
        key('fn1_button', gx + 11, 10, '±');
  const width = h1 || early ? 30.5 : 42;
  return (
    panel +
    left +
    buttons +
    monitor(w - width - 5.65, front + 4, width, rear - front - 8) +
    (hundred
      ? part('diopter_adjustment', button(cx - 22, rear - 6, 3.7))
      : key('secondary_monitor_backlight_button', w - width - 10.3, front + 5.5, '☼'))
  );
}

function compact(m: string, w: number, d: number, x: number) {
  const half = m === 'X half',
    q = m.startsWith('XQ'),
    xf = m === 'XF1',
    ten = m === 'XF10',
    zoom = !half && !q && !xf && !ten;
  const { front, back } = plateBounds(m, d);
  const ring = half
    ? 'focus_ring'
    : xf
      ? 'zoom_ring_power_switch'
      : zoom
        ? m === 'X30'
          ? 'zoom_power_ring'
          : 'zoom_ring'
        : 'control_ring';
  const base =
    fixedLens(x, half ? 18.8 : q ? 24.4 : 26.5, front, ring, half ? 'A 11 8 5.6 4 2.8' : '') +
    body(w, d, front, back, x, 0) +
    (zoom || half ? shoe(x, d - 14) : '');
  if (half)
    return (
      base +
      logo(m, 17, front + 12) +
      part('frame_advance_lever', path('M90 28L100 42h-21v-4h14l-7-7Z', 'mid')) +
      ev(w - 14, front + 11, 9.75) +
      release(w - 14, front + 11, 'on_off_switch', false)
    );
  if (zoom)
    return (
      base +
      text(x, 14.4, 'OFF    28    35    50    85    112', 2.35, 39) +
      path('M' + x + ' 16v3.2', 'light ink') +
      box(4, front + 3, 19, 20, 1.8) +
      wheel('mode_dial', w - 39.7, front + 15.2, 8.93, modes) +
      ev(w - 11.8, d - 12.7, 8.53, m === 'X30' ? 3 : 2) +
      release(w - 25.68, front + 9.75, '') +
      key(
        m === 'X30' ? 'movie_record_button' : 'fn_button',
        w - 12,
        front + 6,
        m === 'X30' ? 'REC' : 'Fn',
      )
    );
  return (
    base +
    box(4, front + 4, 16.3, 15.7, 1.8) +
    logo(m, 34.7, front + 10.3) +
    wheel('mode_dial', w - 10.7, front + 12.2, 8, modes) +
    release(w - 27, front + 12, q ? 'zoom_control' : xf ? '' : 'power_switch', false) +
    key(q ? 'power_button' : 'fn_button', w - 38.5, front + 12, q ? '⏻' : 'Fn')
  );
}
function bridge(m: string, w: number, d: number, axis: number) {
  const { front, back } = plateBounds(m, d),
    offset = front - 30;
  return (
    fixedLens(axis, 38, front + 4, 'zoom_ring') +
    part(
      'focus_ring',
      box(17.8, 62, 73.6, 19, 1.1) +
        each(46, (i) => path('M' + (19 + i * 1.58) + ' 63v17', 'thin sm')),
    ) +
    each(4, (i) => path('M18 ' + (12 + i * 11) + 'h73', 'thin ink')) +
    text(axis, 51, 'SUPER EBC    FUJINON   26×', 3.7, 60) +
    group(
      0,
      offset,
      body(w, d - offset, 30, back, axis, 0, 44) +
        finder(axis, 30, d - offset - back, d - offset, 47) +
        key('flash_pop_up_button', 18, 40, '⚡') +
        release(116, 13, 'power_switch', false) +
        key('continuous_shooting_button', 101, 24, '◫') +
        key('exposure_compensation_button', 112, 25, '±') +
        key('fn1_button', 124, 25, 'Fn') +
        wheel('mode_dial', 96.5, 49, 11.52, modes) +
        wheel('command_dial', 118.5, 57.8, 9.36),
    )
  );
}
export function top(model: string, w: number, depth: number, axis: number): string {
  const render = { bridge, small, xt, sports, rangefinder, compact };
  return render[family(model)](model, w, depth, axis);
}
