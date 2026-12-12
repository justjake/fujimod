import type { ReelMedia } from './feature-media';

export const groups = ['shooting', 'looks', 'controls'] as const;
export type Group = (typeof groups)[number];

export type Cut = {
  start: number;
  end: number;
  rate: number;
  title: (time: number) => string;
};

/** Only the bounds, speed and caption change. The recording supplies every pixel of the LCD. */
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
      return {
        start: setup.start,
        end: dial.end,
        rate: 0.9,
        title: (time) => (time < dial.start ? 'Reassign the EV dial' : 'Turn the EV dial'),
      };
    }
  }
}
