import type { ReelMedia } from './feature-media';

export const groups = ['shooting', 'looks', 'controls'] as const;
export type Group = (typeof groups)[number];

/** Cut relative to the demonstrated actions. Older recordings include extra
 * chapters before the dial assignment and after the panoramic view. */
export function cut(group: Group, media: ReelMedia) {
  const cue = (name: string) => media.cues.find((entry) => entry.text === name);
  switch (group) {
    case 'shooting': {
      const aspect = cue('ASPECT RATIO');
      if (aspect) return { ...aspect, rate: 0.5 };
      break;
    }
    case 'looks': {
      const library = cue('LIBRARY');
      const glow = cue('HALATION');
      if (library && glow && library.end === glow.start && glow.end - glow.start > 2.5) {
        // Keep the selected recipe and strength. Cut before shutter blackout.
        return {
          start: Math.max(library.start, library.end - 2.9),
          end: glow.end - 2.5,
          rate: 0.55,
        };
      }
      break;
    }
    case 'controls': {
      const setup = cue('UNLOCKED CONTROLS');
      const dial = cue('EV DIAL');
      if (setup && dial && setup.end === dial.start)
        return { start: Math.max(setup.start, setup.end - 1.3), end: dial.end, rate: 0.4 };
    }
  }
}

export const intro = 4.5;
export const outro = 5;
const amber = '#ffb64c';
type Brush = CanvasRenderingContext2D;

function ease(time: number, start: number, duration: number) {
  const t = Math.max(0, Math.min(1, (time - start) / duration));
  return t * t * (3 - 2 * t);
}

function label(c: Brush, text: string, x: number, y: number, size: number, color = 'white') {
  c.fillStyle = color;
  c.font = `600 ${size}px ui-monospace, Menlo, monospace`;
  c.textAlign = 'center';
  c.textBaseline = 'middle';
  c.fillText(text, x, y);
}

function panorama(c: Brush, photo: HTMLImageElement, t: number) {
  const crop = ease(t, 1, 2.1);
  const edge = ((800 - (1200 * 24) / 65) / 2) * crop;
  c.drawImage(photo, 0, 0, 1200, 800);
  c.fillStyle = `rgba(0,0,0,${0.42 + 0.58 * crop})`;
  c.fillRect(0, 0, 1200, edge);
  c.fillRect(0, 800 - edge, 1200, edge);
  c.lineWidth = 4;
  c.strokeStyle = 'white';
  c.shadowColor = 'black';
  c.shadowBlur = 6;
  for (const x of [1, -1])
    for (const y of [1, -1]) {
      c.save();
      c.translate(600, 400);
      c.scale(x, y);
      c.beginPath();
      c.moveTo(496, 366 - edge);
      c.lineTo(566, 366 - edge);
      c.lineTo(566, 296 - edge);
      c.stroke();
      c.restore();
    }
  label(c, crop < 0.5 ? '3:2' : '65:24', 600, 718, 54);
  c.shadowBlur = 0;
}

function strip(c: Brush, photos: HTMLImageElement[], t: number) {
  c.save();
  c.translate(600, 400);
  c.rotate(-0.075);
  c.translate(836 * (1 - ease(t, 0.55, 2.45)), 0);
  c.fillStyle = '#211f1c';
  c.fillRect(-1800, -360, 3600, 720);
  c.fillStyle = '#080808';
  for (let x = -1776; x < 1800; x += 76)
    for (const y of [-336, 298]) {
      c.beginPath();
      c.roundRect(x, y, 46, 38, 7);
      c.fill();
    }
  for (let i = -1; i <= 1; i++) {
    const x = 836 * i;
    c.drawImage(photos[i + 1], x - 396, -264, 792, 528);
    label(c, `0${i + 2}  ▸`, x - 340, 281, 24, amber);
  }
  c.restore();
}

