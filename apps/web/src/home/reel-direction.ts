import type { ReelMedia } from './feature-media';

export const groups = ['shooting', 'looks', 'controls'] as const;
export type Group = (typeof groups)[number];

export type Cut = { start: number; end: number; rate: number; change: number };

/** Trim relative to the walkthrough chapters. Some releases also include
 * menu style before the dial assignment or metering after the panorama. */
export function cut(group: Group, media: ReelMedia): Cut | undefined {
  const cue = (name: string) => media.cues.find((entry) => entry.text === name);
  switch (group) {
    case 'shooting': {
      const aspect = cue('ASPECT RATIO');
      if (aspect)
        return { start: aspect.start, end: aspect.end, change: aspect.end - 1.2, rate: 0.35 };
      break;
    }
    case 'looks': {
      const library = cue('LIBRARY');
      const glow = cue('HALATION');
      if (library && glow && library.end === glow.start && glow.end - glow.start > 2.5)
        return { start: library.start, end: glow.end, change: glow.start, rate: 0.55 };
      break;
    }
    case 'controls': {
      const setup = cue('UNLOCKED CONTROLS');
      const dial = cue('EV DIAL');
      if (setup && dial && setup.end === dial.start)
        return {
          start: Math.max(setup.start, setup.end - 1.3),
          end: dial.end,
          change: dial.start,
          rate: 0.4,
        };
    }
  }
}

function ease(t: number, start: number, end: number) {
  const f = Math.min(1, Math.max(0, (t - start) / (end - start)));
  return f * f * (3 - 2 * f);
}

/** The reference photograph is the walkthrough's own scene. Every menu,
 * setting and result comes directly from the visible LCD recording. */
export function direction(group: Group, clip: Cut, time: number) {
  const t = Math.max(0, time - clip.start);
  const left = clip.end - time;
  const base = { crop: 0, photo: 0, zoom: 1, origin: 'center' };
  switch (group) {
    case 'shooting':
      return {
        ...base,
        title: time < clip.change ? 'Frame a panorama' : '65:24 panorama',
        photo: 1 - ease(t, 0.91, 1.08),
        crop: ease(t, 0.15, 0.8) * (1 - (1.5 * 24) / 65) * 50,
        zoom: 1 + 0.22 * ease(t, 1.08, 1.55) * (1 - ease(time, clip.change - 0.3, clip.change)),
        origin: 'left top',
      };
    case 'looks':
      if (time < clip.change)
        return {
          ...base,
          title: t < 1.2 ? 'Start with the original scene' : 'Choose CineStill 800T',
          photo: 1 - ease(t, 1, 1.35),
          zoom: 1 + 0.24 * ease(t, 1.35, 2) * (1 - ease(t, 2.3, 2.7)),
          origin: 'left center',
        };
      if (left > 2) return { ...base, title: 'Add halation to highlights' };
      return {
        ...base,
        title: 'CineStill 800T + halation',
        zoom: 1 + 0.48 * ease(2 - left, 0.05, 1.35),
        origin: '32% 46%',
      };
    case 'controls':
      return {
        ...base,
        title: time < clip.change ? 'Assign ISO to the EV dial' : 'Turn the dial to change ISO',
        zoom: time < clip.change ? 1 : 1 + 0.38 * ease(time, clip.change + 0.3, clip.change + 1.15),
        origin: '50% 35%',
      };
  }
}
