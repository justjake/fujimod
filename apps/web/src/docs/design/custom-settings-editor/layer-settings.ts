import {
  BASE_RECIPE,
  NEUTRAL_RECIPE,
  RECIPE_SETTINGS,
  fmtStep,
  type Film,
  type UnifiedState,
} from '../../../features/playback/editor/model';

export type LayerRecipe = {
  draft: Map<number, number>;
  values: number[];
  name: string;
  included: Set<number>;
  author?: string;
  protected?: boolean;
  film?: Film;
  filmDraft?: Film;
};

import type { EditorLayers } from '../../../features/playback/editor/unified-editor';
export type LayerHost = {
  read: () => UnifiedState;
  publish: (state: UnifiedState, view: EditorLayers) => void;
};

// Reuse the editor's actual choice order, including nonnumeric noise reduction levels.
const keys = [
  'film',
  'wb',
  'highlight',
  'shadow',
  'color',
  'sharp',
  'nr',
  'dr',
  'grain',
  'chrome',
  'clarity',
  'iso',
  'quality',
  'size',
  'focus',
  'timer',
];
export const ids = [
  ...keys,
  ...RECIPE_SETTINGS.filter((s) => !s.frameOnly && !keys.includes(s.id)).map((s) => s.id),
  'shiftR',
  'shiftB',
];
const shooting: Record<string, [string, string[]]> = {
  iso: ['ISO', ['Auto', '200', '400', '800']],
  quality: ['IMAGE QUALITY', ['Fine', 'Normal', 'RAW']],
  size: ['IMAGE SIZE', ['L 3:2', 'M 3:2', 'S 3:2']],
  focus: ['FOCUS MODE', ['AF-S', 'AF-C', 'MF']],
  timer: ['SELF-TIMER', ['Off', '2 sec', '10 sec']],
};
export function fields(films: UnifiedState['films']) {
  return ids.map((id) => {
    if (id === 'film')
      return {
        label: 'FILM SIMULATION',
        values: films.map((f) => f.short),
        initial: films.findIndex((f) => f.id === 'classic-chrome'),
      };
    if (shooting[id]) return { label: shooting[id][0], values: shooting[id][1], initial: 0 };
    if (id === 'shiftR' || id === 'shiftB')
      return {
        label: id === 'shiftR' ? 'WB SHIFT R' : 'WB SHIFT B',
        values: Array.from({ length: 19 }, (_, n) => fmtStep(n - 9)),
        initial: 9,
      };
    const setting = RECIPE_SETTINGS.find((s) => s.id === id)!;
    return {
      label: setting.name,
      values:
        setting.kind === 'slider' ? setting.steps.map(fmtStep) : setting.choices.map((c) => c.name),
      initial: NEUTRAL_RECIPE[id] ?? BASE_RECIPE[id],
    };
  });
}

export function toIndex(id: string, v: number) {
  return id === 'shiftR' || id === 'shiftB' ? v + 9 : v;
}
export function fromIndex(id: string, v: number) {
  return id === 'shiftR' || id === 'shiftB' ? v - 9 : v;
}
