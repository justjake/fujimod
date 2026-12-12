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
        rate: 0.75,
        title: () => '65:24 panorama',
      };
    }
    case 'looks': {
      const before = cue('CURRENT');
      const library = cue('LIBRARY');
      const glow = media.cues.find(
        (entry) => entry.text === 'HALATION' && entry.start === library?.end,
      );
      if (!library || !glow || glow.end - glow.start <= 2.5) return;
      const comparison =
        before &&
        media.cues.some(
          (entry) =>
            entry.text === 'HALATION' && entry.start === before.end && entry.end === library.start,
        );
      return {
        start:
          before && (comparison || before.end === library.start) ? before.start : library.start,
        end: glow.end,
        rate: 0.8,
        title: (time) => {
          if (before && time < before.end) return 'Before';
          if (time < library.start) return 'CineStill 800T + halation';
          if (time < glow.start) return 'CineStill 800T';
          return 'CineStill 800T + halation';
        },
      };
    }
    case 'controls': {
      const setup = cue('UNLOCKED CONTROLS');
      const dial = cue('EV DIAL');
      if (!setup || !dial || setup.end !== dial.start) return;
      return {
        start: Math.max(setup.start, setup.end - 1.3),
        end: dial.end,
        rate: 0.4,
        title: (time) =>
          time < dial.start ? 'Assign ISO to the EV dial' : 'Turn the dial to change ISO',
      };
    }
  }
}
