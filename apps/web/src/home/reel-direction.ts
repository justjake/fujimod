import type { ReelMedia, ReelCue } from './feature-media';

export const groups = ['shooting', 'looks', 'controls'] as const;
export type Group = (typeof groups)[number];

export type Cut = {
  start: number;
  end: number;
  rate: number;
  title: (time: number) => string;
  angle?: (time: number) => number | undefined;
};

/** The recording supplies every pixel of the LCD. */
export function cut(group: Group, media: ReelMedia): Cut | undefined {
  const cue = (name: string) => media.cues.find((entry) => entry.text === name);
  switch (group) {
    case 'shooting': {
      const aspect = cue('ASPECT RATIO');
      if (!aspect) return;
      return {
        start: aspect.start,
        end: aspect.end,
        rate: 0.9,
        title: () => '65:24 panorama',
      };
    }
    case 'looks': {
      const [before, strength, size, comparison, result] = media.cues;
      if (
        before?.text === 'CURRENT' &&
        strength?.text === 'HALATION' &&
        size?.text === 'SIZE' &&
        comparison?.text === 'CURRENT' &&
        result?.text === 'HALATION' &&
        before.end === strength.start &&
        strength.end === size.start &&
        size.end === comparison.start &&
        comparison.end === result.start
      ) {
        return {
          start: before.start,
          end: result.end,
          rate: 0.9,
          title: (time) => {
            if (time < strength.start) return 'Halation off';
            if (time < size.start) return 'Halation strength';
            if (time < comparison.start) return 'Halation size';
            if (time < result.start) return 'Halation off';
            return 'Halation on';
          },
        };
      }
      // Published releases can have a recipe selection followed by the effect.
      const library = cue('LIBRARY');
      const glow = media.cues.find(
        (entry) => entry.text === 'HALATION' && entry.start === library?.end,
      );
      if (!library || !glow || glow.end - glow.start <= 2.5) return;
      return {
        start: library.start,
        end: glow.end,
        rate: 0.8,
        title: (time) => (time < glow.start ? 'CineStill 800T' : 'CineStill 800T + halation'),
      };
    }
    case 'controls': {
      const setup = cue('UNLOCKED CONTROLS');
      const dial = cue('EV DIAL');
      if (!setup || !dial || setup.end !== dial.start) return;
      let end = dial.end;
      const stops: (NonNullable<ReelCue['dial']> & { start: number })[] = [];
      for (const cue of media.cues.slice(media.cues.indexOf(dial) + 1)) {
        if (cue.start !== end || cue.text !== 'EV DIAL' || !cue.dial) break;
        stops.push({ start: cue.start, ...cue.dial });
        end = cue.end;
      }
      const indexAt = (time: number) => {
        const next = stops.findIndex((stop) => time < stop.start);
        return (next === -1 ? stops.length : next) - 1;
      };
      return {
        start: setup.start,
        end,
        rate: 0.9,
        title: (time) => {
          if (time < dial.start) return 'Reassign the EV dial';
          const stop = stops[indexAt(time)];
          if (!stop) return 'Turn the EV dial';
          const value = stop.thirds;
          const whole = Math.floor(Math.abs(value) / 3);
          const fraction = ['', '⅓', '⅔'][Math.abs(value) % 3];
          const sign = value < 0 ? '−' : value > 0 ? '+' : '';
          return `EV dial ${sign}${whole || !fraction ? whole : ''}${fraction} · ${stop.ratio}`;
        },
        // On the X70 top plate, +1 sits 45° clockwise from zero. Rotate
        // the wheel back to the fixed index as the LCD reaches the new ratio.
        angle: (time) => {
          const i = indexAt(time);
          if (i < 0) return;
          const current = stops[i];
          const next = stops[i + 1];
          if (!next) return -15 * current.thirds;
          const duration = Math.min(0.6, (next.start - current.start) / 2);
          const t = Math.max(0, 1 - (next.start - time) / duration);
          const ease = t * t * (3 - 2 * t);
          return -15 * (current.thirds + (next.thirds - current.thirds) * ease);
        },
      };
    }
  }
}