function dial(c: Brush, t: number, ending: boolean) {
  // Three third-stop clicks per stop, with the EV dial assigned to ISO.
  const turns = ease(t, 1.3, 0.6) + ease(t, 2.55, 0.6);
  const stops = ending ? 4 - turns : turns;
  c.save();
  const appear = ending ? 1 - ease(t, 3.3, 1) : ease(t, 0.45, 0.85);
  c.translate(0, 385 * (1 - appear));
  c.fillStyle = amber;
  c.fillRect(594, 470, 12, 76);
  c.translate(600, 1130);
  c.save();
  const rim = c.createLinearGradient(-540, 0, 540, 0);
  for (const [position, color] of [
    [0, '#333'],
    [0.23, '#aaa'],
    [0.4, '#444'],
    [0.75, '#777'],
    [1, '#111'],
  ] as const)
    rim.addColorStop(position, color);
  const circle = (radius: number, fill: CanvasGradient | string) => {
    c.beginPath();
    c.arc(0, 0, radius, 0, Math.PI * 2);
    c.fillStyle = fill;
    c.fill();
  };
  circle(582, rim);
  c.rotate((stops * Math.PI) / 8);
  for (let i = 0; i < 160; i++) {
    c.rotate(Math.PI / 80);
    c.fillStyle = '#111';
    c.fillRect(-6, -582, 12, 32);
  }
  circle(556, '#111');
  circle(551, rim);
  const face = c.createLinearGradient(-350, -540, 220, 0);
  face.addColorStop(0, '#3b3b3c');
  face.addColorStop(1, '#0b0b0c');
  circle(549, face);
  for (let i = -12; i <= 6; i++) {
    c.save();
    c.rotate((i * Math.PI) / 24);
    c.fillStyle = '#ededed';
    c.fillRect(-3, -528, 6, i % 3 ? 24 : 48);
    if (i % 3 === 0) {
      const ev = i / 3 + 1;
      label(c, ev > 0 ? '+' + ev : String(ev), 0, -417, 66);
    }
    c.restore();
  }
  c.restore();
  c.restore();
  c.save();
  c.globalAlpha = appear;
  c.fillStyle = 'rgba(0,0,0,.68)';
  c.beginPath();
  c.roundRect(46, 46, 310, 88, 8);
  c.fill();
  label(c, 'ISO', 115, 92, 35, amber);
  label(c, String(3200 >> Math.round(stops)), 252, 92, 62);
  c.restore();
}

export function artwork(group: Group, comparison: string[]) {
  const sources =
    group === 'shooting' ? ['110'] : group === 'looks' ? ['164', '84', '177'] : ['iv1'];
  const files = sources.map((id) => '/features/playback/img/' + id + '.webp');
  if (group === 'looks') files.push(...comparison);
  const photos = files.map((src) => {
    const image = new Image();
    image.src = src;
    return image;
  });
  return {
    ready: Promise.allSettled(photos.map((image) => image.decode())),
    draw(c: Brush, time: number, ending: boolean) {
      c.fillStyle = '#080808';
      c.fillRect(0, 0, 1200, 800);
      if (group === 'controls') {
        if (photos[0].naturalWidth) c.drawImage(photos[0], 0, 0, 1200, 800);
        return dial(c, time, ending);
      }
      if (group === 'shooting' && photos[0].naturalWidth)
        return panorama(c, photos[0], ending ? outro - time : time);
      if (ending && photos[3]?.naturalWidth && photos[4]?.naturalWidth) {
        // Use the camera-developed test exposures at the same magnification.
        const sweep = ease(time, 1.2, 2.2);
        c.drawImage(photos[3], 0, -200, 1800, 1200);
        c.save();
        c.beginPath();
        c.rect(0, 0, 1200 * sweep, 800);
        c.clip();
        c.drawImage(photos[4], 0, -200, 1800, 1200);
        c.restore();
        c.fillStyle = amber;
        if (sweep > 0 && sweep < 1) c.fillRect(1200 * sweep, 0, 3, 800);
        label(c, 'HALATION', 855, 350, 38, amber);
        label(c, sweep < 0.33 ? 'OFF' : 'ULTRA', 855, 435, 72);
      } else if (photos.length >= 3 && photos.slice(0, 3).every((image) => image.naturalWidth))
        strip(c, photos, time);
    },
  };
}
